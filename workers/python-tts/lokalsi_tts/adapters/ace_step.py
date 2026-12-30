"""ACE-Step 1.5 (PyTorch): songs with vocals or instrumentals (ADR 0022).

The app downloads the checkpoint folder tree itself (`local` paths in the
catalogue); ACE-Step's own downloads are switched off, so the worker never
goes online. Settings follow ACE-Step's API server: CPU offload below 20 GB
of VRAM (not on Windows, see `use_cpu_offload`), the PyTorch backend for the
language model (no vLLM).
"""

from __future__ import annotations

import logging
import os
import random
import sys
from collections.abc import Callable
from pathlib import Path

import numpy as np

from .base import Adapter, Request, SynthesisError

log = logging.getLogger("lokalsi_tts.ace_step")

#: Shortest and longest song ACE-Step 1.5 accepts, seconds.
MIN_SECONDS = 10.0
MAX_SECONDS = 600.0


def pick_device() -> str:
    import torch

    wanted = os.environ.get("LOKALSI_TTS_DEVICE", "auto")
    if wanted in ("cpu", "cuda", "mps"):
        return wanted
    if torch.cuda.is_available():
        return "cuda"
    if getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
        return "mps"
    return "cpu"


def checkpoint_layout(files: dict[str, str]) -> tuple[Path, str, str | None]:
    """`(checkpoints folder, DiT folder name, LM folder name or None)` from the file roles."""
    dit = files.get("dit")
    if not dit:
        raise SynthesisError("model_files_missing", "no dit file")
    dit_dir = Path(dit).parent
    root = dit_dir.parent
    lm = files.get("lm")
    lm_name = Path(lm).parent.name if lm else None
    for needed in ("vae", "text_encoder"):
        if not files.get(needed) or not Path(files[needed]).is_file():
            raise SynthesisError("model_files_missing", needed)
    if not (dit_dir / "config.json").is_file():
        raise SynthesisError("model_files_missing", f"{dit_dir.name}/config.json")
    return root, dit_dir.name, lm_name


def _cast(value, dtype):
    """`value` with every floating-point tensor in it converted to `dtype`."""
    import torch

    if isinstance(value, torch.Tensor):
        return value.to(dtype) if value.is_floating_point() else value
    if isinstance(value, dict):  # also transformers' ModelOutput
        for k in list(value.keys()):
            value[k] = _cast(value[k], dtype)
        return value
    if isinstance(value, (tuple, list)):
        return type(value)(_cast(v, dtype) for v in value)
    return value


def keep_float32(module) -> None:
    """Run `module` in float32 while the rest of the model stays in float16.

    Pre-Ampere GPUs (RTX 20xx, GTX 16xx) have no bfloat16, so ACE-Step falls
    back to float16, and its condition encoder overflows there: the lyric
    encoder's MLP goes past 65 504, the song comes out as NaN. ACE-Step casts
    the whole model back to its dtype whenever it moves it between CPU and
    GPU, so the module is cast to float32 for each call instead of once.
    """
    import torch

    original = module.forward

    def forward(*args, **kwargs):
        low = next(module.parameters()).dtype
        if low != torch.float16:
            return original(*args, **kwargs)
        module.float()
        try:
            out = original(*_cast(args, torch.float32), **_cast(kwargs, torch.float32))
        finally:
            module.to(low)
        return _cast(out, low)

    module.forward = forward


def use_cpu_offload(gpu_gb: float, threshold_gb: float, platform: str = sys.platform) -> bool:
    """ACE-Step's own rule (offload below 20 GB of VRAM), except on Windows.

    On Windows every move to the CPU commits fresh memory that is not given
    back: on an RTX 2070 with 16 GB of RAM the worker reached 20 GB of commit
    and crashed on the second song. Without offload it stays at ~12 GB, and the
    driver spills the excess VRAM into shared memory at the same speed
    (measured, ADR 0022). Linux has no such spill, so offload stays there.
    """
    if platform == "win32":
        return False
    return 0 < gpu_gb < threshold_gb


def clamp_duration(value: float | None) -> float:
    if value is None or not np.isfinite(value) or value <= 0:
        return -1.0  # the model picks the length
    return float(min(max(value, MIN_SECONDS), MAX_SECONDS))


