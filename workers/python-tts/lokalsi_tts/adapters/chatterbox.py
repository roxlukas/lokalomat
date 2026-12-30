"""Chatterbox Multilingual (PyTorch): Polish with voice cloning (ADR 0018).

Every output carries Resemble AI's Perth watermark (applied by the library).
"""

from __future__ import annotations

import logging
import os
from pathlib import Path

import numpy as np

from .base import Adapter, Request, SynthesisError

log = logging.getLogger("lokalsi_tts.chatterbox")

#: Files `ChatterboxMultilingualTTS.from_local` reads from one folder.
REQUIRED = ("ve.pt", "s3gen.pt", "grapheme_mtl_merged_expanded_v1.json")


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


class ChatterboxAdapter(Adapter):
    # One generate() call stops after ~1000 speech tokens (≈40 s); keep pieces short.
    max_chars = 220
    gap = 0.2

    def __init__(self) -> None:
        super().__init__()
        self._model = None
        self._device: str | None = None
        self._voice: str | None = None
        self._builtin = None

    def device(self) -> str:
        if self._device is None:
            self._device = pick_device()
        return self._device

    def load(self, key: str, files: dict[str, str]) -> None:
        if self.key == key and self._model is not None:
            return
        self.unload()
        t3 = files.get("t3")
        if not t3:
            raise SynthesisError("model_files_missing", "no t3 file")
        folder = Path(t3).parent
        missing = [name for name in REQUIRED if not (folder / name).is_file()]
        if missing:
            raise SynthesisError("model_files_missing", ", ".join(missing))

        import torch
        from chatterbox.mtl_tts import ChatterboxMultilingualTTS

        device = self.device()
        log.info("loading Chatterbox Multilingual (%s) on %s", Path(t3).name, device)
        try:
            self._model = ChatterboxMultilingualTTS.from_local(folder, device, t3_model=Path(t3).name)
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        self.key = key
        self._voice = None
        # Built-in voice from conds.pt; cloning replaces `conds`, this restores it.
        self._builtin = self._model.conds

    def unload(self) -> None:
        if self._model is not None:
            self._model = None
            self._builtin = None
            try:
                import gc

                import torch

                gc.collect()
                if torch.cuda.is_available():
                    torch.cuda.empty_cache()
            except Exception:  # noqa: BLE001 – freeing memory is best effort
                pass
            log.info("model unloaded")
        self._voice = None
        super().unload()

    @property
    def sample_rate(self) -> int:
        assert self._model is not None
        return int(self._model.sr)

    def prepare(self, request: Request) -> None:
        assert self._model is not None
        if request.voice:
            if request.voice == self._voice:
                return  # same reference as the last job: conditionals are ready
            if not Path(request.voice).is_file():
                raise SynthesisError("voice_missing", "reference recording not found")
            exaggeration = float(request.params.get("exaggeration", 0.5))
            self._model.prepare_conditionals(request.voice, exaggeration=exaggeration)
            self._voice = request.voice
            log.info("reference voice prepared")
        else:
            if self._builtin is None:
                raise SynthesisError("voice_missing", "no built-in voice")
            self._model.conds = self._builtin
            self._voice = None

    def synthesize(self, chunk: str, request: Request) -> np.ndarray:
        import torch

        assert self._model is not None
        p = request.params
        try:
            wav = self._model.generate(
                chunk,
                language_id=request.language or "pl",
                exaggeration=float(p.get("exaggeration", 0.5)),
                cfg_weight=float(p.get("cfg_weight", 0.5)),
                temperature=float(p.get("temperature", 0.8)),
            )
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        except ValueError as e:
            raise SynthesisError("language_unsupported", str(e)[:200]) from e
        return wav.squeeze(0).detach().cpu().numpy().astype(np.float32)
