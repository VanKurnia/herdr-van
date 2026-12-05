"""Produce the k-means init `pywal.py` would use, as `{"centroids": [...]}`.

The reference seeds `np.random.default_rng(7).choice(n, k, replace=False)` over
the same 96x96 OKLab sample. Rust cannot reproduce PCG64 + SeedSequence, so the
harness injects these centroids instead and compares the Lloyd loop alone.

Read-only tool for parity work: it must not change `pywal.py`.
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

import numpy as np  # noqa: E402
import pywal  # noqa: E402
from PIL import Image  # noqa: E402


def centroids(path, k=10, seed=7, side=96):
    img = Image.open(path).convert("RGB")
    img.thumbnail((side, side), Image.LANCZOS)
    px = np.asarray(img).astype(np.float32) / 255.0
    sample = pywal.to_oklab(px).reshape(-1, 3)
    rng = np.random.default_rng(seed)
    picked = rng.choice(len(sample), min(k, len(sample)), replace=False)
    return [[float(v) for v in sample[i]] for i in picked]


if __name__ == "__main__":
    print(json.dumps({"centroids": centroids(sys.argv[1])}))