class AceStepAdapter(Adapter):
    #: Whole songs, never split into pieces of text.
    music = True
    max_chars = 10_000
    gap = 0.0

    def __init__(self) -> None:
        super().__init__()
        self._dit = None
        self._llm = None
        self._device: str | None = None
        self._rate = 48_000

    def device(self) -> str:
        if self._device is None:
            self._device = pick_device()
        return self._device

    def load(self, key: str, files: dict[str, str]) -> None:
        if self.key == key and self._dit is not None:
            return
        self.unload()
        root, dit_name, lm_name = checkpoint_layout(files)

        import torch
        from acestep.gpu_config import VRAM_AUTO_OFFLOAD_THRESHOLD_GB, get_gpu_config
        from acestep.handler import AceStepHandler
        from acestep.llm_inference import LLMHandler

        device = self.device()
        gpu = get_gpu_config()
        offload = use_cpu_offload(gpu.gpu_memory_gb, VRAM_AUTO_OFFLOAD_THRESHOLD_GB)
        log.info("loading ACE-Step %s (LM: %s) on %s, offload=%s", dit_name, lm_name or "none", device, offload)
        dit = AceStepHandler()
        # Everything is on disk already; never let ACE-Step download anything.
        dit._ensure_models_present = lambda **_kw: None  # type: ignore[method-assign]
        try:
            status, ok = self._init_dit(dit, root, dit_name, device, offload)
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        if not ok:
            raise SynthesisError("engine_error", str(status)[:300])
        encoder = getattr(getattr(dit, "model", None), "encoder", None)
        if dit.dtype == torch.float16 and encoder is not None:
            keep_float32(encoder)
            log.info("float16 GPU: condition encoder runs in float32")
        llm = None
        if lm_name:
            llm = LLMHandler()
            try:
                status, ok = llm.initialize(
                    checkpoint_dir=str(root),
                    lm_model_path=lm_name,
                    # Apple Silicon: MLX (ACE-Step falls back to PyTorch without it).
                    backend="mlx" if device == "mps" else "pt",
                    device=device,
                    offload_to_cpu=offload,
                )
            except torch.OutOfMemoryError as e:
                raise SynthesisError("out_of_memory", str(e)[:200]) from e
            if not ok:
                raise SynthesisError("engine_error", str(status)[:300])
        self._dit, self._llm = dit, llm
        self.key = key

    @staticmethod
    def _init_dit(dit, root: Path, dit_name: str, device: str, offload: bool):
        # `initialize_service` reads the checkpoints folder from this variable.
        os.environ["ACESTEP_CHECKPOINTS_DIR"] = str(root)
        return dit.initialize_service(
            project_root="",
            config_path=dit_name,
            device=device,
            use_flash_attention=False,
            offload_to_cpu=offload,
        )

    def unload(self) -> None:
        if self._dit is not None or self._llm is not None:
            self._dit = None
            self._llm = None
            try:
                import gc

                import torch

                gc.collect()
                if torch.cuda.is_available():
                    torch.cuda.empty_cache()
            except Exception:  # noqa: BLE001 – freeing memory is best effort
                pass
            log.info("model unloaded")
        super().unload()

    @property
    def sample_rate(self) -> int:
        return self._rate

    def compose(self, request: Request, caption: str, on_progress: Callable[[float], None]) -> np.ndarray:
        """One song as float32 samples, shape `(n, channels)`."""
        import torch
        from acestep.inference import GenerationConfig, GenerationParams, generate_music

        assert self._dit is not None
        p = request.params
        lyrics = request.text.strip()
        instrumental = not lyrics
        seed = int(p.get("seed", -1))
        if seed < 0:
            seed = random.randint(0, 2**31 - 1)
        params = GenerationParams(
            caption=caption.strip(),
            lyrics=lyrics if lyrics else "[Instrumental]",
            instrumental=instrumental,
            vocal_language=request.language or "unknown",
            duration=clamp_duration(p.get("duration")),
            bpm=int(p["bpm"]) if p.get("bpm") else None,
            seed=seed,
            thinking=self._llm is not None,
            use_cot_caption=self._llm is not None,
            use_cot_language=self._llm is not None,
            use_cot_metas=self._llm is not None,
        )
        config = GenerationConfig(batch_size=1, use_random_seed=False, seeds=[seed], audio_format="wav")
        best = 0.0

        def progress(value: float = 0.0, *_args, **_kwargs) -> None:
            nonlocal best
            try:
                v = float(value)
            except (TypeError, ValueError):
                return
            if v > best:
                best = v
                on_progress(min(v, 1.0))

        log.info(
            "composing: caption %d chars, lyrics %d chars, instrumental=%s, duration=%s",
            len(caption), len(lyrics), instrumental, params.duration,
        )
        try:
            result = generate_music(self._dit, self._llm, params, config, save_dir=None, progress=progress)
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        if not result.success or not result.audios:
            raise SynthesisError("no_result", str(result.error or "no audio")[:300])
        audio = result.audios[0]
        self._rate = int(audio.get("sample_rate") or 48_000)
        tensor = audio["tensor"]
        samples = tensor.detach().float().cpu().numpy() if hasattr(tensor, "detach") else np.asarray(tensor)
        if samples.ndim == 1:
            return samples.astype(np.float32)
        # ACE-Step returns [channels, samples]; the writers want [samples, channels].
        return np.ascontiguousarray(samples.T, dtype=np.float32)

    def synthesize(self, chunk: str, request: Request) -> np.ndarray:  # pragma: no cover
        raise SynthesisError("engine_error", "ACE-Step makes songs, not speech")
