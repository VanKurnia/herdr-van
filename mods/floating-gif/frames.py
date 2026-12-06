"""Turns a GIF into one PNG per frame, the way a GIF player does it.

`image()` draws a GIF's first frame and nothing else, so a GIF animates here only if
the frames are handed over one at a time. A GIF player also has to composite the
frames itself: GIF stores each frame as a *patch* with its own rectangle and a
disposal method, and a delay per frame (1/100 s). Pillow's GIF plugin already
composites and applies disposal, which is why this uses it rather than decoding LZW
by hand — and why the output is plain PNGs, so the mod needs no GIF knowledge at all.

One PNG per frame, not one sprite sheet: the window that draws a mod is only as big
as its content, so a 2880 px sheet would make the window 2880 px wide. A cell-sized
image keeps the window exactly the size of the box the person sees.

Run once per GIF — the mod caches by the file's size and mtime:

    python frames.py "<gif>" "<cache dir>" [--fps 12] [--width 240]

Prints one JSON object on stdout; errors go to stderr with a non-zero exit, so the
mod can show the reason instead of an empty box.

Why the alpha work: most GIFs are a character on a flat colour with no transparency
at all, and `image()` draws over whatever is behind it, so the flat background is
keyed out here — flood filled from the border, so a dark pixel *inside* the drawing
is never eaten — and the edge is feathered. A GIF with real transparency keeps it.
"""

import json
import os
import shutil
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageSequence
from scipy import ndimage

MAX_FPS = 20
MIN_FPS = 4
MAX_FRAMES = 220  # a longer GIF is sampled down to this, even if that drops frames
BROWSER_SLOW = 100  # ms; a browser treats a GIF frame that asks for less than 20 ms as 100 ms
SLOWEST = 20  # ms


def fail(message):
    print(message, file=sys.stderr)
    sys.exit(1)


def frame_delay(frame):
    """A GIF frame's own delay in ms, the way a browser reads it.

    Delays are stored in 1/100 s, and a frame that asks for 0 or 10 ms is a real case:
    encoders write it meaning "as fast as possible", which browsers turn into 100 ms. A
    frame that declares nothing at all means the same thing.
    """
    delay = frame.info.get("duration", 0) or 0
    return BROWSER_SLOW if delay < SLOWEST else delay


def sampled_frames(image, fps):
    """The frames to keep, evenly in *time*: a GIF's delays vary frame to frame.

    `pending` is carried over rather than reset, so a 40 ms GIF sampled at 12 fps
    keeps every second frame across the whole loop instead of drifting into a
    different speed by the end.
    """
    intervals = []
    pending = 0.0
    step = 1000.0 / max(MIN_FPS, min(MAX_FPS, fps))
    keep = []
    for index, frame in enumerate(ImageSequence.Iterator(image)):
        delay = frame_delay(frame)
        intervals.append(delay)
        pending += delay
        if pending >= step:
            pending -= step
            keep.append(index)
            if len(keep) >= MAX_FRAMES:
                break
    if not keep:
        keep = [0]
    return keep, intervals


def has_alpha(image, keep):
    """True when the GIF carries real transparency, so nothing needs keying."""
    for index in keep[:8]:
        image.seek(index)
        if "transparency" in image.info or image.mode in ("RGBA", "LA"):
            rgba = image.convert("RGBA")
            if rgba.getchannel("A").getextrema()[0] < 250:
                return True
    return False


def key_flat_background(rgba):
    """Cut a flat surrounding colour out, keeping anything it encloses.

    The mask is flood filled from the border only: a background-coloured pixel
    inside the character (an outline, a black sock) is not connected to the frame's
    edge and stays opaque, which a plain colour distance would get wrong.
    """
    a = np.asarray(rgba)
    h, w = a.shape[:2]
    corners = np.array([a[0, 0, :3], a[0, w - 1, :3], a[h - 1, 0, :3], a[h - 1, w - 1, :3]], dtype=np.int16)
    if (corners.max(axis=0) - corners.min(axis=0)).max() > 10:
        return rgba  # the border is not one flat colour: nothing safe to key
    key = corners.mean(axis=0)
    distance = np.abs(a[:, :, :3].astype(np.int16) - key.astype(np.int16)).max(axis=2)
    # Loose enough to take the anti-aliased fringe the encoder left, tight enough to
    # leave a dark line that is part of the drawing.
    near = distance <= 14
    labels, _ = ndimage.label(near)
    edge = np.concatenate([labels[0, :], labels[-1, :], labels[:, 0], labels[:, -1]])
    outside = [int(v) for v in np.unique(edge) if v]
    if not outside:
        return rgba
    keep = np.isin(labels, outside)
    mask = Image.fromarray(np.where(keep, 0, 255).astype(np.uint8), "L").filter(ImageFilter.GaussianBlur(0.7))
    out = rgba.copy()
    out.putalpha(mask)
    return out


