"""What every engine adapter provides."""

from __future__ import annotations

from dataclasses import dataclass, field

import numpy as np


class SynthesisError(Exception):
    """Error with a stable code for the app (`jobs.errors.*`)."""

    def __init__(self, code: str, detail: str = "") -> None:
        super().__init__(detail or code)
        self.code = code
        self.detail = detail


@dataclass
class Request:
    text: str
    language: str = "pl"
    #: Reference recording for voice cloning (WAV); None = the model's own voice.
    voice: str | None = None
    params: dict[str, float] = field(default_factory=dict)


class Adapter:
    #: Makes whole songs through `compose` instead of speaking pieces of text.
    music = False
    #: Longest piece of text spoken in one call.
    max_chars = 250
    #: Pause between pieces, seconds.
    gap = 0.15

    def __init__(self) -> None:
        self.key: str | None = None

    def device(self) -> str:
        return "cpu"

    def load(self, key: str, files: dict[str, str]) -> None:
        raise NotImplementedError

    def unload(self) -> None:
        self.key = None

    @property
    def sample_rate(self) -> int:
        raise NotImplementedError

    def prepare(self, request: Request) -> None:
        """Called once per job before the first chunk (e.g. read the voice)."""

    def synthesize(self, chunk: str, request: Request) -> np.ndarray:
        raise NotImplementedError
