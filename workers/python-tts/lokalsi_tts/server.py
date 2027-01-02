"""HTTP API used by the desktop app (127.0.0.1 only, bearer token).

* `GET  /health`      – version, engine, device, loaded model
* `POST /synthesize`  – NDJSON stream: `progress` events, then `done` or `error`;
  `alive` whenever there was nothing else to say for a few seconds
  (ACE-Step: `text` = lyrics, `caption` = style description, one whole song)
* `POST /unload`      – frees the model (VRAM scheduler, ADR 0015)

One synthesis at a time; a dropped connection stops the job after the
current piece of text.
"""

from __future__ import annotations

import hmac
import json
import logging
import queue
import threading
import time
from collections.abc import Iterator
from pathlib import Path

import numpy as np
from fastapi import FastAPI, Request as HttpRequest
from fastapi.responses import JSONResponse, StreamingResponse
from pydantic import BaseModel, Field

from . import __version__, audio
from .adapters.base import Adapter, Request, SynthesisError
from .text import split_text

log = logging.getLogger("lokalsi_tts.server")

MAX_TEXT_CHARS = 20_000
#: Longest silence in the event stream, seconds.
HEARTBEAT = 5.0


class SynthesizeBody(BaseModel):
    #: Identifies the loaded model (`<model_id>/<variant_id>`).
    model_key: str
    #: `role → absolute path` of the model files.
    files: dict[str, str]
    text: str = Field(max_length=MAX_TEXT_CHARS)
    language: str = "pl"
    #: Music: style description (genre, mood, instruments).
    caption: str = Field(default="", max_length=2_000)
    voice: str | None = None
    output_wav: str
    output_mp3: str | None = None
    #: Software and comment written into the files.
    software: str = "Lubito AI Studio"
    comment: str = "Generated locally with AI"
    params: dict[str, float] = Field(default_factory=dict)


def make_adapter(engine: str) -> Adapter:
    if engine == "piper":
        from .adapters.piper import PiperAdapter

        return PiperAdapter()
    if engine == "chatterbox":
        from .adapters.chatterbox import ChatterboxAdapter

        return ChatterboxAdapter()
    if engine == "voxcpm":
        from .adapters.voxcpm import VoxCpmAdapter

        return VoxCpmAdapter()
    if engine == "ace-step":
        from .adapters.ace_step import AceStepAdapter

        return AceStepAdapter()
    raise ValueError(f"unknown engine {engine}")


def _line(event: dict) -> bytes:
    return (json.dumps(event, ensure_ascii=False) + "\n").encode("utf-8")


def with_heartbeat(events: Iterator[bytes], every: float = HEARTBEAT) -> Iterator[bytes]:
    """`events`, computed in a thread, with `alive` lines in the silent parts.

    When the reader goes away, `events` is closed at its next line.
    """
    lines: queue.SimpleQueue[bytes | None] = queue.SimpleQueue()
    stop = threading.Event()

    def pump() -> None:
        try:
            for line in events:
                lines.put(line)
                if stop.is_set():
                    break
        finally:
            events.close()
            lines.put(None)

    threading.Thread(target=pump, name="synthesis", daemon=True).start()
    try:
        while True:
            try:
                line = lines.get(timeout=every)
            except queue.Empty:
                line = _line({"event": "alive"})
            if line is None:
                return
            yield line
    finally:
        stop.set()


