"""Generate a wallpaper and a theme from a cover, so the window follows what is playing.

One picture in, two files out:

  backgrounds/pywal-<hash>.png   the base wallpaper's grid, re-hued to the cover's backdrop and
                                 tone-matched so its flat band *is* the theme's background
  themes/pywal.json              the cover's hues in tokyo-night's proportions, with every role
                                 lifted until it clears the contrast tokyo-night already reaches

Called by main.js with the cover to read; prints one JSON object on success.

Why the theme is not sampled from the picture directly: a cover's pixels are mostly mid-tones, and a
theme made of them is unreadable. What is taken from the art is the **hue** of each role and which
cluster becomes the accent; the lightness and chroma come from a theme known to work, then get
lifted per role until they meet that theme's own contrast. Readability is therefore never worse
than the base theme, whatever the picture.

The backdrop is the one place the art sets the amount of colour as well as its hue: a white cover
measures almost no chroma, so the window stays grey, and the tint scales up with the art's own. Hue
is averaged as a chroma vector, never as an angle — angles average to colours the picture never had,
and an empty set of them averages to red.

Hue slots the art does not supply (a green for `done`, a magenta for the terminal) are borrowed from
the base theme: inventing a hue a picture never shows is worse than keeping one that reads correctly.
A sleeve with no colour at all (a monochrome or duotone cover) supplies no hue for anything — its mean
chroma vector is zero length, and the only angle that vector offers is 0 degrees, red — so every slot
is borrowed and the window is the theme's own, as grey as the art it follows.
"""

import argparse
import hashlib
import json
import math
import os
import sys
from pathlib import Path

# numpy and Pillow are not importable from every interpreter this can be started with (the scoop
# python's own build is newer than the wheels installed for it), so the shared vendor/ at the home
# root — where tools/sync-from-live.ps1 installs every mod's requirements — is read first.
MODS = Path(__file__).resolve().parents[1]
VENDOR = MODS.parent / "vendor"
if VENDOR.is_dir() and str(VENDOR) not in sys.path:
    sys.path.insert(0, str(VENDOR))

import numpy as np  # noqa: E402
from PIL import Image  # noqa: E402

BASE_THEME = "tokyo-night"
BASE_WALLPAPER = "tokyo-grid.png"
THEME_NAME = "pywal"
PITCH, OFFSET = 20, 10  # the reference grid's spacing and its half-pitch offset
TINT_CHROMA = 0.055  # backdrop chroma at which the window takes its full tint; below it, less
NO_HUE = 0.01  # a mean chroma under this is not a colour: its angle is arithmetic, not the art


# ---- colour space -----------------------------------------------------------


def srgb_to_lin(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, 12.92 * c, 1.055 * c ** (1 / 2.4) - 0.055)


def to_oklab(rgb):
    r, g, b = (srgb_to_lin(rgb[..., i]) for i in range(3))
    l = np.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
    m = np.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
    s = np.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
    return np.stack([
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ], axis=-1)


def to_rgb(lab):
    L, a, b = lab[..., 0], lab[..., 1], lab[..., 2]
    l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3
    return lin_to_srgb(np.stack([
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ], axis=-1))


def hex_to_rgb(value):
    value = value.lstrip("#")
    return np.array([int(value[i:i + 2], 16) for i in (0, 2, 4)], dtype=np.float32) / 255.0


def lch(lum, chroma, hue):
    rad = math.radians(hue)
    return to_rgb(np.array([lum, chroma * math.cos(rad), chroma * math.sin(rad)], dtype=np.float32))


def as_hex(rgb01):
    r, g, b = (int(round(float(v) * 255)) for v in np.clip(rgb01, 0, 1))
    return f"#{r:02x}{g:02x}{b:02x}"


def oklch(value):
    """A `#rrggbb` colour's lightness, chroma and hue in degrees."""
    lab = to_oklab(hex_to_rgb(value))
    return (float(lab[0]), float(math.hypot(lab[1], lab[2])),
            math.degrees(math.atan2(lab[2], lab[1])) % 360)


