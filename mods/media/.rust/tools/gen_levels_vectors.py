"""Golden vectors for the Rust port, generated from the reference implementation.

Read-only use of `mods/media/levels.py`: it holds the geometry and the level curves, and nothing
else. The FFT, the Hann window, the band reduction and the median-of-five live in `helper.py`,
which imports `soundcard` and `winrt` and cannot run headless, so the block pipeline is repeated
here line for line (it is about fifteen lines of numpy) rather than imported.

    python tools/gen_levels_vectors.py

Writes `tests/vectors/geometry.json`, `spectrum.json`, `pipeline.json`, `curves.json` and
`pipeline.wav` next to this crate.
"""

import json
import os
import sys
import wave

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
MOD = os.path.dirname(CRATE)
sys.path.insert(0, MOD)

from levels import (  # noqa: E402
    BAND_EDGES,
    BANDS,
    BLOCK,
    CHUNK,
    FFT_SIZE,
    HOP,
    RATE,
    VOICE_BINS,
    band_centres,
    band_level,
    envelope,
    gain,
    smooth,
    voice_activity,
)

OUT = os.path.join(CRATE, "tests", "vectors")
WINDOW = np.hanning(BLOCK).astype(np.float32)


def synthetic(n, seed=11):
    """A repeatable broadband buffer: a few tones, a little noise, and a quiet tail."""
    rng = np.random.default_rng(seed)
    t = np.arange(n) / RATE
    sig = (
        0.30 * np.sin(2 * np.pi * (90 + 600 * t) * t)
        + 0.20 * np.sin(2 * np.pi * 440 * t)
        + 0.12 * np.sin(2 * np.pi * 3200 * t)
        + 0.04 * rng.standard_normal(n)
    )
    return np.clip(sig, -1.0, 1.0).astype(np.float32)


def sweep_then_silence_then_tone(rate):
    """The end-to-end vector: a sweep, a gap, then a steady tone over a low bass note."""
    n = int(rate * 1.6)
    t = np.arange(n) / rate
    sig = np.zeros(n)
    first = int(rate * 0.4)
    second = int(rate * 0.8)
    still = np.arange(first) / rate
    sig[:first] = 0.50 * np.sin(2 * np.pi * (200 + 2800 * still / 0.4) * still)
    sig[second:] = 0.40 * np.sin(2 * np.pi * 1000 * t[second:]) + 0.20 * np.sin(
        2 * np.pi * 100 * t[second:]
    )
    return np.clip(sig, -1.0, 1.0)


def write_wav(path, samples):
    pcm = np.round(np.asarray(samples) * 32767.0).astype("<i2")
    with wave.open(path, "wb") as fh:
        fh.setnchannels(1)
        fh.setsampwidth(2)
        fh.setframerate(RATE)
        fh.writeframes(pcm.tobytes())
    return pcm.astype(np.float32) / 32768.0


def block_pipeline(samples):
    """`helper.py`'s audio loop with a fixed hop clock, so the vector is deterministic."""
    fresh_levels = [0.0] * BANDS
    drawn_peak = 1.0
    voice_hist = []
    score_hist = []
    history = np.zeros(BLOCK, dtype=np.float32)
    since_analysis = 0
    dt = CHUNK / RATE
    hops = []
    for start in range(0, len(samples) - CHUNK + 1, CHUNK):
        mono = samples[start : start + CHUNK]
        history[:-CHUNK] = history[CHUNK:]
        history[-CHUNK:] = mono
        since_analysis += len(mono)
        if since_analysis < HOP:
            continue
        since_analysis = 0
        power = np.abs(np.fft.rfft(history * WINDOW, n=FFT_SIZE)) ** 2
        energy = np.add.reduceat(power, BAND_EDGES[:-1])
        fresh = [band_level(float(e)) for e in energy]
        voice_power = power[VOICE_BINS[0] : VOICE_BINS[1]] + 1e-12
        flatness = float(np.exp(np.mean(np.log(voice_power))) / np.mean(voice_power))
        score = voice_activity(fresh, voice_hist, flatness, RATE / HOP)
        score_hist.append(score)
        del score_hist[:-5]
        voice = float(np.median(score_hist))
        fresh_levels = envelope(smooth(fresh), fresh_levels, dt)
        drawn, drawn_peak = gain(fresh_levels, drawn_peak, dt)
        hops.append([[round(float(v), 2) for v in drawn], round(float(voice), 2)])
    return hops


