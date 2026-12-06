# Floating GIF

A GIF that hangs on the window with no card, border or background around it, so the
character looks like it is standing on your terminal. Drag it anywhere, resize it from its
right edge, bottom edge or bottom-right corner, right-click for the previous GIF in the folder,
and put it away from the button at the left of the sidebar's footer.

![the GIF floating over a terminal](preview.png)

## What you see

- The GIF, and nothing else: no panel, no frame, no tint behind it. A hairline border
  appears only while the pointer is on it.
- The footer gains one button beside the now-playing toggle, using the image-play icon. It
  is drawn in the accent colour while the GIF is up and in the muted colour while it is
  away, so it answers "is it up" rather than "what did I click last".
- The box is transparent, so whatever is behind the GIF shows between its pixels. That is
  the point of `frame: "none"` — the only overlay in this build that draws no card.

## How it behaves

- **Drag**: press anywhere on the GIF and drag. The press goes to the window, which moves
  and stays where you drop it (the app remembers the spot by the window's key).
- **Resize**: hover the right edge, the bottom edge, or the bottom-right corner — the
  pointer becomes a resize arrow and dragging follows across the whole window; any release
  ends it. The three handles are always mounted (6 px edges, 12 px corner), so the edge is
  grabbable on the first approach; only their cursor shows. The box grows from its
  top-left, which is where the window is anchored, so the right and bottom sides are the
  ones that move. Free on both axes, between 56 and 900 px, kept per machine. The aspect
  follows the GIF's own until you first drag.
- **Right-click**: the previous GIF in `custom-dir/`, alphabetically, wrapping. This is the
  chooser; there is no dialog because the folder already is one.
- **The ×** (top-right, on hover) closes it and puts the footer button back to off.
- **The footer button** opens and closes it.
- Dropping a GIF into the folder while it is open makes it appear: the folder is watched.
- No GIFs yet: a small placeholder says which folder to drop one into.

## Built from

Two roles in one `View`, the way a launcher/window pair works here:

- **The launcher** is the invisible `gif` block this layout has in its root `floating`
  array (`{"id":"gif","content":{"mod":"floating-gif"},"edge":"bottom","align":"start"}`).
  It renders an empty `div` — so the floating block itself draws no frame — and it owns the
  window: a 300 ms timer opens `openOverlay({ mod: "floating-gif", kind: "window",
  frame: "none", key: "floating-gif", keep: true })` while `shared("floating-gif.on")` says
  show, and closes it when that says hide. The window cannot be opened from `init`, because
  `init` runs inside a render and a window cannot be created then; the first tick is what
  opens it.
- **The window** (the copy with `props().overlay`) is the GIF itself. It only ever *reads*
  the flag, never writes it on mount or teardown: writing it from both copies made them
  argue — a window torn down on its way to being replaced set the flag off, the launcher
  closed it, and the pair flickered.
- `mods/herdr-van/chrome.js` holds the footer button, which only flips
  `shared("floating-gif.on")`. The window does not exist while it is closed, so the button
  cannot live there.
- `frames.py`, run once per GIF through `exec("python", …)`: `image()` draws a GIF's first
  frame and nothing else, so the frames are cut into one PNG each. Sampling keeps ~12 fps
  of the GIF's own timeline and the per-frame delay is the average, so the loop lasts as
  long as the GIF's does (13.94 s against 13.87 s for the smoke test — what gifler calls
  compensating for render delays).
- **Three images, not one.** A window that draws only the current frame blanks on every
  change: the host paints the box before the next PNG is ready — measured at 12 blanks in 24
  captures, and 0 in 20 once the frame before and after are painted alongside the visible
  one. They must stay at **zero opacity**: the background is keyed out, so neighbours painted
  at full opacity showed through it as a ghost of the next pose (up to 17 % of the box, two
  characters on screen in one capture).
- **Transparency**: most GIFs are a character on a flat colour with no alpha at all — the
  smoke-test GIF had 100 % opaque pixels. The extractor flood fills that colour from the
  border, keeping same-coloured pixels *inside* the drawing (an outline, a black sock), and
  feathers the edge. A GIF that already has alpha keeps it untouched. A frame that asks for
  0 or 10 ms is played for 100 ms, as browsers do.
- **Where the size lives**: `shared("floating-gif.size")`, not localStorage. localStorage is
  keyed by a copy's own props, and a window's props carry its unique overlay id — so every
  open read and wrote a different store, and the size never survived being put away.
- Cache: `data/floating-gif/<slug>/` — one PNG per frame plus `index.json`, keyed by the
  GIF's size, mtime and the width it was cut at. It is **not** under `custom-dir/`, because
  that folder is watched: writing 164 PNGs into it retriggers the watch and races the cut
  against itself. Reopening costs one python start, not another cut. Deleting the folder is
  safe.
- Four palette entries. Show/hide goes through the launcher, which is the copy that always
  exists. Next GIF, reset the size and re-cut the frames act on the *open window*, so the
  last three are titled "(while the GIF is shown)" — with the window hidden there is no
  frame to move to and nothing to resize, and they do nothing.

## Watch out

- **It costs real CPU while it plays.** Every frame is a repaint of the whole window:
  about +8 points of one core at 12 fps, measured interleaved against the same window with
  the GIF closed. A full-window repaint is ~7 ms, of which this mod's own render is a
  fraction. `FPS` is one constant in the extractor call — 25 fps would roughly double it.
- `python` with Pillow, and scipy for the flood fill, must be on PATH. If either is
  missing the window says so instead of drawing an empty box.
- The first cut of a long GIF takes ~20 s, once per file; the placeholder says "Cutting …".
- The window closes on a layout switch; `keep: true` brings it back with the layout.
- Frames are cut at 240 px wide, so enlarging past that is soft. Raise `CELL_W` in
  `main.js` for a sharper big one.
- The box is anchored at its top-left, so the left and top edges deliberately do not
  resize: dragging those would move the window's own edge, which the app owns.
- `custom-dir/` is yours: it is not part of the repo, so your GIFs stay out of git.

## Done when

- The footer button opens a GIF with no card behind it, and the terminal text shows
  between its pixels.
- Dragging moves it; the right edge, the bottom edge and the corner resize it; both survive
  a restart.
- Right-click moves to the previous GIF in `custom-dir/`.
- It does not flicker: capturing 24 frames in a row never shows the box empty.
- `herdr-app check mods/floating-gif` passes and `herdr-app status` has no errors.