def contrast(a, b):
    """WCAG contrast ratio between two #rrggbb colours."""

    def luminance(hexv):
        r, g, bl = srgb_to_lin(hex_to_rgb(hexv))
        return float(0.2126 * r + 0.7152 * g + 0.0722 * bl)

    lo, hi = sorted((luminance(a), luminance(b)))
    return (hi + 0.05) / (lo + 0.05)


# ---- the art ----------------------------------------------------------------


def clusters(path, k=10, iterations=30, seed=7, side=96):
    """The cover's palette, as k clusters in OKLab.

    The picture is thumbnailed to `side` px first: a cover carries its own palette at that size, and
    k-means then runs on ~9 k pixels instead of ~58 k. The seed is fixed so the same cover always
    yields the same theme.
    """
    img = Image.open(path).convert("RGB")
    img.thumbnail((side, side), Image.LANCZOS)
    px = np.asarray(img).astype(np.float32) / 255.0
    sample = to_oklab(px).reshape(-1, 3)
    rng = np.random.default_rng(seed)
    cent = sample[rng.choice(len(sample), min(k, len(sample)), replace=False)].copy()
    k = len(cent)
    for _ in range(iterations):
        idx = ((sample[:, None, :] - cent[None, :, :]) ** 2).sum(axis=2).argmin(axis=1)
        for i in range(k):
            hit = idx == i
            if hit.any():
                cent[i] = sample[hit].mean(axis=0)
    share = np.bincount(idx, minlength=k) / len(idx)
    out = []
    for i in range(k):
        L, a, b = (float(v) for v in cent[i])
        out.append({"share": float(share[i]), "L": L, "C": math.hypot(a, b),
                    "hue": math.degrees(math.atan2(b, a)) % 360, "hex": as_hex(to_rgb(cent[i]))})
    return out


def hue_gap(a, b):
    d = abs((a - b) % 360)
    return min(d, 360 - d)


def band_hue(cl, band, taken):
    """A hue from a cluster inside a hue band, ignoring clusters already spoken for.

    Statuses keep their meaning: `blocked` reads red, `working` amber, `done` green, in every theme.
    The art decides *which* red and how much chroma, but not whether red means stop. None when the
    band holds no colour: the role then keeps the hue the theme already uses for it.
    """
    lo, hi = band
    found = []
    for c in cl:
        if any(c is t for t in taken) or c["C"] < 0.02:
            continue
        inside = (lo <= c["hue"] <= hi) if lo <= hi else (c["hue"] >= lo or c["hue"] <= hi)
        if inside:
            found.append(c)
    return max(found, key=lambda c: c["share"] * c["C"])["hue"] if found else None


def separate(hue, taken, minimum=28.0, prefer=-1):
    """Nudge a hue until it is tellable apart from every hue already taken.

    Two roles that land on the same hue paint the same colour, and a status nobody can tell from
    another is worse than one whose hue was nudged. `prefer` decides which way to walk when the
    first step collides: a red that clashes with the art's accent walks down into crimson rather
    than up into amber, so the statuses do not all pile onto the warm side of the wheel.
    """
    for direction in (prefer, -prefer):
        candidate, step = hue, 0
        while step < 360 and any(hue_gap(candidate, t) < minimum for t in taken):
            step += 10
            candidate = (candidate + direction * 10) % 360
        if not any(hue_gap(candidate, t) < minimum for t in taken):
            return candidate
    return hue


