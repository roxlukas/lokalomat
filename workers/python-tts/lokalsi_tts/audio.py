"""WAV/MP3 output with a "generated locally with AI" mark (PRD §11)."""

from __future__ import annotations

import struct
from pathlib import Path

import numpy as np


def to_pcm16(samples: np.ndarray) -> bytes:
    clipped = np.clip(np.asarray(samples, dtype=np.float32), -1.0, 1.0)
    return (clipped * 32767.0).astype("<i2").tobytes()


def _info_chunk(tags: dict[str, str]) -> bytes:
    """RIFF `LIST/INFO` with the given four-letter tags (ISFT, ICMT, …)."""
    body = b"INFO"
    for key, value in tags.items():
        data = value.encode("utf-8") + b"\0"
        if len(data) % 2:
            data += b"\0"
        body += key.encode("ascii")[:4].ljust(4, b" ") + struct.pack("<I", len(data)) + data
    return b"LIST" + struct.pack("<I", len(body)) + body


def channels_of(samples: np.ndarray) -> int:
    """Mono `(n,)` or interleaved `(n, channels)`."""
    return 1 if samples.ndim == 1 else int(samples.shape[1])


def write_wav(path: Path, samples: np.ndarray, sample_rate: int, tags: dict[str, str]) -> None:
    pcm = to_pcm16(samples)
    ch = channels_of(samples)
    fmt = struct.pack("<HHIIHH", 1, ch, sample_rate, sample_rate * 2 * ch, 2 * ch, 16)
    info = _info_chunk(tags) if tags else b""
    riff_size = 4 + (8 + len(fmt)) + len(info) + (8 + len(pcm))
    tmp = path.with_suffix(path.suffix + ".partial")
    with open(tmp, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", riff_size) + b"WAVE")
        f.write(b"fmt " + struct.pack("<I", len(fmt)) + fmt)
        f.write(info)
        f.write(b"data" + struct.pack("<I", len(pcm)) + pcm)
    tmp.replace(path)


def _syncsafe(n: int) -> bytes:
    return bytes([(n >> 21) & 0x7F, (n >> 14) & 0x7F, (n >> 7) & 0x7F, n & 0x7F])


def _text_frame(frame_id: str, text: str) -> bytes:
    # ID3v2.3 frame, UTF-16 with BOM (encoding 1).
    data = b"\x01" + text.encode("utf-16")
    return frame_id.encode("ascii") + struct.pack(">I", len(data)) + b"\0\0" + data


def _comment_frame(text: str) -> bytes:
    data = b"\x01" + b"eng" + "".encode("utf-16") + b"\0\0" + text.encode("utf-16")
    return b"COMM" + struct.pack(">I", len(data)) + b"\0\0" + data


def id3_tag(software: str, comment: str, title: str = "") -> bytes:
    frames = _text_frame("TSSE", software) + _comment_frame(comment)
    if title:
        frames += _text_frame("TIT2", title)
    return b"ID3\x03\x00\x00" + _syncsafe(len(frames)) + frames


def write_mp3(path: Path, samples: np.ndarray, sample_rate: int, software: str, comment: str) -> None:
    import lameenc

    encoder = lameenc.Encoder()
    ch = channels_of(samples)
    encoder.set_bit_rate(128 if ch == 1 else 192)
    encoder.set_in_sample_rate(sample_rate)
    encoder.set_channels(ch)
    encoder.set_quality(2)
    data = encoder.encode(to_pcm16(samples)) + encoder.flush()
    tmp = path.with_suffix(path.suffix + ".partial")
    with open(tmp, "wb") as f:
        f.write(id3_tag(software, comment))
        f.write(data)
    tmp.replace(path)


def silence(seconds: float, sample_rate: int) -> np.ndarray:
    return np.zeros(int(seconds * sample_rate), dtype=np.float32)
