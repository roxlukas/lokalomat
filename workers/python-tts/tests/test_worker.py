"""`python -m unittest discover -s tests` inside an environment of the worker."""

from __future__ import annotations

import struct
import tempfile
import unittest
from pathlib import Path

import numpy as np

from lokalsi_tts import audio
from lokalsi_tts.text import split_text


class SplitText(unittest.TestCase):
    def test_short_text_is_one_chunk(self) -> None:
        self.assertEqual(split_text("Dzień dobry. Jak się masz?"), ["Dzień dobry. Jak się masz?"])

    def test_sentences_are_grouped_up_to_the_limit(self) -> None:
        text = "Ala ma kota. " * 30
        chunks = split_text(text, 60)
        self.assertTrue(all(len(c) <= 60 for c in chunks), chunks)
        self.assertEqual(" ".join(chunks).count("Ala"), 30)

    def test_long_sentence_breaks_on_commas_then_words(self) -> None:
        text = ", ".join(["słowo " * 12] * 5)
        chunks = split_text(text, 80)
        self.assertTrue(all(0 < len(c) <= 80 for c in chunks), chunks)

    def test_paragraphs_and_empty_input(self) -> None:
        self.assertEqual(split_text("Pierwszy.\n\n\nDrugi."), ["Pierwszy.", "Drugi."])
        self.assertEqual(split_text("   \n "), [])


