"""VoxCPM2 (PyTorch): natural speech and voice cloning in 30 languages (ADR 0077).

The package's own `generate()` reads the reference recording again for every
piece of text; here it is encoded once per voice. VoxCPM2 adds no watermark:
the "generated locally with AI" mark in the files comes from the worker.
"""

from __future__ import annotations

import logging
import os
import re
import tempfile
from pathlib import Path

import numpy as np

from .. import audio
from .base import Adapter, Request, SynthesisError

log = logging.getLogger("lokalsi_tts.voxcpm")

#: Files the package reads from one folder.
REQUIRED = ("config.json", "audiovae.pth", "tokenizer.json", "tokenizer_config.json", "special_tokens_map.json")

#: Longest part of a recording the model hears, seconds. Encoding it is the
#: peak of GPU memory (30 s take 1.2 GB), and recordings may have five minutes.
MAX_REFERENCE_SECONDS = 30

_LEADING_NOTE = re.compile(r"^\s*[(（]([^)）]*)[)）]\s*")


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


def plain_text(chunk: str) -> str:
    """`(note) text` → `note, text`.

    The model takes brackets at the very start for a description of the voice
    and does not read them out; the user's text is always meant to be read.
    """
    while match := _LEADING_NOTE.match(chunk):
        note, rest = match.group(1).strip(), chunk[match.end() :]
        chunk = f"{note}, {rest}" if note and rest else note or rest
    return chunk.strip()


def read_reference(path: str) -> tuple[np.ndarray, int]:
    """The first `MAX_REFERENCE_SECONDS` of a recording as mono samples and their rate."""
    import soundfile

    with soundfile.SoundFile(path) as f:
        samples = f.read(MAX_REFERENCE_SECONDS * f.samplerate, dtype="float32", always_2d=True)
        return samples.mean(axis=1), f.samplerate


def free_cache() -> None:
    """Gives unused GPU memory back: on an 8 GB card every piece counts."""
    import torch

    if torch.cuda.is_available():
        torch.cuda.empty_cache()


class VoxCpmAdapter(Adapter):
    # Short pieces: turning a long one into sound takes more GPU memory.
    max_chars = 220
    gap = 0.2

    def __init__(self) -> None:
        super().__init__()
        self._model = None
        self._device: str | None = None
        #: Recording the prepared reference comes from.
        self._voice: str | None = None
        self._reference = None

    def device(self) -> str:
        if self._device is None:
            self._device = pick_device()
        return self._device

    def load(self, key: str, files: dict[str, str]) -> None:
        if self.key == key and self._model is not None:
            return
        self.unload()
        weights = files.get("model")
        if not weights:
            raise SynthesisError("model_files_missing", "no model file")
        folder = Path(weights).parent
        missing = [name for name in REQUIRED if not (folder / name).is_file()]
        if missing:
            raise SynthesisError("model_files_missing", ", ".join(missing))

        import torch
        from voxcpm.model.voxcpm2 import VoxCPM2Model

        device = self.device()
        log.info("loading VoxCPM2 on %s", device)
        try:
            # Without torch.compile: it needs minutes of warming up.
            self._model = VoxCPM2Model.from_local(str(folder), optimize=False, device=device)
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        self.key = key

    def unload(self) -> None:
        self._voice = None
        self._reference = None
        if self._model is not None:
            self._model = None
            try:
                import gc

                gc.collect()
                free_cache()
            except Exception:  # noqa: BLE001 – freeing memory is best effort
                pass
            log.info("model unloaded")
        super().unload()

    @property
    def sample_rate(self) -> int:
        assert self._model is not None
        return int(self._model.sample_rate)

    def _encode(self, samples: np.ndarray, rate: int):
        import torch

        assert self._model is not None
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "voice.wav"
            audio.write_wav(path, samples, rate, {})
            try:
                return self._model.build_prompt_cache(reference_wav_path=str(path))
            except torch.OutOfMemoryError as e:
                raise SynthesisError("out_of_memory", str(e)[:200]) from e
            finally:
                free_cache()

    def prepare(self, request: Request) -> None:
        if not request.voice:
            # No voice of its own: the first piece picks one, see `synthesize`.
            self._voice = None
            self._reference = None
            return
        if request.voice == self._voice and self._reference is not None:
            return  # same recording as the last job
        if not Path(request.voice).is_file():
            raise SynthesisError("voice_missing", "reference recording not found")
        self._reference = self._encode(*read_reference(request.voice))
        self._voice = request.voice
        log.info("reference voice prepared")

    def synthesize(self, chunk: str, request: Request) -> np.ndarray:
        import torch

        assert self._model is not None
        text = plain_text(chunk)
        if not text:
            return np.zeros(0, dtype=np.float32)
        try:
            wav, _, _ = self._model.generate_with_prompt_cache(
                target_text=text,
                prompt_cache=self._reference,
                inference_timesteps=10,
                cfg_value=2.0,
                # Speaks again when the recording is far too long for the text.
                retry_badcase=True,
            )
        except torch.OutOfMemoryError as e:
            raise SynthesisError("out_of_memory", str(e)[:200]) from e
        finally:
            free_cache()
        samples = wav.squeeze(0).detach().float().cpu().numpy()
        if self._reference is None and samples.size:
            # Without a recording the model makes up a new voice on every call:
            # the rest of the text keeps the voice of the first piece.
            self._reference = self._encode(samples[: MAX_REFERENCE_SECONDS * self.sample_rate], self.sample_rate)
        return samples
