"""Lubito AI Studio speech synthesis worker (PRD §4.3, ADR 0018).

Runs one engine environment (`piper` or `chatterbox`) behind a small FastAPI
server on 127.0.0.1. The desktop app starts it, owns the token and kills it.
Text and audio contents are never logged.
"""

__version__ = "0.1.0"
