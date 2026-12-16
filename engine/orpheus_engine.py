#!/usr/bin/env python3
"""Orpheus stem separation engine.

Orpheus runs this inside its own virtual environment (made by the app's
"Set up stem separation" button) to split a song into stems with Demucs.
It reads and writes WAV files itself, so it doesn't depend on torchaudio's
audio I/O, which changes between releases.

    orpheus_engine.py check
    orpheus_engine.py separate IN.wav OUT_DIR [--model htdemucs_6s] [--device auto|cpu|cuda]
                               [--shifts N] [--overlap 0.25]

Progress lines on stdout look like `progress 0.42`; the last line is
`done <stem> <stem> ...` or `error <message>`.
"""

import argparse
import json
import os
import sys


def emit(*parts):
    print(*parts, flush=True)


def device_for(choice):
    import torch

    if choice != "auto":
        return choice
    if torch.cuda.is_available():  # true for NVIDIA CUDA and AMD ROCm builds
        return "cuda"
    if getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
        return "mps"
    return "cpu"


def check():
    info = {"python": sys.version.split()[0]}
    try:
        import torch

        info["torch"] = torch.__version__
        info["device"] = device_for("auto")
        if info["device"] == "cuda":
            info["gpu"] = torch.cuda.get_device_name(0)
        import demucs

        info["demucs"] = getattr(demucs, "__version__", "?")
        info["ok"] = True
    except Exception as e:  # noqa: BLE001
        info["ok"] = False
        info["error"] = str(e)
    emit(json.dumps(info))
    return 0 if info["ok"] else 1


class Progress:
    """Stands in for tqdm inside demucs.apply so we can report progress."""

    def __init__(self, total_segments):
        self.total = max(1, total_segments)
        self.done = 0

    def __call__(self, iterable, **_kw):
        for x in iterable:
            yield x
            self.done += 1
            emit("progress", f"{min(self.done / self.total, 1.0):.3f}")


def separate(args):
    import numpy as np
    import soundfile as sf
    import torch
    from demucs import apply as dapply
    from demucs.pretrained import get_model

    dev = device_for(args.device)
    emit("device", dev)
    model = get_model(args.model)
    model.eval()
    wav, sr = sf.read(args.input, dtype="float32", always_2d=True)
    if sr != model.samplerate:
        emit("error", f"expected {model.samplerate} Hz audio, got {sr}")
        return 1
    x = torch.from_numpy(wav.T.copy())
    if x.shape[0] == 1:
        x = x.repeat(2, 1)
    ref = x.mean(0)
    mean, std = ref.mean(), ref.std() + 1e-8
    x = (x - mean) / std

    # demucs.apply uses tqdm.tqdm for its progress bar; count its segments
    seg = float(getattr(model, "segment", 7.8))
    if hasattr(model, "models"):
        seg = float(getattr(model.models[0], "segment", seg))
    length = x.shape[-1] / sr
    stride = seg * (1 - args.overlap)
    n_models = len(getattr(model, "models", [model]))
    total = n_models * max(1, args.shifts) * (int(length / stride) + 1)
    prog = Progress(total)
    dapply.tqdm.tqdm = prog

    with torch.no_grad():
        out = dapply.apply_model(
            model,
            x[None],
            device=dev,
            shifts=args.shifts,
            split=True,
            overlap=args.overlap,
            progress=True,
        )[0]
    out = out * std + mean
    os.makedirs(args.out_dir, exist_ok=True)
    names = []
    for name, src in zip(model.sources, out):
        a = src.cpu().numpy().T.astype(np.float32)
        sf.write(os.path.join(args.out_dir, f"{name}.wav"), a, sr, subtype="FLOAT")
        names.append(name)
    emit("done", *names)
    return 0


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("check")
    s = sub.add_parser("separate")
    s.add_argument("input")
    s.add_argument("out_dir")
    s.add_argument("--model", default="htdemucs_6s")
    s.add_argument("--device", default="auto")
    s.add_argument("--shifts", type=int, default=1)
    s.add_argument("--overlap", type=float, default=0.25)
    a = p.parse_args()
    try:
        if a.cmd == "check":
            return check()
        return separate(a)
    except Exception as e:  # noqa: BLE001
        emit("error", str(e).replace("\n", " "))
        return 1


if __name__ == "__main__":
    sys.exit(main())
