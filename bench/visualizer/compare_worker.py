"""Measure one version of mods/media and print JSON. Driven by compare.py.

Works on both versions of the mod: the baseline reads a band's loudest bin through `level()`, the
current one sums a band's energy through `band_level()`. Each version runs its *own* maths, so the
numbers compare what shipped, not a reimplementation of it.
"""

import importlib
import json
import math
import os
import sys
import time
import wave

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
MOD = sys.argv[1]
CAPTURE = sys.argv[2] if len(sys.argv) > 2 else os.path.join(ROOT, "bench", "visualizer", "capture.wav")

sys.path.insert(0, MOD)
for vendor in (os.path.join(MOD, "vendor"), os.path.expanduser("~/.config/herdr-app/mods/media/vendor")):
    if os.path.isdir(vendor):
        sys.path.insert(0, vendor)
        break

import numpy as np  # noqa: E402

L = importlib.import_module("levels")
SUMS = hasattr(L, "band_level")  # the new maths sums a band's energy; the old one took its peak bin

HOP = getattr(L, "HOP", L.BLOCK)
FFT_N = getattr(L, "FFT_SIZE", L.BLOCK)
WINDOW = np.hanning(L.BLOCK).astype(np.float32)
DT = HOP / L.RATE


def band_edges():
    """Each band's (low_hz, high_hz), whichever geometry this version uses."""
    if SUMS:
        hz = L.RATE / FFT_N
        return [(a * hz, b * hz) for a, b in L.BAND_RANGES]
    hz = L.RATE / L.BLOCK
    return [(a * hz, b * hz) for a, b in L.BAND_RANGES]


EDGES = band_edges()
CENTRES = [(a + b) / 2 for a, b in EDGES]