def backdrop(cl):
    """The art's backdrop hue and chroma, as the mean of chroma *vectors*.

    Averaging hue angles is not averaging colours: a dark blue at 270 and a dark red at 10 average to
    140, a green neither contains. The length of the mean is the chroma the art carries, which is what
    says how much tint the window should take; the hue is None when that length is nothing, because a
    zero vector has no direction and the only angle it can be given is 0 degrees — red.

    The pool is the dark clusters, since the backdrop is a background; an art with none contributes its
    darkest third instead.
    """
    dark = [c for c in cl if c["L"] < 0.38]
    pool = dark or sorted(cl, key=lambda c: c["L"])[:max(1, len(cl) // 3)]
    weight = sum(c["share"] for c in pool) or 1.0
    a = sum(c["share"] * c["C"] * math.cos(math.radians(c["hue"])) for c in pool) / weight
    b = sum(c["share"] * c["C"] * math.sin(math.radians(c["hue"])) for c in pool) / weight
    chroma = math.hypot(a, b)
    return (math.degrees(math.atan2(b, a)) % 360 if chroma >= NO_HUE else None), chroma


def roles(cl):
    """Which cluster each role's hue comes from; None where the art has no colour for it.

    Kept apart from the theme it will be completed with: what the art says, and only that.
    """
    hue_dark, chroma_dark = backdrop(cl)
    mids = [c for c in cl if 0.45 < c["L"] < 0.9 and c["C"] > 0.05]
    coloured = [c for c in cl if c["C"] > 0.02]
    pool = mids or coloured
    accent = max(pool, key=lambda c: c["share"] * c["C"]) if pool else None
    taken = [accent] if accent else []
    return {
        "hue_dark": hue_dark,
        "tint": min(1.0, chroma_dark / TINT_CHROMA),
        "accent": accent,
        "hue_accent": accent["hue"] if accent else None,
        "hue_blocked": band_hue(cl, (340, 40), taken),
        "hue_working": band_hue(cl, (40, 105), taken),
        "hue_done": band_hue(cl, (105, 180), taken),
    }


def floors(base):
    """The contrast each role must reach: what the base theme already achieves, plus a little."""
    if not base:
        return {"foreground": 7.0, "muted": 3.0, "accent": 4.5, "blocked": 4.5, "working": 4.5, "done": 4.5}
    bg = base["background"]
    out = {}
    for role in ("foreground", "muted", "accent", "blocked", "working", "done"):
        colour = base.get("colors", {}).get(role) or base.get(role)
        out[role] = (contrast(colour, bg) * 1.03) if colour else 4.5
    return out


def fitted(lum, chroma, hue, floor, bg):
    """The colour at this hue and chroma, lifted in lightness until it clears `floor` on `bg`."""
    level, colour = lum, as_hex(lch(lum, chroma, hue))
    while contrast(colour, bg) < floor and level < 0.95:
        level = min(0.95, level + 0.01)
        colour = as_hex(lch(level, chroma, hue))
    return colour


# The hues of last resort, for a person whose theme says nothing about a role either.
FALLBACK_HUES = {"accent": 250.0, "blocked": 25.0, "working": 55.0, "done": 140.0,
                 "magenta": 305.0, "cyan": 215.0}
ANSI_OF = {"magenta": 5, "cyan": 6}  # roles the base theme only has as an ANSI slot


def own_colour(base, role):
    """The colour `role` has in the base theme, as lightness, chroma and hue."""
    base = base or {}
    value = base.get("colors", {}).get(role) or base.get(role)
    if not value and role in ANSI_OF:
        value = (base.get("ansi") or [None] * 16)[ANSI_OF[role]]
    if value:
        return oklch(value)
    return 0.700, 0.130, FALLBACK_HUES[role]


def give_way(hue, borrowed, taken, prefer):
    """The art's hue where it has one and a borrowed one otherwise, kept clear of the hues in `taken`."""
    return separate(borrowed if hue is None else hue, taken, prefer=prefer)


def build_theme(r, base):
    need = floors(base)
    # With no backdrop hue from the art, `tint` is 0 and every chroma it scales is 0 too, so the
    # surfaces are neutral whatever angle they are built at.
    hue = r["hue_dark"] if r["hue_dark"] is not None else 0.0
    tint = r["tint"]  # how much of the backdrop hue the art earns: it scales every chroma taken from it
    own = {role: own_colour(base, role) for role in ("accent", "blocked", "working", "done", "magenta", "cyan")}
    accent = r["accent"]
    accent_l = min(0.80, max(0.62, accent["L"] if accent else own["accent"][0]))
    accent_c = min(0.16, max(0.10, accent["C"] if accent else own["accent"][1]))
    # A role whose hue the art does not have keeps the one the person's theme already uses for it: a
    # hue invented for a colourless sleeve is red, and a red status on a grey window is a lie about
    # what is playing. Whatever the source, two roles on one hue would paint one colour, so each walks
    # off the ones settled before it.
    hue_accent = r["hue_accent"] if r["hue_accent"] is not None else own["accent"][2]
    hue_blocked = give_way(r["hue_blocked"], own["blocked"][2], [hue_accent], prefer=-1)
    hue_working = give_way(r["hue_working"], own["working"][2], [hue_accent, hue_blocked], prefer=1)
    hue_done = give_way(r["hue_done"], own["done"][2], [hue_accent, hue_blocked, hue_working], prefer=1)
    bg = as_hex(lch(0.225, 0.025 * tint, hue))
    colors = {
        "background": bg,
        "surface": as_hex(lch(0.205, 0.020 * tint, hue)),
        "popover": as_hex(lch(0.205, 0.020 * tint, hue)),
        "raised": as_hex(lch(0.265, 0.030 * tint, hue)),
        "hover": as_hex(lch(0.265, 0.030 * tint, hue)),
        "border": as_hex(lch(0.265, 0.030 * tint, hue)),
        "input": as_hex(lch(0.320, 0.035 * tint, hue)),
        "foreground": fitted(0.850, 0.055 * tint, hue, need["foreground"], bg),
        "muted": fitted(0.560, 0.065 * tint, hue, need["muted"], bg),
        "accent": fitted(accent_l, accent_c, hue_accent, need["accent"], bg),
        "selection": as_hex(lch(0.320, 0.060 * tint, hue_accent)),
        "working": fitted(0.780, 0.135, hue_working, need["working"], bg),
        "blocked": fitted(0.660, 0.170, hue_blocked, need["blocked"], bg),
        "done": fitted(0.760, 0.120, hue_done, need["done"], bg),
    }
    colors["dim"] = colors["muted"]
    colors["idle"] = colors["muted"]
    colors["unknown"] = colors["muted"]
    colors["accent_foreground"] = colors["background"]

    # The two slots no role covers are the base theme's own magenta and cyan, walked off the hues in
    # use only when the art claimed one of them.
    taken = [hue, hue_accent, hue_blocked, hue_working, hue_done]
    slots = {0: hue, 1: hue_blocked, 2: hue_done, 3: hue_working, 4: hue_accent,
             5: separate(own["magenta"][2], taken), 6: separate(own["cyan"][2], taken)}
    ansi = []
    for slot in range(16):
        if slot == 0:
            ansi.append(as_hex(lch(0.180, 0.020 * tint, hue)))
        elif slot == 7:
            ansi.append(as_hex(lch(0.780, 0.030 * tint, hue)))
        elif slot == 8:
            ansi.append(as_hex(lch(0.330, 0.050 * tint, hue)))
        elif slot == 15:
            ansi.append(as_hex(lch(0.900, 0.030 * tint, hue)))
        else:
            lowered = 9 <= slot <= 14
            ansi.append(as_hex(lch(0.780 if lowered else 0.680, 0.160 if lowered else 0.150, slots[slot % 8])))
    return {
        "background": colors["background"],
        "foreground": colors["foreground"],
        "selection": colors["selection"],
        "cursor": colors["foreground"],
        "ansi": ansi,
        "colors": colors,
    }


def report(theme, base):
    need = floors(base)
    rows = []
    for role in ("foreground", "muted", "accent", "blocked", "working", "done"):
        ratio = contrast(theme["colors"][role], theme["background"])
        rows.append({"role": role, "colour": theme["colors"][role],
                     "contrast": round(ratio, 2), "floor": round(need[role], 2), "ok": ratio >= need[role]})
    return rows


# ---- the wallpaper ----------------------------------------------------------

def load_wallpaper(path):
    return np.asarray(Image.open(path).convert("RGB")).astype(np.float32)


def fit_wallpaper(ref):
    """Measure the base wallpaper into (row ramp, grid deltas, geometry)."""
    height, width, _ = ref.shape
    pitch, offset = PITCH, OFFSET
    luma = ref @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    rows = np.flatnonzero((luma > 13).mean(axis=1) > 0.5)
    cols = np.flatnonzero((luma > 13).mean(axis=0) > 0.2)
    if rows.size > 1:
        pitch = int(np.median(np.diff(rows)))
        offset = int(rows[0])
    grid_rows = np.arange(offset, height, pitch)
    grid_cols = np.arange(offset, width, pitch)
    gap_rows = np.array([y for y in range(height) if (y - offset) % pitch != 0])
    base = ref[gap_rows].mean(axis=1)
    dh = np.array([ref[y].reshape(-1, 3).mean(axis=0) - ref[y - 4].reshape(-1, 3).mean(axis=0)
                   for y in grid_rows if y >= 4])
    alive = np.flatnonzero(dh.max(axis=1) > 0.5)
    horizon = (int(grid_rows[4 + alive[-1]]) + pitch) if alive.size else height
    flat = base[gap_rows >= horizon].mean(axis=0) if (gap_rows >= horizon).any() else base[-1]
    x = int(grid_cols[0]) if grid_cols.size else 0
    dv = np.array([ref[y, x] - ref[y, max(0, x - 2)] for y in range(height)])
    return {"size": (width, height), "stops_y": gap_rows.astype(np.float32), "stops_c": base,
            "flat": flat, "horizon": horizon, "pitch": pitch, "offset": offset, "dh": dh, "dv": dv}


def paint_wallpaper(model):
    width, height = model["size"]
    pitch, offset = model["pitch"], model["offset"]
    horizon = model["horizon"]
    ys = np.arange(height, dtype=np.float32)
    img = np.zeros((height, width, 3), np.float32)
    for c in range(3):
        img[:, :, c] = np.interp(ys, model["stops_y"], model["stops_c"][:, c], right=model["flat"][c])[:, None]
    dh = np.repeat(model["dh"], pitch, axis=0)[:height] if model["dh"].size else None
    if dh is not None and dh.shape[0] < height:
        dh = np.vstack([dh, np.zeros((height - dh.shape[0], 3), np.float32)])
    for y in np.arange(offset, height, pitch):
        if y >= horizon:
            break
        img[y] += dh[min(y, dh.shape[0] - 1)]
    dv = model["dv"]
    for x in np.arange(offset, width, pitch):
        end = min(int(horizon), height)
        img[:end, x] += dv[:end]
    return np.clip(img, 0, 255)


def recolor_model(model, hue, target_hex):
    """Hue-shift and tone-match the wallpaper's *stops*, not its pixels.

    The picture is a vertical ramp plus thin grid deltas, so all of its colour sits in a few thousand
    stop values, while converting 3.7 M pixels costs seconds. The grid's deltas are additive brightness
    measured off the base wallpaper and carry no hue of their own, so they stay as measured.

    The tone: the last 15% of the ramp is the flat band under the grid's horizon, and that band is
    moved to the theme's background lightness, so the wallpaper *is* the background the theme names
    rather than a neighbouring shade. Lightness moves by an offset, not a scale, so the grid keeps
    the contrast it had against its backdrop.

    `hue` is None when the art has none, and then the ramp keeps the hue it already has: a sleeve with
    no colour does not earn a shift, and a shift to a zero-chroma hue is a shift to red.
    """
    stops = to_oklab(model["stops_c"] / 255.0)
    L, chroma = stops[..., 0], np.hypot(stops[..., 1], stops[..., 2])
    tail = slice(int(len(L) * 0.85), None)
    flat_l = float(stops[tail, 0].mean())
    flat_c = max(1e-4, float(chroma[tail].mean()))

    target = to_oklab(hex_to_rgb(target_hex))
    target_c = float(np.hypot(target[1], target[2]))
    scale = min(2.0, max(0.2, target_c / flat_c))
    rad = None if hue is None else math.radians(hue)

    def turn(lum, a, b):
        mag = np.hypot(a, b) * scale
        angle = np.arctan2(b, a) if rad is None else rad
        return to_rgb(np.stack([np.clip(lum + (target[0] - flat_l), 0, 1),
                                mag * np.cos(angle),
                                mag * np.sin(angle)], axis=-1)) * 255.0

    flat = to_oklab(model["flat"] / 255.0)
    flat_colour = turn(flat[0], flat[1], flat[2])
    return dict(model,
                stops_c=np.clip(turn(L, stops[..., 1], stops[..., 2]), 0, 255),
                flat=np.clip(flat_colour, 0, 255))


# ---- the pi theme -----------------------------------------------------------
#
# pi (the coding agent) has its own theme system: a JSON document of interface roles, stricter than
# herdr's (an unknown or missing token is a rejected theme). Mapping the same palette onto it here,
# in the pass that already builds herdr's theme, is what lets one cover colour both apps — and it is
# why pi needs no extension: while the active theme is a custom one, pi watches its themes folder and
# reloads the file when it changes (`startThemeWatcher` in pi's theme.js).

PI_THEME_NAME = "artwork"


def rgb_of(value):
    value = str(value or "").lstrip("#")
    if len(value) == 3:
        value = "".join(c * 2 for c in value)
    if len(value) != 6:
        return None
    try:
        return tuple(int(value[i:i + 2], 16) for i in (0, 2, 4))
    except ValueError:
        return None


def hex_of(rgb):
    return "#" + "".join(f"{max(0, min(255, round(v))):02x}" for v in rgb)


def mix(a, b, t):
    """`a` moved `t` of the way toward `b`, or `a` when either is not a colour."""
    start, end = rgb_of(a), rgb_of(b)
    if start is None or end is None:
        return a
    return hex_of(tuple(s + (e - s) * t for s, e in zip(start, end)))


def pi_theme(palette):
    """pi's theme document for one herdr palette, key for key with the themes pi ships.

    Colour roles come straight from the palette — herdr already lifted each of them until it clears
    the contrast the base theme reaches, so nothing here has to measure anything. The roles the
    palette has no slot for (a deeper accent, the tinted tool panels) are mixed from it, which is the
    only place that has to know both colour systems. `palette` may be herdr's generated theme or the
    base one: they share a shape, so the same mapping covers "follow the artwork" and "put it back".
    """
    c = palette.get("colors") or {}
    ansi = palette.get("ansi") or []

    def slot(index, fallback):
        return ansi[index] if len(ansi) > index else fallback

    bg = c.get("background") or palette.get("background") or "#16161e"
    foreground = c.get("foreground") or palette.get("foreground") or "#c0caf5"
    accent = c.get("accent") or "#7aa2f7"
    surface = c.get("surface") or mix(bg, foreground, 0.04)
    muted = c.get("muted") or mix(foreground, bg, 0.45)
    dim = c.get("dim") or mix(foreground, bg, 0.65)
    border = c.get("border") or mix(bg, foreground, 0.18)
    success = c.get("done") or "#9ece6a"
    error = c.get("blocked") or "#f7768e"
    warning = c.get("working") or "#e0af68"
    selection = c.get("selection") or palette.get("selection") or mix(bg, accent, 0.28)

    darker = mix(bg, "#000000", 0.45)
    bright = mix(foreground, "#ffffff", 0.35)
    accent_deep = mix(accent, bg, 0.42)
    cyan = slot(14, slot(6, accent))
    teal = slot(6, cyan)
    purple = slot(5, accent)
    orange = slot(9, slot(3, warning))
    blue = slot(12, slot(4, cyan))
    input_bg = mix(bg, foreground, 0.06)

    colors = {
        "accent": accent,
        "border": border,
        "borderAccent": accent,
        "borderMuted": darker,
        "success": success,
        "error": error,
        "warning": warning,
        "muted": muted,
        "dim": dim,
        "text": foreground,
        "thinkingText": muted,
        "selectedBg": selection,
        "scrollbarTrack": darker,
        "scrollbarThumb": border,
        "searchMatchBg": accent_deep,
        "searchMatchText": bright,
        "userMessageBg": surface,
        "userMessageText": foreground,
        "customMessageBg": input_bg,
        "customMessageText": foreground,
        "customMessageLabel": accent,
        "toolPendingBg": input_bg,
        "toolSuccessBg": mix(surface, success, 0.14),
        "toolErrorBg": mix(surface, error, 0.16),
        "toolTitle": bright,
        "toolOutput": muted,
        "mdHeading": accent,
        "mdLink": cyan,
        "mdLinkUrl": dim,
        "mdCode": teal,
        "mdCodeBlock": foreground,
        "mdCodeBlockBorder": border,
        "mdQuote": muted,
        "mdQuoteBorder": accent_deep,
        "mdHr": border,
        "mdListBullet": cyan,
        "toolDiffAdded": success,
        "toolDiffRemoved": error,
        "toolDiffContext": dim,
        "syntaxComment": dim,
        "syntaxKeyword": purple,
        "syntaxFunction": accent,
        "syntaxVariable": bright,
        "syntaxString": success,
        "syntaxNumber": orange,
        "syntaxType": cyan,
        "syntaxOperator": blue,
        "syntaxPunctuation": muted,
        "thinkingOff": darker,
        "thinkingMinimal": dim,
        "thinkingLow": accent_deep,
        "thinkingMedium": accent,
        "thinkingHigh": cyan,
        "thinkingXhigh": purple,
        "thinkingMax": warning,
        "bashMode": success,
    }
    return {
        "$schema": "https://pi.dev/schemas/theme.schema.json",
        "name": PI_THEME_NAME,
        "appearance": "dark",
        "colors": colors,
        "export": {"pageBg": darker, "cardBg": bg, "infoBg": selection},
    }


def write_theme_file(palette, agent_dir):
    """`<agent dir>/themes/artwork.json` — the file a client reloads while it is the active theme."""
    target = Path(agent_dir).expanduser() / "themes" / f"{PI_THEME_NAME}.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(pi_theme(palette), indent=2) + "\n", encoding="utf-8")
    return target


def write_pi_theme(palette, explicit_dir=None):
    """pi's copy: the file pi reloads while `artwork` is the theme it has active."""
    raw = explicit_dir or os.environ.get("PI_CODING_AGENT_DIR") or (Path.home() / ".pi" / "agent")
    return write_theme_file(palette, raw)


def write_pig_theme(palette, explicit_dir=None):
    """PiG's copy: same document, same roles — PiG reloads the active user theme the same way."""
    raw = explicit_dir or os.environ.get("PIG_CODING_AGENT_DIR") or (Path.home() / ".pig" / "agent")
    return write_theme_file(palette, raw)


# ---- entry ------------------------------------------------------------------


def cached_model(ref_path, data_dir):
    """The base wallpaper's fit, computed once and kept: it depends only on that file.

    Fitting is the expensive half (~10 s: per-row scans over 2560x1440); painting and recolouring are
    a fraction of that. A song cannot wait ten seconds, so the measurement is cached under a key
    that changes with the base wallpaper, and a changed base simply refits.
    """
    stat = ref_path.stat()
    key = f"model-{stat.st_size}-{int(stat.st_mtime)}.npz"
    path = Path(data_dir) / key
    if path.exists():
        try:
            with np.load(path) as z:
                return {"size": tuple(int(v) for v in z["size"]), "stops_y": z["stops_y"],
                        "stops_c": z["stops_c"], "flat": z["flat"], "horizon": float(z["horizon"]),
                        "pitch": int(z["pitch"]), "offset": int(z["offset"]), "dh": z["dh"], "dv": z["dv"]}
        except Exception as error:  # a truncated or older cache must not break playback
            print(f"pywal: cache unreadable ({error}), refitting", file=sys.stderr)
    model = fit_wallpaper(load_wallpaper(ref_path))
    Path(data_dir).mkdir(parents=True, exist_ok=True)
    np.savez(path, size=np.array(model["size"]), stops_y=model["stops_y"], stops_c=model["stops_c"],
             flat=model["flat"], horizon=np.array(model["horizon"]), pitch=np.array(model["pitch"]),
             offset=np.array(model["offset"]), dh=model["dh"], dv=model["dv"])
    for old in Path(data_dir).glob("model-*.npz"):
        if old != path:
            old.unlink()
    return model


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--cover", help="artwork to read")
    ap.add_argument("--app-home", required=True)
    ap.add_argument("--size", default="2560x1440", help="wallpaper size, WxH")
    ap.add_argument("--data-dir", help="where the cached fit lives; default beside the app home")
    ap.add_argument("--title", default="", help="what to call the track in the report")
    ap.add_argument("--write-pi-theme", action="store_true",
                    help="also colour pi: <pi agent dir>/themes/artwork.json")
    ap.add_argument("--pi-agent-dir", help="pi's agent folder; default PI_CODING_AGENT_DIR or ~/.pi/agent")
    ap.add_argument("--write-pig-theme", action="store_true",
                    help="also colour PiG: <pig agent dir>/themes/artwork.json")
    ap.add_argument("--pig-agent-dir", help="PiG's agent folder; default PIG_CODING_AGENT_DIR or ~/.pig/agent")
    ap.add_argument("--base", action="store_true",
                    help="map the base theme instead of a cover and write nothing else (put pi back)")
    args = ap.parse_args(argv)

    home = Path(args.app_home)
    base_path = home / "themes" / f"{BASE_THEME}.json"
    base = json.loads(base_path.read_text(encoding="utf-8")) if base_path.exists() else None

    # The restore path: no cover is read, and only the clients have to hear about it.
    if args.base:
        if base is None:
            print(json.dumps({"ok": False, "error": f"no base theme at {base_path}"}))
            return 1
        target = write_pi_theme(base, args.pi_agent_dir) if args.write_pi_theme else None
        pig_target = write_pig_theme(base, args.pig_agent_dir) if args.write_pig_theme else None
        print(json.dumps({"ok": True, "base": True, "pi_theme": str(target) if target else None,
                          "pig_theme": str(pig_target) if pig_target else None}))
        return 0

    if not args.cover:
        print(json.dumps({"ok": False, "error": "--cover is required unless --base is given"}))
        return 1
    cover = Path(args.cover)
    if not cover.exists():
        print(json.dumps({"ok": False, "error": f"no cover at {cover}"}))
        return 1
    ref_path = home / "backgrounds" / BASE_WALLPAPER
    if not ref_path.exists():
        print(json.dumps({"ok": False, "error": f"no base wallpaper at {ref_path}"}))
        return 1

    # The art, and the roles its clusters take.
    cl = clusters(cover)
    r = roles(cl)
    theme = build_theme(r, base)
    # One palette, three windows: pi and PiG read the colours herdr's theme just got, mapped onto
    # their roles.
    pi_target = write_pi_theme(theme, args.pi_agent_dir) if args.write_pi_theme else None
    pig_target = write_pig_theme(theme, args.pig_agent_dir) if args.write_pig_theme else None

    # The wallpaper: the base's grid, re-hued, then toned so its flat band is the theme background.
    width, height = (int(v) for v in args.size.lower().split("x"))
    model = cached_model(ref_path, args.data_dir or (home / "data" / "herdr-van" / "herdr-media-pywal"))
    scale = height / model["size"][1]
    if abs(scale - 1.0) > 0.01:
        model = dict(model, size=(width, height), pitch=max(2, int(round(model["pitch"] * scale))),
                     offset=int(round(model["offset"] * scale)), horizon=model["horizon"] * scale)
    art = paint_wallpaper(recolor_model(model, r["hue_dark"], theme["background"]))
    flat_hex = as_hex(art[height - 40:].reshape(-1, 3).mean(axis=0) / 255.0)

    # The wallpaper is named after its own pixels: the app caches images by name, so a name that outlives
    # its content serves the old picture. The cover's own digest stays in the payload for the log.
    digest = hashlib.sha1(cover.read_bytes()).hexdigest()[:12]
    pixels = hashlib.sha1(art.round().astype(np.uint8).tobytes()).hexdigest()[:12]
    wall_path = home / "backgrounds" / f"pywal-{pixels}.png"
    Image.fromarray(art.round().astype(np.uint8)).save(wall_path)

    theme_path = home / "themes" / f"{THEME_NAME}.json"
    theme_path.write_text(json.dumps(theme, indent=2) + "\n", encoding="utf-8")

    # Older generations are retired: the layout can only point at one, and a name never reused means
    # the app's image cache cannot serve a stale picture for a new name.
    for old in (home / "backgrounds").glob("pywal-*.png"):
        if old != wall_path:
            old.unlink()

    print(json.dumps({
        "ok": True,
        "theme": THEME_NAME,
        "theme_path": str(theme_path),
        "wallpaper": f"backgrounds/{wall_path.name}",
        "wallpaper_path": str(wall_path),
        "digest": digest,
        "title": args.title,
        "hues": {
            "backdrop": None if r["hue_dark"] is None else round(r["hue_dark"]),
            **{role: round(oklch(theme["colors"][role])[2])
               for role in ("accent", "blocked", "working", "done")},
        },
        "roles": report(theme, base),
        "flat": flat_hex,
        "background": theme["background"],
        "pi_theme": str(pi_target) if pi_target else None,
        "pig_theme": str(pig_target) if pig_target else None,
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