def main(argv):
    if len(argv) < 3:
        fail("usage: frames.py <gif> <cache dir> [--fps N] [--width N]")
    gif, cache = argv[1], argv[2]
    fps, width = 12, 240
    args = argv[3:]
    for i, arg in enumerate(args):
        if arg == "--fps" and i + 1 < len(args):
            fps = int(args[i + 1])
        elif arg == "--width" and i + 1 < len(args):
            width = int(args[i + 1])
    if not os.path.isfile(gif):
        fail(f"no such file: {gif}")

    stat = os.stat(gif)
    os.makedirs(cache, exist_ok=True)
    index_path = os.path.join(cache, "index.json")
    stamp = {"file": os.path.basename(gif), "size": stat.st_size, "mtime": int(stat.st_mtime)}

    if os.path.isfile(index_path):
        try:
            with open(index_path, "r", encoding="utf-8") as fh:
                cached = json.load(fh)
            fresh = all(os.path.isfile(os.path.join(cache, f)) for f in cached.get("frames", []))
            if cached.get("source") == stamp and cached.get("width") == width and fresh:
                print(json.dumps(cached))
                return
        except (OSError, ValueError):
            pass  # a half-written or hand-edited index is rebuilt, not trusted

    image = Image.open(gif)
    keep, intervals = sampled_frames(image, fps)
    keyed = not has_alpha(image, keep)

    frames = []
    for index in keep:
        image.seek(index)
        rgba = image.convert("RGBA")
        frames.append(key_flat_background(rgba) if keyed else rgba)

    # One tight box for every frame, so the drawing does not drift as it moves.
    boxes = [f.getchannel("A").getbbox() for f in frames]
    boxes = [b for b in boxes if b]
    if boxes:
        box = (min(b[0] for b in boxes), min(b[1] for b in boxes),
               max(b[2] for b in boxes), max(b[3] for b in boxes))
        padded = (max(0, box[0] - 2), max(0, box[1] - 2),
                  min(frames[0].width, box[2] + 2), min(frames[0].height, box[3] + 2))
    else:
        padded = (0, 0, frames[0].width, frames[0].height)

    cropped = [f.crop(padded) for f in frames]
    cell_w = min(width, cropped[0].width)
    cell_h = max(1, round(cell_w * cropped[0].height / cropped[0].width))

    # Clear the previous build's files: a shorter GIF would otherwise leave a tail of
    # orphaned PNGs that the index no longer lists.
    for name in os.listdir(cache):
        if name.endswith(".png"):
            os.remove(os.path.join(cache, name))

    names = []
    for i, cell in enumerate(cropped):
        name = f"f{i:03d}.png"
        cell.resize((cell_w, cell_h), Image.LANCZOS).save(os.path.join(cache, name), "PNG", optimize=True)
        names.append(name)

    count = len(names)
    # One frame per 1/fps of the GIF's own timeline: the kept frames are a sample of it,
    # so each stands for the time the frames it replaced took — not for its own delay,
    # which would run the animation as fast as the dropped frames were (what gifler
    # calls compensating for render delays).
    delay = max(SLOWEST, int(round(sum(intervals) / max(1, count))))
    result = {
        "source": stamp,
        "keyed": keyed,
        "width": width,
        "count": count,
        "cellW": cell_w,
        "cellH": cell_h,
        "delayMs": delay,
        "frames": names,
        "bytes": sum(os.path.getsize(os.path.join(cache, n)) for n in names),
    }
    with open(index_path, "w", encoding="utf-8") as fh:
        json.dump(result, fh)
    print(json.dumps(result))


if __name__ == "__main__":
    main(sys.argv)
