# Floating GIF

Clips from `custom-gif/` that hang on the window with no card, border or background around
them. Pick one, or ten: each plays at its own frame delays, is draggable and resizable, and
remembers where you left it.

Herdr's image loader draws one file per frame, so a clip becomes PNG frames once and those are
played. Frames live in `custom-gif/play-cache/<clip>/` (git ignored) and are produced by
`data/floating-gif/bin/gif-frames.exe` the first time a clip is shown. A folder that already has
`frames.json` is used as it is; delete a clip's folder to regenerate it.

![clips floating over a terminal](preview.png)

## What you see

- The button beside the now-playing toggle opens **the chooser**: every `.gif` in `custom-gif/`
  with a thumbnail, a tick for each one already floating, and a footer saying `pick at least one`
  until you do.
- **Show N** opens a window per ticked clip; **Hide all** closes them; Escape closes the chooser
  and changes nothing.
- A floating clip is the drawing alone. A hairline and a × appear only while the pointer is on it.

## How it behaves

- **Play**: frames advance on the clip's own delays from `frames.json`; a paused or hidden window
  keeps its timer and resumes where it was.
- **Drag**: press a clip and drag; its window moves and stays where it is dropped, per clip.
- **Resize**: the right edge, the bottom edge, or the bottom-right corner. 96 to 900 px per
  clip, kept per clip. Both axes follow the clip's ratio, so the art keeps its shape inside that
  range; a ratio too extreme to fit is pinned to the nearest size.
- **Right-click a clip** returns it to its source width (capped at 240 px, floored at 96 px, ratio
  kept) and saves it.
- **×** takes that one clip off the desktop; **Hide all** or *Floating GIF: hide them all* in the
  palette clears them.
- **New clips**: drop a `.gif` into `custom-gif/` and it appears in the chooser. A chosen clip
  whose file is deleted is dropped from the choice by the launcher, which lists the folder.
- A new clip is placed in a 4-per-row grid rather than the exact center, so ten of them do not
  pile up. Once placed, it stays where it was dropped.

## Built from

Three roles in one `View`, because Herdr instantiates a mod's default export only:

- **The launcher** — no `props().file`, no overlay — is the invisible `gif` block in the layout's
  root `floating` array. Its render compares the pick with what it last opened; when that changes
  it closes dropped windows and opens one per chosen clip. Windows cannot be created during a
  render, so the work runs in a spawned task.
- **The chooser** — any copy with an overlay — is the dialog. `mod.open`, the palette and the
  footer button all land there.
- **A window** — `props().file` — is one clip: `ensurePlayback` gives it the clip's width, height,
  frame paths and delays, then `cx.timer.after(delay)` advances the frame. The next and previous
  frames are drawn at zero opacity underneath so the host already holds their textures. Its own
  size lives in `floating-gif.size.<file name>`.
- `cache.js` reads `play-cache/<clip>/frames.json` and, only when that is missing, runs
  `gif-frames <clip.gif> <out-dir>` before reading it. The manifest carries `width`, `height` and
  `{name, delay}` per frame, so the mod parses no GIF bytes itself.
- `store.js` holds the shared keys (`on`, `picked`, `size.<file name>`) and the folder listing.
- `tools/gif-frames` is the generator, built with `cargo build --release` and copied to
  `data/floating-gif/bin/gif-frames.exe`: `image`'s `GifDecoder` composited frames written as PNG
  through `PngEncoder`, plus the manifest. 40 frames at 484×484 take about 0.6 s and 3.7 MB.

## Watch out

- A window closes on a layout switch; the launcher reopens the chosen clips when the layout comes
  back. A clip window closed by something other than this mod returns on the next pick change.
- Regenerating a clip means deleting its folder under `custom-gif/play-cache/`; a changed `.gif`
  with an existing folder is not detected.
- `custom-gif/` is yours: it is not part of the repo, so your clips stay out of git.

## Done when

- The footer button opens the chooser listing what is in `custom-gif/`, with thumbnails.
- Ticking two and pressing **Show 2** puts two animated clips on screen, each draggable and
  resizable on its own; **Hide all** removes them.
- Each clip keeps its ratio and its own size across restarts.
- `herdr-app check mods/floating-gif` passes and `herdr-app status` has no errors.