def rows_for(bar_h=71.4):
    """How many dot rows this version can draw, from its own sky.js and the row's geometry."""
    pitch, base, dot = 6, 10, 4
    path = os.path.join(MOD, "sky.js")
    if os.path.exists(path):
        for line in open(path, encoding="utf-8"):
            text = line.strip()
            for name, key in ((pitch, "const PITCH_Y ="), (base, "const BASE ="), (dot, "const DOT =")):
                if text.startswith(key):
                    if key.startswith("const PITCH_Y"):
                        pitch = int(text.split("=")[1].split(";")[0].strip())
                    elif key.startswith("const BASE"):
                        base = int(text.split("=")[1].split(";")[0].strip())
                    else:
                        dot = int(text.split("=")[1].split(";")[0].strip())
    return max(2, min(12, int((bar_h - base - pitch - 4) // pitch)))


ROWS = rows_for()


def analyse(chunk):
    if SUMS:
        power = np.abs(np.fft.rfft(chunk * WINDOW, n=FFT_N)) ** 2
        energy = np.add.reduceat(power, L.BAND_EDGES[:-1])
        return [L.band_level(float(e)) for e in energy]
    spec = np.abs(np.fft.rfft(chunk * WINDOW))
    return [L.level(float(spec[a:b].max()) / L.LOUDNESS) for a, b in L.BAND_RANGES]


def pipeline(signal):
    prev = [0.0] * L.BANDS
    peak = 1.0
    out = []
    smooth = getattr(L, "smooth", None)
    for start in range(0, len(signal) - L.BLOCK, HOP):
        fresh = analyse(signal[start : start + L.BLOCK])
        if smooth:
            fresh = smooth(fresh)
        prev = L.envelope(fresh, prev, DT)
        drawn, peak = L.gain(prev, peak, DT)
        out.append(drawn)
    return np.array(out)


def pink(seconds=4.0, seed=3):
    rng = np.random.default_rng(seed)
    n = int(seconds * L.RATE)
    white = rng.standard_normal(n)
    spec = np.fft.rfft(white)
    freqs = np.fft.rfftfreq(n, 1.0 / L.RATE)
    freqs[0] = freqs[1]
    out = np.fft.irfft(spec / np.sqrt(freqs), n)
    return (out / (np.abs(out).max() * 1.2)).astype(np.float32)


def tone(hz, seconds=2.0, amp=0.5):
    t = np.arange(int(seconds * L.RATE)) / L.RATE
    return (amp * np.sin(2 * math.pi * hz * t)).astype(np.float32)


def capture():
    if not os.path.exists(CAPTURE):
        return pink(8.0)
    with wave.open(CAPTURE, "rb") as w:
        raw = w.readframes(w.getnframes())
    return np.frombuffer(raw, dtype=np.int16).astype(np.float32) / 32767.0


def motion(matrix):
    """Dot changes per second: what the eye sees move, at this version's row count."""
    dots = np.round(matrix * ROWS)
    seconds = len(matrix) * DT
    per_band = [np.sum(np.diff(dots[:, b]) != 0) / seconds for b in range(L.BANDS)]
    diff = np.diff(dots, axis=0)
    changed_any = np.mean(np.any(diff != 0, axis=1)) * (1.0 / DT)
    return float(np.mean(per_band)), float(changed_any), dots


SECTIONS = [("sub-bass", 0, 2), ("bass", 2, 6), ("low-mid", 6, 10), ("voice", 10, 15),
            ("presence", 15, 19), ("treble", 19, 24), ("air", 24, 28)]

result = {
    "label": os.path.basename(os.path.dirname(MOD)) or MOD,
    "mod": MOD,
    "bands": L.BANDS,
    "window_ms": round(L.BLOCK / L.RATE * 1000, 1),
    "analysis_hz": round(L.RATE / HOP, 1),
    "publish_hz_expected": round(1.0 / getattr(__import__("store"), "LEVELS_EVERY_S", L.BLOCK / L.RATE), 1),
    "rows": ROWS,
    "band_width_hz_min": round(min(b - a for a, b in EDGES), 1),
    "band_width_hz_max": round(max(b - a for a, b in EDGES), 1),
    "top_band_hz": round(EDGES[-1][1], 0),
    "low_band_hz": round(EDGES[0][0], 0),
}

# --- accuracy: calibration and geometry ---
pk = np.percentile(pipeline(pink()), 50, axis=0)
result["pink_flatness"] = round(float(pk.max() - pk.min()), 3)

tones = {}
for hz in (60, 250, 1000, 6000):
    row = np.percentile(pipeline(tone(hz)), 50, axis=0)
    peak_band = int(row.argmax())
    centre = CENTRES[peak_band]
    far = [v for i, v in enumerate(row) if abs(i - peak_band) > 2]
    tones[str(hz)] = {
        "peak_hz": round(centre, 0),
        "off_octaves": round(abs(math.log2(max(centre, 1) / hz)), 2),
        "far_leak": round(float(max(far)), 3),
        "peak_level": round(float(row[peak_band]), 3),
    }
result["tones"] = tones

silence = pipeline(np.zeros(L.BLOCK * 8, dtype=np.float32))
result["silence_max"] = round(float(silence.max()), 3)

# --- content: shape, variety, motion ---
music = capture()
m = pipeline(music)
p50 = np.percentile(m, 50, axis=0)
result["music_contrast"] = round(float(p50.max() - p50.min()), 3)
result["music_variety"] = round(float(np.mean(np.std(m, axis=1))), 3)
per_band_changes, frames_changing, dots = motion(m)
result["dot_changes_per_s"] = round(per_band_changes, 2)
result["frames_changing_per_s"] = round(frames_changing, 2)
sections = {}
for name, a, b in SECTIONS:
    mean = m[:, a:b].mean(axis=1)
    d = np.round(mean * ROWS)
    sections[name] = round(float(np.sum(np.diff(d) != 0) / (len(m) * DT)), 2)
result["sections"] = sections

# --- DSP cost: CPU per second of audio, best of three ---
pipeline(music)
best = 1e9
for _ in range(3):
    cpu = time.process_time()
    pipeline(music)
    best = min(best, (time.process_time() - cpu) / (len(music) / L.RATE) * 100)
result["dsp_cpu_percent"] = round(best, 2)

print(json.dumps(result))
