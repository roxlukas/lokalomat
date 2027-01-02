# ADR 0077: VoxCPM2, a second voice cloning model

- Status: accepted; the owner's listening test is open
- Date: 2027-01-02

## Context

ADR 0018 chose Chatterbox Multilingual V3 for cloned voices and left VoxCPM2 (OpenBMB) for later.
Chatterbox is no longer maintained and its PyTorch 2.6 does not run on RTX 50 cards. VoxCPM2 is
maintained, Apache-2.0, speaks 30 languages including Polish and makes 48 kHz sound
(Chatterbox: 24 kHz).

## Measurements

RTX 3090 24 GB, i5-11400F, Windows 11, driver 610.88. The same three Polish texts and the same
30 s recording (with consent) through both worker adapters; words checked with whisper
large-v3-turbo q5_0. Whisper writes numbers as digits, which counts as errors for both models.

| | Chatterbox V3 | VoxCPM2 |
|---|---|---|
| News, 33 words | 14.3 s of speech in 14.6 s, WER 11 % | 14.2 s in 28.3 s, WER 11 % |
| Dialogue | 8.6 s in 8.4 s, WER 5 % | 8.6 s in 15.8 s, WER 0 % |
| Tongue twisters | 9.7 s in 9.4 s, WER 12 % | 9.6 s in 16.9 s, WER 15 % |
| Speed | ≈ 1.0× real time | ≈ 0.5× real time |
| GPU memory reserved by PyTorch | 4.0 GB | 6.6 GB while reading the voice, 6.1 GB while speaking |

- One run per text, so differences of a few percent mean nothing.
- The speed is limited by the processor: the model makes thousands of small GPU calls and the
  card works at about half load. The publisher's 3.3× on an RTX 4090 was not reproduced.
- Six diffusion steps instead of ten gave 0.79×, four gave 0.91×. How they sound was not judged,
  so the publisher's ten stay.

Through the app's own code (`CLONER=voxcpm2:bf16 m4_acceptance`, empty engine folder, 20 s voice
sample): environment installed in 322 s, 6.0 GB on disk; 10.6 s of speech in 75 s with the worker
start and model load, then 11.5 s in 28 s (≈ 0.41×). Whisper understood the whole text.

## Decision

1. **Second choice, not the default.** VoxCPM2 stands after Chatterbox in the catalogue, so a
   cloned voice uses Chatterbox when both are downloaded and none is chosen.
2. **Own environment** `voxcpm` (ADR 0018): `voxcpm` 2.0.3, PyTorch 2.7.1 (CUDA 12.8 from driver
   570, else 12.6, else the processor). `overrides-voxcpm.txt` drops the web demo, training, model
   hub, denoiser and text normalisation packages: 59 packages are left.
3. **No code from the model repository.** `tokenization_voxcpm2.py` is not in the catalogue; the
   package does the same itself. `audiovae.pth` is loaded with `weights_only=True`.
4. **Adapter** (`adapters/voxcpm.py`):
   - the recording is encoded once per voice and only its first 30 s: encoding is the peak of GPU
     memory and recordings may have five minutes;
   - without a recording the model invents a new voice on every call, so the first piece of a text
     becomes the reference for the rest;
   - brackets at the start of a text are a voice description for the model and are not read out;
     the adapter rewrites `(note) text` as `note, text`;
   - no `torch.compile`: it was not tested, and it needs a long warm-up.
5. **Speed estimate**: a work kind of its own (`TtsDiffusion`), calibrated with the numbers above.
   An RTX 3090 shows "slow", which is true.

## Consequences

- VoxCPM2 adds no watermark (Chatterbox does). The consent statement and the "generated locally
  with AI" mark in the files work as for every voice.
- Not tested: 8 GB cards, RTX 50, Linux, macOS, and a computer without a graphics card.
- Left for later: a voice from a description, style hints, cloning with a transcript, fewer
  diffusion steps.
