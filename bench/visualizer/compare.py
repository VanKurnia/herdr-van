"""A/B one mods/media against another, on the same audio, and print who wins each aspect.

Usage: python bench/visualizer/compare.py <older-mod-dir> <newer-mod-dir>

Each version runs its own maths in its own process (compare_worker.py), so nothing is reimplemented
here: the numbers are what each version would actually draw. Lower is better for cost, latency and
leakage; higher is better for flatness-as-flat? No — see the notes printed with each row.
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
WORKER = os.path.join(HERE, "compare_worker.py")

ASPECTS = [
    # key, label, better, note
    ("window_ms", "window (ms)", "lower", "latency floor: you must fill this before a band exists"),
    ("analysis_hz", "analysis rate (Hz)", "higher", "how often a band is recomputed"),
    ("publish_hz_expected", "publish rate (Hz)", "higher", "how often the row is told"),
    ("rows", "dot rows", "higher", "vertical resolution of the picture"),
    ("band_width_hz_min", "narrowest band (Hz)", "higher", "below ~43 Hz a band is thinner than the window can resolve"),
    ("pink_flatness", "pink flatness (spread)", "lower", "calibration: pink noise must draw flat, so this is error"),
    ("music_contrast", "music shape (p50 spread)", "higher", "how much spectral shape the picture keeps"),
    ("music_variety", "variety (band sd / frame)", "higher", "how different the bars are from each other"),
    ("dot_changes_per_s", "dot changes/s (band)", "higher", "how much motion the eye actually sees"),
    ("frames_changing_per_s", "frames changing/s", "higher", "how often anything at all changes"),
    ("dsp_cpu_percent", "DSP CPU (% of core)", "lower", "the analysis alone, per second of audio"),
    ("silence_max", "silence (max bar)", "lower", "must be 0: silence is not content"),
]


def run(mod):
    out = subprocess.run([sys.executable, WORKER, mod], capture_output=True, text=True)
    if out.returncode != 0:
        print(f"  worker failed for {mod}:\n{out.stderr[-2000:]}")
        sys.exit(1)
    return json.loads(out.stdout.strip().splitlines()[-1])


def main():
    if len(sys.argv) < 3:
        print(__doc__)
        sys.exit(2)
    older, newer = sys.argv[1], sys.argv[2]
    a, b = run(older), run(newer)
    print(f"  A = {os.path.basename(os.path.dirname(older))}/{os.path.basename(older)}")
    print(f"  B = {os.path.basename(os.path.dirname(newer))}/{os.path.basename(newer)}\n")
    print(f"  {'aspect':<26} {'A (old)':>10} {'B (new)':>10}  {'winner':<7} why it matters")
    wins = {"A": 0, "B": 0, "tie": 0}
    for key, label, better, note in ASPECTS:
        va, vb = a.get(key), b.get(key)
        if va is None or vb is None:
            continue
        if abs(va - vb) < 1e-9:
            who = "tie"
        elif (vb > va) == (better == "higher"):
            who = "B"
        else:
            who = "A"
        wins[who] += 1
        print(f"  {label:<26} {va:>10} {vb:>10}  {who:<7} {note}")
    print(f"\n  tones (peak band vs the tone; off-octaves and far-band leakage, both lower is better)")
    print(f"  {'tone':<8} {'A peak':>8} {'A off':>7} {'A leak':>7} | {'B peak':>8} {'B off':>7} {'B leak':>7}")
    for hz in ("60", "250", "1000", "6000"):
        ta, tb = a["tones"][hz], b["tones"][hz]
        print(f"  {hz + ' Hz':<8} {ta['peak_hz']:>8} {ta['off_octaves']:>7} {ta['far_leak']:>7} | "
              f"{tb['peak_hz']:>8} {tb['off_octaves']:>7} {tb['far_leak']:>7}")
    print(f"\n  per-section motion (dot changes/s at each version's own row count)")
    names = list(a["sections"].keys())
    print(f"  {'section':<10} {'A':>7} {'B':>7}")
    for n in names:
        print(f"  {n:<10} {a['sections'][n]:>7} {b['sections'][n]:>7}")
    print(f"\n  score: A (old) wins {wins['A']}, B (new) wins {wins['B']}, {wins['tie']} ties")


if __name__ == "__main__":
    main()
