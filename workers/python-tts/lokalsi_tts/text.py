"""Splits long text into chunks the models can speak in one go."""

from __future__ import annotations

import re

_SENTENCE_END = re.compile(r"(?<=[.!?…])[\"”»)]*\s+")
_SOFT_BREAK = re.compile(r"(?<=[,;:–—])\s+")


def _split_long(sentence: str, max_chars: int) -> list[str]:
    if len(sentence) <= max_chars:
        return [sentence]
    parts: list[str] = []
    for piece in _SOFT_BREAK.split(sentence):
        while len(piece) > max_chars:
            cut = piece.rfind(" ", 0, max_chars)
            if cut <= 0:
                cut = max_chars
            parts.append(piece[:cut].strip())
            piece = piece[cut:].strip()
        if piece:
            parts.append(piece)
    return parts


def split_text(text: str, max_chars: int = 250) -> list[str]:
    """Paragraphs → sentences → (if too long) clauses → words, then joins
    neighbouring short pieces up to `max_chars`. Never returns empty chunks."""
    chunks: list[str] = []
    for paragraph in re.split(r"\n\s*\n", text.strip()):
        paragraph = " ".join(paragraph.split())
        if not paragraph:
            continue
        pieces: list[str] = []
        for sentence in _SENTENCE_END.split(paragraph):
            sentence = sentence.strip()
            if sentence:
                pieces.extend(_split_long(sentence, max_chars))
        current = ""
        for piece in pieces:
            if current and len(current) + 1 + len(piece) > max_chars:
                chunks.append(current)
                current = piece
            else:
                current = f"{current} {piece}" if current else piece
        if current:
            chunks.append(current)
    return chunks
