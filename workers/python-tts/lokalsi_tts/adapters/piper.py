"""Piper (ONNX, CPU): light Polish voices without cloning."""

from __future__ import annotations

import logging

import numpy as np

from .base import Adapter, Request, SynthesisError

log = logging.getLogger("lokalsi_tts.piper")


class PiperAdapter(Adapter):
    max_chars = 400
    gap = 0.1

    def __init__(self) -> None:
        super().__init__()
        self._voice = None

    def load(self, key: str, files: dict[str, str]) -> None:
        if self.key == key and self._voice is not None:
            return
        from piper import PiperVoice

        model = files.get("model")
        if not model:
            raise SynthesisError("model_files_missing", "no model file")
        self._voice = PiperVoice.load(model, config_path=files.get("config"))
        self.key = key
        log.info("voice loaded: sample_rate=%d", self._voice.config.sample_rate)

    def unload(self) -> None:
        self._voice = None
        super().unload()

    @property
    def sample_rate(self) -> int:
        assert self._voice is not None
        return int(self._voice.config.sample_rate)

    def synthesize(self, chunk: str, request: Request) -> np.ndarray:
        from piper import SynthesisConfig

        assert self._voice is not None
        speed = float(request.params.get("speed", 1.0)) or 1.0
        config = SynthesisConfig(length_scale=1.0 / max(0.5, min(2.0, speed)))
        parts = [c.audio_float_array for c in self._voice.synthesize(chunk, syn_config=config)]
        if not parts:
            return np.zeros(0, dtype=np.float32)
        return np.concatenate(parts).astype(np.float32)