class Output(unittest.TestCase):
    def test_wav_has_info_chunk_and_pcm(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "a.wav"
            audio.write_wav(path, np.array([0.0, 0.5, -1.5], dtype=np.float32), 22050, {"ICMT": "AI"})
            data = path.read_bytes()
            self.assertEqual(data[:4], b"RIFF")
            self.assertEqual(struct.unpack("<I", data[4:8])[0], len(data) - 8)
            self.assertIn(b"INFOICMT", data)
            pcm = data[data.index(b"data") + 8 :]
            self.assertEqual(struct.unpack("<3h", pcm), (0, 16383, -32767))

    def test_stereo_wav_header(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "s.wav"
            audio.write_wav(path, np.zeros((480, 2), dtype=np.float32), 48000, {})
            data = path.read_bytes()
            channels, rate, byte_rate, align = struct.unpack("<HIIH", data[22:34])
            self.assertEqual((channels, rate, byte_rate, align), (2, 48000, 192000, 4))
            self.assertEqual(struct.unpack("<I", data[40:44])[0], 480 * 4)

    def test_mp3_starts_with_id3(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "a.mp3"
            audio.write_mp3(path, np.zeros(22050, dtype=np.float32), 22050, "Lubito AI Studio", "AI")
            data = path.read_bytes()
            self.assertEqual(data[:3], b"ID3")
            self.assertIn(b"TSSE", data)
            self.assertGreater(len(data), 200)


if __name__ == "__main__":
    unittest.main()



class KeepFloat32(unittest.TestCase):
    def test_module_computes_in_float32_and_stays_float16(self) -> None:
        try:
            import torch
        except ImportError:
            self.skipTest("torch is not installed in this environment")
        from lokalsi_tts.adapters.ace_step import keep_float32

        seen = []

        class Probe(torch.nn.Module):
            def __init__(self) -> None:
                super().__init__()
                self.weight = torch.nn.Parameter(torch.ones(2))

            def forward(self, x, *, extra):
                seen.append((x.dtype, extra["h"].dtype, self.weight.dtype))
                return {"out": x * 40_000 / 2, "mask": extra["mask"]}

        m = Probe().half()
        keep_float32(m)
        x = torch.full((2,), 3.0, dtype=torch.float16)
        out = m(x, extra={"h": x, "mask": torch.ones(2, dtype=torch.bool)})
        self.assertEqual(seen, [(torch.float32, torch.float32, torch.float32)])
        self.assertEqual(out["out"].dtype, torch.float16)
        self.assertEqual(out["mask"].dtype, torch.bool)
        self.assertEqual(m.weight.dtype, torch.float16)
        self.assertTrue(torch.isfinite(out["out"]).all())  # 60 000 overflows only in float16 maths


class CpuOffload(unittest.TestCase):
    def test_offload_follows_vram_except_on_windows(self) -> None:
        from lokalsi_tts.adapters.ace_step import use_cpu_offload

        self.assertTrue(use_cpu_offload(8.0, 20.0, "linux"))
        self.assertFalse(use_cpu_offload(24.0, 20.0, "linux"))
        self.assertFalse(use_cpu_offload(0.0, 20.0, "linux"))  # no GPU
        self.assertFalse(use_cpu_offload(8.0, 20.0, "win32"))


class VoxCpm(unittest.TestCase):
    def test_text_in_leading_brackets_is_read_out(self) -> None:
        from lokalsi_tts.adapters.voxcpm import plain_text

        self.assertEqual(plain_text("(Uwaga) Zaczynamy."), "Uwaga, Zaczynamy.")
        self.assertEqual(plain_text("（a） b (c)"), "a, b (c)")
        self.assertEqual(plain_text("(Tylko nawias)"), "Tylko nawias")
        self.assertEqual(plain_text("Zwykły (tekst)."), "Zwykły (tekst).")
        self.assertEqual(plain_text("()"), "")

    def _adapter(self):
        """Adapter with a stand-in model that records the voice of every piece."""
        try:
            import torch
        except ImportError:
            self.skipTest("torch is not installed in this environment")
        from lokalsi_tts.adapters.voxcpm import VoxCpmAdapter

        calls: list = []

        class Model:
            sample_rate = 48_000

            def build_prompt_cache(self, reference_wav_path):
                import soundfile

                calls.append(("encode", soundfile.info(reference_wav_path).duration))
                return f"voice {len(calls)}"

            def generate_with_prompt_cache(self, target_text, prompt_cache, **_kw):
                calls.append((target_text, prompt_cache))
                return torch.ones(1, 480), None, None

        adapter = VoxCpmAdapter()
        adapter._model = Model()
        return adapter, calls

    def test_one_voice_for_the_whole_text_without_a_recording(self) -> None:
        from lokalsi_tts.adapters.base import Request

        adapter, calls = self._adapter()
        request = Request(text="a b")
        for _ in range(2):  # the next job gets a new voice
            adapter.prepare(request)
            adapter.synthesize("a", request)
            adapter.synthesize("b", request)
        self.assertEqual(
            calls,
            [("a", None), ("encode", 0.01), ("b", "voice 2"), ("a", None), ("encode", 0.01), ("b", "voice 5")],
        )

    def test_a_recording_is_read_once(self) -> None:
        from lokalsi_tts.adapters.base import Request, SynthesisError

        adapter, calls = self._adapter()
        with tempfile.TemporaryDirectory() as d:
            voice = Path(d) / "v.wav"
            # A five-minute recording: the model hears only its beginning.
            audio.write_wav(voice, np.zeros(300 * 8000, dtype=np.float32), 8000, {})
            request = Request(text="a", voice=str(voice))
            for _ in range(2):
                adapter.prepare(request)
                adapter.synthesize("a", request)
        self.assertEqual(calls, [("encode", 30.0), ("a", "voice 1"), ("a", "voice 1")])
        with self.assertRaises(SynthesisError):
            adapter.prepare(Request(text="a", voice="missing.wav"))


class Heartbeat(unittest.TestCase):
    def test_silence_is_filled_and_events_keep_their_order(self) -> None:
        import json
        import time

        from lokalsi_tts.server import with_heartbeat

        def events():
            yield b'{"event": "loading"}\n'
            time.sleep(0.5)
            yield b'{"event": "done"}\n'

        names = [json.loads(line)["event"] for line in with_heartbeat(events(), 0.1)]
        self.assertEqual((names[0], names[-1]), ("loading", "done"))
        self.assertGreaterEqual(names.count("alive"), 2)
        self.assertEqual(set(names), {"loading", "alive", "done"})

    def test_a_gone_reader_closes_the_work(self) -> None:
        import threading

        from lokalsi_tts.server import with_heartbeat

        closed = threading.Event()
        went_on = threading.Event()
        gate = threading.Event()

        def events():
            try:
                yield b"1\n"
                gate.wait(5)
                yield b"2\n"
                yield b"3\n"
                went_on.set()
            finally:
                closed.set()

        stream = with_heartbeat(events(), 0.1)
        next(stream)
        stream.close()
        gate.set()
        self.assertTrue(closed.wait(5))
        self.assertFalse(went_on.is_set())


class ExitWithStdin(unittest.TestCase):
    def test_worker_stops_when_the_app_closes_stdin(self) -> None:
        import subprocess
        import sys

        root = Path(__file__).resolve().parents[1]
        # Others may still use sys.stdin while the watcher waits (regression:
        # isatty() blocked on the reader's lock and the worker never started).
        code = (
            "import sys, time; from lokalsi_tts.__main__ import watch_stdin; watch_stdin(); "
            "time.sleep(0.3); sys.stdin.isatty(); print('started', flush=True); time.sleep(60)"
        )
        proc = subprocess.Popen(
            [sys.executable, "-c", code],
            cwd=root,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            self.assertEqual(proc.stdout.readline().strip(), b"started")
            proc.stdin.close()
            self.assertEqual(proc.wait(timeout=20), 0)
            self.assertIn(b"the app went away", proc.stderr.read())
        finally:
            proc.kill()