def main():
    os.makedirs(OUT, exist_ok=True)

    geometry = {
        "bands": BANDS,
        "rate": RATE,
        "block": BLOCK,
        "chunk": CHUNK,
        "hop": HOP,
        "fft_size": FFT_SIZE,
        "band_edges": BAND_EDGES,
        "voice_bins": list(VOICE_BINS),
        "band_centres": band_centres(),
        "frame_hz": RATE / HOP,
        "keep_frames": max(8, int(round((24 * BLOCK / RATE) * (RATE / HOP)))),
    }
    with open(os.path.join(OUT, "geometry.json"), "w", encoding="utf-8") as fh:
        json.dump(geometry, fh, indent=1)

    # One windowed, zero-padded transform of a fixed buffer.
    probe = synthetic(BLOCK)
    power = np.abs(np.fft.rfft(probe * WINDOW, n=FFT_SIZE)) ** 2
    with open(os.path.join(OUT, "spectrum.json"), "w", encoding="utf-8") as fh:
        json.dump(
            {
                "input": [float(v) for v in probe],
                "power": [float(v) for v in power],
                "dtype": "complex64",
            },
            fh,
        )

    samples = write_wav(os.path.join(OUT, "pipeline.wav"), sweep_then_silence_then_tone(RATE))
    hops = block_pipeline(samples)
    with open(os.path.join(OUT, "pipeline.json"), "w", encoding="utf-8") as fh:
        json.dump({"dt": CHUNK / RATE, "hops": hops}, fh)

    # The three curves, over a fixed sequence, so the port is checked without a spectrum.
    levels_a = [0.05 * i for i in range(BANDS)]
    levels_b = [0.9 - 0.03 * i for i in range(BANDS)]
    previous = [0.2] * BANDS
    steps = []
    for index, dt in enumerate([0.0232, 0.0232, 0.05, 0.0, 0.2]):
        fresh = levels_a if index % 2 == 0 else levels_b
        smoothed = smooth(fresh)
        before = list(previous)
        previous = envelope(smoothed, previous, dt)
        scaled, peak = gain(previous, 0.8, dt)
        steps.append(
            {
                "fresh": fresh,
                "prev": before,
                "dt": dt,
                "envelope": previous,
                "gain_levels": scaled,
                "gain_peak": peak,
            }
        )
    history = []
    voices = []
    for i, fresh in enumerate([levels_a, levels_b, [0.0] * BANDS, levels_b]):
        voices.append(voice_activity(fresh, history, 0.3, RATE / HOP))
    flatness_cases = []
    for flatness in [None, 0.1, 0.45, 0.9]:
        hist = []
        flatness_cases.append(voice_activity(levels_b, hist, flatness, RATE / HOP))
    with open(os.path.join(OUT, "curves.json"), "w", encoding="utf-8") as fh:
        json.dump({"steps": steps, "voices": voices, "flatness": flatness_cases}, fh)

    print("wrote", OUT)


def cover_vectors():
    """The re-encode, checked against the reference's own output bytes."""
    import store
    from PIL import Image, ImageDraw

    source = Image.new("RGBA", (700, 700), (26, 28, 44, 255))
    draw = ImageDraw.Draw(source)
    for y in range(700):
        for x in range(0, 700, 70):
            draw.line([(x, y), (x + 70, y)], fill=(20 + y // 5, 40 + (x // 7) % 200, 120 + y // 9, 255))
    draw.ellipse([120, 220, 580, 660], fill=(232, 96, 64, 255))
    draw.rectangle([200, 80, 500, 300], fill=(70, 180, 220, 255))
    draw.polygon([(60, 660), (700, 300), (700, 700)], fill=(250, 226, 120, 255))
    source_path = os.path.join(OUT, "cover-source.png")
    source.save(source_path)
    body = source_path and open(source_path, "rb").read()
    cases = []
    for px, cut, span in ((240, 0.056, 0.888), (128, 0.25, 0.6), (512, 0.0, 1.0)):
        expected = store.shrink_cover(body, px, cut, span)
        name = "cover-py-%d.png" % px
        with open(os.path.join(OUT, name), "wb") as fh:
            fh.write(expected)
        cases.append({"px": px, "cut": cut, "span": span, "expected": name})
    with open(os.path.join(OUT, "cover.json"), "w", encoding="utf-8") as fh:
        json.dump({"source": "cover-source.png", "cases": cases}, fh, indent=1)


if __name__ == "__main__":
    main()
    cover_vectors()