def create_app(token: str, engine: str, adapter: Adapter | None = None) -> FastAPI:
    app = FastAPI(title="lokalsi-tts", version=__version__, docs_url=None, redoc_url=None, openapi_url=None)
    model = adapter or make_adapter(engine)
    busy = threading.Lock()
    expected = f"Bearer {token}".encode()

    @app.middleware("http")
    async def check_token(request: HttpRequest, call_next):
        given = request.headers.get("authorization", "").encode()
        if not hmac.compare_digest(given, expected):
            return JSONResponse({"error": "unauthorized"}, status_code=401)
        return await call_next(request)

    @app.get("/health")
    def health() -> dict:
        return {
            "status": "ok",
            "version": __version__,
            "engine": engine,
            "device": model.device(),
            "loaded": model.key,
        }

    @app.post("/unload")
    def unload() -> dict:
        if not busy.acquire(timeout=0.5):
            return {"unloaded": False, "reason": "busy"}
        try:
            model.unload()
            return {"unloaded": True}
        finally:
            busy.release()

    @app.post("/synthesize")
    def synthesize(body: SynthesizeBody) -> StreamingResponse:
        return StreamingResponse(with_heartbeat(_run(body)), media_type="application/x-ndjson")

    def _run(body: SynthesizeBody) -> Iterator[bytes]:
        if not busy.acquire(blocking=False):
            yield _line({"event": "error", "code": "busy", "detail": "another job is running"})
            return
        try:
            yield from _synthesize(body)
        except SynthesisError as e:
            log.warning("synthesis failed: %s", e.code)
            yield _line({"event": "error", "code": e.code, "detail": e.detail[:300]})
        except Exception as e:  # noqa: BLE001 – reported to the app, logged here
            log.exception("synthesis crashed")
            yield _line({"event": "error", "code": "engine_error", "detail": f"{type(e).__name__}: {str(e)[:300]}"})
        finally:
            busy.release()

    def _synthesize(body: SynthesizeBody) -> Iterator[bytes]:
        if model.music:
            yield from _compose(body)
            return
        chunks = split_text(body.text, model.max_chars)
        if not chunks:
            raise SynthesisError("empty", "no text")
        started = time.monotonic()
        if model.key != body.model_key:
            yield _line({"event": "loading"})
            model.load(body.model_key, body.files)
        request = Request(text=body.text, language=body.language, voice=body.voice, params=body.params)
        model.prepare(request)
        log.info("synthesis: %d piece(s), %d characters, cloned=%s", len(chunks), len(body.text), bool(body.voice))
        yield _line({"event": "progress", "value": 0.02})
        rate = model.sample_rate
        parts: list[np.ndarray] = []
        for i, chunk in enumerate(chunks):
            if i:
                parts.append(audio.silence(model.gap, rate))
            parts.append(model.synthesize(chunk, request))
            yield _line({"event": "progress", "value": round((i + 1) / len(chunks) * 0.97, 3)})
        samples = np.concatenate(parts) if parts else np.zeros(0, dtype=np.float32)
        if samples.size == 0:
            raise SynthesisError("no_result", "no audio")
        wav = Path(body.output_wav)
        audio.write_wav(wav, samples, rate, {"ISFT": body.software, "ICMT": body.comment})
        if body.output_mp3:
            audio.write_mp3(Path(body.output_mp3), samples, rate, body.software, body.comment)
        duration_ms = int(samples.size * 1000 / rate)
        elapsed = time.monotonic() - started
        log.info("synthesis done: %.1f s of audio in %.1f s", duration_ms / 1000, elapsed)
        yield _line(
            {
                "event": "done",
                "duration_ms": duration_ms,
                "sample_rate": rate,
                "pieces": len(chunks),
                "device": model.device(),
                "elapsed_ms": int(elapsed * 1000),
            }
        )

    def _compose(body: SynthesizeBody) -> Iterator[bytes]:
        if not body.caption.strip() and not body.text.strip():
            raise SynthesisError("empty", "no description")
        started = time.monotonic()
        if model.key != body.model_key:
            yield _line({"event": "loading"})
            model.load(body.model_key, body.files)
        request = Request(text=body.text, language=body.language, params=body.params)
        yield _line({"event": "progress", "value": 0.02})
        # Generation runs in this thread; progress comes from ACE-Step's callback.
        events: list[float] = []
        result: dict = {}

        def work() -> None:
            try:
                result["samples"] = model.compose(request, body.caption, events.append)
            except BaseException as e:  # noqa: BLE001 – re-raised below
                result["error"] = e

        thread = threading.Thread(target=work, name="compose", daemon=True)
        thread.start()
        sent = 0.02
        try:
            while thread.is_alive():
                thread.join(0.5)
                if events and events[-1] * 0.95 > sent + 0.01:
                    sent = round(events[-1] * 0.95, 3)
                    yield _line({"event": "progress", "value": sent})
        finally:
            # A cancelled song cannot be stopped half-way: stay busy until it
            # ends, so the next one does not run on the same model beside it.
            thread.join()
        if "error" in result:
            raise result["error"]
        samples = result["samples"]
        if samples.size == 0:
            raise SynthesisError("no_result", "no audio")
        rate = model.sample_rate
        audio.write_wav(Path(body.output_wav), samples, rate, {"ISFT": body.software, "ICMT": body.comment})
        if body.output_mp3:
            audio.write_mp3(Path(body.output_mp3), samples, rate, body.software, body.comment)
        duration_ms = int(samples.shape[0] * 1000 / rate)
        elapsed = time.monotonic() - started
        log.info("song done: %.1f s of audio in %.1f s", duration_ms / 1000, elapsed)
        yield _line(
            {
                "event": "done",
                "duration_ms": duration_ms,
                "sample_rate": rate,
                "pieces": 1,
                "device": model.device(),
                "elapsed_ms": int(elapsed * 1000),
            }
        )

    return app
