"""`python -m lokalsi_tts --engine piper --port 5000` (token in LOKALSI_TTS_TOKEN)."""

from __future__ import annotations

import argparse
import logging
import os
import sys
import threading

ENGINES = ("piper", "chatterbox", "voxcpm", "ace-step")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="lokalsi-tts")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--engine", choices=ENGINES, required=True)
    parser.add_argument("--verbose", action="store_true")
    parser.add_argument(
        "--exit-with-stdin",
        action="store_true",
        help="stop when stdin closes (the app holds the other end)",
    )
    args = parser.parse_args(argv)

    logging.basicConfig(
        stream=sys.stderr,
        level=logging.DEBUG if args.verbose else logging.INFO,
        format="%(levelname)s %(name)s: %(message)s",
    )
    token = os.environ.get("LOKALSI_TTS_TOKEN", "")
    if len(token) < 16:
        logging.getLogger("lokalsi_tts").error("LOKALSI_TTS_TOKEN is missing or too short")
        return 2

    if args.exit_with_stdin:
        watch_stdin()

    import uvicorn

    from .server import create_app

    app = create_app(token=token, engine=args.engine)
    logging.getLogger("lokalsi_tts").info("worker starting: engine=%s port=%d", args.engine, args.port)
    uvicorn.run(app, host=args.host, port=args.port, log_level="warning", access_log=False)
    return 0


def watch_stdin() -> None:
    """Exit when the app goes away, even if it could not stop us.

    The app keeps a pipe to our stdin open while it runs. When it exits or
    crashes the pipe closes; without this the worker would keep its model in
    RAM and VRAM, and the next worker would run out of memory.
    """

    # Only this thread may touch the pipe: a blocked read holds the lock of
    # `sys.stdin`, and libraries that look at stdin while importing (isatty)
    # would hang. Everyone else gets an empty stdin.
    pipe = os.dup(0)
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    sys.stdin = open(0, encoding="utf-8", closefd=False)

    def wait() -> None:
        try:
            while os.read(pipe, 4096):
                pass
        except OSError:
            pass
        logging.getLogger("lokalsi_tts").warning("the app went away; worker stops")
        os._exit(0)

    threading.Thread(target=wait, name="stdin-watch", daemon=True).start()


if __name__ == "__main__":
    sys.exit(main())
