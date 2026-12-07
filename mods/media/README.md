# Now playing

The bottom row of the sidebar: cover art, title and artist of whatever plays on
this machine, over a small live spectrum. The elapsed time sits at the right end
of the sidebar footer, and turns into previous / play-pause / next while the
pointer is on it. It reads the Windows media session,
so it works with any player that reports to it — Spotify, browsers, the packaged
music apps — and shows `Nothing playing` when none does.

## Setup

The dependencies are installed into one shared `vendor/` at the home root
(`~/.config/herdr-app/vendor`), not into this folder: every Python entry point (`helper.py`, the
pywal mod's script) puts it on `sys.path` first. `requirements.txt` beside this file says which, and
`tools/sync-from-live.ps1` in the layout's repo unions every `mods/*/requirements.txt` it finds and
installs the result whenever that union changes:

```powershell
pwsh -File tools/sync-from-live.ps1
```

By hand, without the repo:

```powershell
python -m pip install --target "$env:USERPROFILE\.config\herdr-app\vendor" -r "$env:USERPROFILE\.config\herdr-app\mods\media\requirements.txt"
```

`vendor/` is deliberately not committed: it is ~55 MB, of which ~52 MB is numpy and its
OpenBLAS DLL. Before the shared `vendor/`, each mod installed into its own; `helper.py` still
reads `mods/media/vendor` when it exists, so an older install keeps working.

Pillow re-encodes the artwork at the size the row draws it: the mod publishes
`data/media/art.json` (`{"px": 272, "cut": 0.056, "span": 0.888}` for this 268 px row at zoom 1 — the
square side rounded to 8 px, how much of its top the poster's edge hides, and the visible span) and the
helper keeps the bytes the player handed over, re-encoding only when that changes.
Without Pillow the art is still served, just at its full size.

- `winrt-*` (1.6 MB) reads the media session and the cover art.
- `soundcard` + `numpy` (53 MB) capture the default output device's loopback for
  the spectrum.

Either group alone is fine. Without `winrt-*` the panel has nothing to show;
without `soundcard`/`numpy` the cover, title and artist still work and the
spectrum stays a flat line. Missing dependencies make the panel say
`Media helper offline`, with the cause on the second line: `python is not
installed`, `module deps missing` (hover the row for the pip line above), or
`helper could not start` for anything else.

Then the panel recovers by itself: it retries, backing off to once every five
minutes, so it picks the dependencies up within a minute or two. Saving any file
in this folder or reopening the window makes it immediate.

## Turning it off

The audio-lines button in the sidebar footer toggles the row — the left of the two,
beside the settings gear. Off hides the block and gives its
268 px back to the lists; the setting is part of the layout, so it survives a
restart.

Hiding a block does not stop its mod: Herdr keeps the copy, and its timers, alive.
So the mod parks the helper itself — it looks up its own block (the layout passes
its id in `props.block`) and, once that block is hidden, kills the process and
stops reading. Showing the row again starts a fresh helper within a second or two.

Stopping does not depend on remembering the pid: a reload forgets it, so a helper
the mod does not know is found by what it runs. And a helper stuck inside a media
call stops itself once the beat is stale, because the heartbeat is checked by its
own thread — a call that never returns cannot keep it alive.

## How it runs

`main.js` is the view: it never does the work itself. It starts `helper.py` once
as a hidden background process, then reads the files that process publishes in
`<appHome>/data/media/` — `state.json`, `levels.json`, `tick` and the covers.
`state.js` is that file protocol, `helper.js` is the process (start, reuse, stop),
and `ui.js` draws the row from the values it is handed.

On the Python side `helper.py` holds the media session, the audio loop and the
lifecycle; `levels.py` is the spectrum maths (stdlib only, so it can be tested on
a machine without the vendored packages); `store.py` is the file protocol — the
writer, and the constants `PROTOCOL_V`, `LEVELS_EVERY_S` and `BEAT_STALE_S`.

```
helper -> state.json ("v": 1), levels.json, tick, cover-*.png
mod    -> beat, cmd, art.json
```

`state.json` carries its protocol version as `"v"`, stamped after the record's
own fields so a record cannot override it. A payload without this mod's version
means the helper on disk is older than the running one: the row says
`helper outdated — restart it` rather than drawing a shape it does not know.
Renaming or removing a field means bumping `PROTOCOL_V` in both places —
`store.py`, which stamps it, and `main.js`, which reads it. Adding an optional
field does not.

`"audio"` is such an addition: the last failure of the audio thread, as text, or
`null` while it is healthy. The thread that reads WASAPI cannot write `state.json`
itself — a second writer would blank `title`, `artist` and `playing` every time it
fired — so it records its verdict on the `Writer` and `publish()` carries it in the
body it already writes. A start-up failure (the vendored modules, the FFT window) is
published too, because `pythonw` has no console for a traceback: without it a dead
audio thread leaves a row that is flat for no stated reason, which looks exactly
like a paused track. A successful block clears the note, so it cannot outlive the
condition that set it.

The audio loop drains the loopback recorder only while a track plays *and* somebody is drawing the
bars. Holding an open recorder costs nothing; calling `record()` on it costs ~6 % of a core, so a
paused helper sleeps in 50 ms slices and publishes silence — which the file protocol dedupes to no
writes — instead of draining audio nobody hears. The first block after a resume is dropped: a
paused loopback buffer still holds pre-pause audio.

"Somebody is drawing" is the beat's second field: the mod writes `<epoch> 0` once its row is too
narrow for the bars (below 160 px) or parked, and `<epoch> 1` when they are back, and the helper
answers `Writer.wanted()`. A folded sidebar used to cost the same ~11 % of a core as a visible one
for a spectrum nothing could show; with the flag it costs ~1.3 % (measured: 11.5 % expanded, 1.3 %
folded, 12.7 % after restoring). A beat with no second field, from an older mod, means yes.

The levels move in real time, not per block: `envelope()` in `levels.py` turns a monotonic clock's
delta into both the rise and the fall (45 ms attack, 0.15 s release). A rise is smoothed rather than
instant, so a transient is drawn as an attack instead of snapped to full height; the fall is the
slower half, so the bars still drop away rather than hanging. Both are clocked for the same reason: a
per-block decay tied the fall to the device's block rate, so a track fell faster on a 48 kHz device
than on a 44.1 kHz one, and a dropped block doubled the step.

**What a band is.** Each band is the summed energy of its FFT bins, not its loudest bin. A maximum
over a band is one bin's noise and depends on how many bins the band has, so the top of the spectrum
read taller than its content and a bar could flicker on a single bin; a sum is what the band holds
and does not flicker. The transform is zero-padded from the 2048-sample block to 4096, which halves
the bin to 10.8 Hz, so the low bands land on the frequencies they claim instead of wherever rounding
put them. One `numpy.add.reduceat` reduces all 28 bands at once.

**No band may be narrower than the transform can resolve** (`MIN_BAND_BINS = 4`, ~43 Hz here). A Hann
window's main lobe is four bins wide, so a 1/3-octave band at 60 Hz is not a measurement: a 60 Hz
tone spanned six bands and the scaling below drew every one of them at full height. The bottom bands
are now wider than pure log spacing would make them — coarser sub-bass bars, but honest ones.

**One gain for the whole spectrum, at `gain()`.** Per-band scaling was built, measured and thrown out:
by giving each band a scale of its own it made the mix into a wall of equal bars — spectral contrast
0.41 -> 0.11, and each band's movement over time 0.10 -> 0.06 — because a band normalised to its own
peak can no longer be louder than itself. What per-band scaling was meant to fix, the energy sum and
the width floor already fix. Flatness here is a *calibration* property, measured on pink noise; music
is supposed to be shaped. The single gain keeps a quiet master filling the row and leaves the bands'
ratios untouched (a test holds that), and it normalises with `HEADROOM` so the loudest band sits just
under the top instead of clipping flat every time a kick lands.

**Ten rows, and motion between the readings.** How alive a spectrum looks is set by two things that
have nothing to do with the transform. A bar could only take eight heights in this row (`PITCH_Y = 6`),
which reads as a staircase at any frame rate, so the pitch is 5 and there are ten. And the caps, the
sparks and the beat swell advanced on an 80 ms clock — 12.5 Hz — while the notes landed at 21 Hz, which
is exactly what "not synced with the song" looks like: the bars moved, and everything that moved
between them stepped. The clock is 40 ms (25 Hz) and those decays are now scaled by the time that
actually passed (`k = elapsed / 80`), so the faster clock makes them smoother instead of twice as
faster. 40 ms and not 25 ms because every frame repaints the window: measured, the app costs 38 % of a
core at 80 ms, 47 % at 60, 53 % at 40 and 80 % at 25.

**The fall is 150 ms, not 250.** Clocked, like the rise, and measured on a capture: shortening it from
250 to 150 ms raises the number of dot changes per second by about a fifth, with the mix's shape
untouched — the bars let go of a beat before the next one arrives.
**The resolution is the row's, not the maths.** `sky.js` used to raise every column with `level ** 0.7`
and give each column a floor of one dot, which is what made a correct spectrum still read as a row of
equal bars: the gamma pulled quiet columns up toward the middle, and the floor made sure nothing was
ever empty. The mapping is linear now, and a column with nothing in it is a gap. The row's height also
fixes how finely that shows — 268 px fits ten rows of dots, so the picture is quantised to ten steps,
which is a property of the row rather than of the maths.

**The bars stand on a log axis across the measured span.** A bar used to be drawn at `c / (cols - 1)`
of the row's width, i.e. uniformly in *band index* — but the bands are only log-spaced above the
four-bin floor, so bands 0-11 are equal-width (~43 Hz) and a bar's drawn place was up to 14.2
percentage points from where its own frequency belongs on this axis (mean 4.8, worst at 193 Hz:
drawn at 11.1 % of the width where its frequency wants 25.3 %). Now the row's width is a log axis
(equal pixels, equal frequency ratios, like a measurement graph's ticks) running from the helper's
first band edge at the left pixel to its last at the right: 43.1 Hz to 15999.2 Hz, the range its
bands cover, read from the `band_hz` the state body carries (the top band's energy runs on to
Nyquist, so its 16 kHz edge is nominal). So the spectrum still fills the row (only the few px of the
grid's centring are empty, not the 14 % a 20 Hz-20 kHz axis cost when it was tried) and every column
stands for a frequency one of its bands covers.
A band narrower than the 6 px column pitch — several of the low-mid ones are, around 300-650 Hz, while
the lowest band spans several pitches — can end up with no column of its own, so a column takes the
level of the band its own frequency falls in, raised by any louder band that belongs to it (each band
belongs to the column nearest its centre, so none can fall between columns). That keeps a bar's
height its own band's level: a full-scale tone in any single band draws a full-height bar at every
width the row draws bars.
Colour follows the same position, the palette mixed between neighbouring bands. Before the first
geometry (an older helper) the bands span the row by index, as they always did; once one has been read
it is kept, so a helper that stops publishing the field keeps drawing the geometry it published
instead of blanking. `band_hz` is constant, so the
whole-body dedupe holds, and a geometry that disagrees with the levels — wrong count, not finite, not
ascending, or a first edge at or below zero — is refused rather than drawn at the wrong places.

**Latency: what a bar's height is actually made of.** Four stages, each one measured on this machine
rather than assumed, and each one able to hide the others' cost:

| stage | before | now |
|---|---|---|
| capture: how long a read blocks | 48.8 ms (`blocksize=2048`) | **23.2 ms** (`1024`, into a rolling 2048 window) |
| analysis: how old a reading is | 46.4 ms | **23.2 ms** (`HOP = 1024`, 43 Hz) |
| publish: how long a reading waits for a write | 94 ms median | **46 ms median** (21.5 Hz) |
| write to the mod noticing it | 1.2 ms median, 5 ms max | unchanged |
| paint | ≤ 16.7 ms | unchanged |

End to end that is **~50 ms typical and ~95 ms worst**, from ~80 ms and ~165 ms. The window is still
2048 samples and the bands are still the same bands: what changed is that the wait for audio, the age
of a reading and the resolution of a reading stopped being the same number.

Three things this cost, all measured. A publish floor **above** the hop halves the cadence: at 25 ms
against a 23.2 ms hop the stream ran at 27 Hz, not 43, so the floor is 30 ms and the stream is
21.5 Hz on purpose. Reading 512-sample chunks was tried and reverted to 1024: it halved the age of a
reading but cost 1.2 points of a core for 43 extra device calls a second, which is what kept the
helper at 20-22 %. And a 21 Hz stream is expensive to *write*: `_stream()` writes `levels.json` in
place rather than through a temp file and a rename, because the atomic path measured 9.0 % of a core
at 40 Hz against 4.3 % in place. The helper now runs at **14-17 %** of a core while a track plays and
the sidebar is expanded; the 11.5 % in Setup is the same helper with the bars off (folded), and the
20.1 % / 22.5 % pair quoted in `store.py` is that file's own publish-interval comparison, not this
figure.

The floor of this design is not code: the shared-mode WASAPI engine period (~10 ms, which a read
mostly waits for) and one paint frame (~16.7 ms).

Each file has one writer, because Herdr's `writeTextFile` is a read-modify-write
that needs the content it expects to find. The mod's `beat` is a heartbeat: when
it goes 90 s stale the helper exits, which cleans up after a window that closed
without running `close()`. In the other direction the helper's `tick` going stale
is what makes the panel restart it; that check runs on a 5 s timer of its own, so
the state read does not carry it. `tick` is written by the helper's beat-watching
thread, not beside the media sample: a player call that never returns used to stop
the tick while the process stayed up, so the panel relaunched a helper that was
still running, forever, over a frozen track. `STALE_RETRIES` launches without the
tick coming back mean the process is up but wedged on a player call, which the
row says once as `helper not responding`; the panel then kills it, because a
wedged helper still holds the home's lock and a replacement cannot start until it
is gone. Launches keep going at the backoff's pace after that, because missing
dependencies can arrive after the panel did. A rename that loses a race with the
mod reading the same file is retried rather than raised: an exception there would
kill the thread that keeps the file fresh, and nothing would rewrite it. `state.json` and
new cover art wake the mod
through a folder watch (~150 ms), so a pause or a track change shows promptly.
`levels.json` is read on the row's own 40 ms clock (`LEVELS_MS`), deduped by body: the watch only
makes a write land a tick sooner, because it coalesces at ~155 ms — reading the bars on the watch alone
drew them at 6.4 Hz while the helper published at 21.5, and every frame the sparks asked for was spent
over bars that had not changed. The watch compares basenames only, so `tick`, `beat`, `cmd`
and `helper.lock` arriving in the same batch never trigger a re-read.

### The clock and the transport

The row draws neither: both live in the sidebar footer (`herdr-van/chrome.js`), which is a bar
shared with the prefix badge and the settings gear, and which cannot read this mod's payload. The mod
publishes what that bar draws — `pos`, `dur`, `playing`, `session`, `stale` — as `shared("media.now")`,
and the footer takes it from there.

One slot at the right end, 78 px wide, holding two faces that never coexist: the
elapsed time while the pointer is away, and previous / play-pause / next while it is on the slot. The
slot is `justify_end()`, so the time's right edge and the last button's right edge are the same pixel
— the time does not float in the middle of the space the buttons need — and its width is exactly
three 26 px buttons, so swapping faces moves nothing else in the bar. The hover is the slot's own
`on_hover`, which re-renders this part; no animation, nothing to keep in sync.

Both come from data the helper already publishes:
`pos` and `dur` (seconds) are read from the session's timeline on every poll. No
duration means the player has no timeline, so the clock is left out rather than
shown frozen; a duration with no position shows the length alone. A position that
lags is counted from the moment its sample was read, and re-anchors on every new
body.

A click is written to `cmd` as `{"n": <epoch ms>, "do": "prev"|"toggle"|"next"}`
and the helper polls that file every 150 ms, applies the click to the current
session and republishes `state.json`. The timestamp is the click's identity: the
helper applies only a number above the one it last saw, and adopts whatever is in
the file when it starts, so a restart cannot replay the last click. Buttons are
drawn only for a live session on a current payload — an outdated helper would
ignore them.

`launch.ps1` starts the helper hidden, reuses one that is already running (a
window may have closed without stopping it), and answers `no-python` or
`no-deps`; anything else comes back as an error to quote. Those answers are what
the row turns into `python is not installed`, `module deps missing` (hover it for
the pip line) or `helper could not start`.

The reuse scan is scoped to the app home that is launching. One helper per app
home is enforced by `data/media/helper.lock`, opened with `O_TEMPORARY` and held
for the helper's whole life: a second helper for the same home prints
`already running` and exits, and the supervisor reports the pid the lock names.
The OS deletes the file when the handle closes — a crash included — so a lock
cannot be left behind and a competitor cannot take it in the gap between closing
and unlinking. A lock older than 15 s with no living owner is still taken over.

## What the drawing API allows

The row is drawn with Herdr's gpui-kit, and `gpui-kit.d.ts` in the app home is the
authority on what that surface offers: the app rewrites it on every start from the
bindings it carries. These are the places where the drawing runs into it.

- `bg()` takes a colour and nothing else (`gpui-kit.d.ts:1368`), so an element has
  no gradient background; every gradient in the row is a `window.paint_path(...)`
  element instead — the scrims over the cover, the skyline's columns.
- `paint_path` is the only native painting primitive (`gpui-kit.d.ts:20530`), so
  everything shaped or shaded is a path: the fades, the dot matrix, the
  skyline.
- `.opacity()` on a `paint_path` element does not change the rendered pixels
  (measured, not declared; measured earlier and not re-verified since), so the
  alpha lives in the gradient's colours. Several `paint_path` chains in `sky.js`
  still call `.opacity()`, and whether those calls are dead is unproven.
- `Background.opacity(factor)` does render and multiplies both gradient stops
  (`gpui-kit.d.ts:20442`): measured, solid white reads 255.00 and white at
  `opacity(0.5)` reads 136.09 against a 16.95 backdrop, where the prediction is
  135.98. The scrims and the skyline's columns rely on it.
- `BackgroundStop` is an empty interface (`gpui-kit.d.ts:20440`) and stop
  percentages do not render: `linear_gradient` (`gpui-kit.d.ts:20448`) takes two
  colours and nothing between them, so a fade that wants a mid-stop is stacked
  gradients with the alpha in their colours.
- The background surface is `solid`, `linear_gradient`, `pattern_slash` and
  `checkerboard` (`gpui-kit.d.ts:20445-20451`) — no radial gradient, no mask, no
  object-fit, no `bg_image`. The corner scrims are stacked linear fades, and the
  cover's fit is arithmetic in `ui.js`.
- `line_height` takes a bare number as a multiplier and a string as a length
  (`gpui-kit.d.ts:1409-1410`); nothing in the row sets it.
- `PathBuilder` builds geometry with `move_to`, `add_polygon`, `curve_to` and
  `dash_array`, and closes with `fill()` or `stroke(w)` (`gpui-kit.d.ts:20425-20438`);
  a coordinate is a number of pixels or a percentage string
  (`gpui-kit.d.ts:22135`). `fullRect` and the skyline are built from these.
- `linear_gradient`'s angle runs `0` left→right and `180` top→bottom (measured,
  not declared); `90` and `270` are vertical too and paint nothing useful across a
  wide box. Every scrim uses `180`.
- Motion runs natively — `transition`, `spring`, `loop`, `frames`, `spin`
  (`gpui-kit.d.ts:1247-1266`) — never a timer per frame; the transport's fade is a
  native `transition`.

A feature found in upstream GPUI may not be reachable here: a mod sees a JavaScript
bridge over a pinned snapshot of it, and the declarations in `gpui-kit.d.ts` are
what that bridge exposes.

## Tests

The spectrum maths and the file protocol are plain Python, so they are tested
with the standard library — no dependencies, no Windows APIs:

```powershell
cd "$env:USERPROFILE\.config\herdr-app\mods\media"
python -m unittest discover -s tests -t .
```

`tests/` needs its `__init__.py`; without it `discover` fails with "Start
directory is not importable". These tests cover `levels.py` and `store.py` only:
the media session and the audio capture need Windows and are checked by running
the panel.

## Notes

- The spectrum shows what the machine actually plays, via WASAPI loopback on the
  default output device. It is not a per-player signal, so muted system audio
  reads as silence.
- The spectrum is a dot matrix, not a curve: 28 log-spaced bands interpolated across the columns the
  row is wide enough for, each column a stack of 4 px dots. A column's dots are drawn as one stroked
  subpath with `dash_array([DOT, PITCH_Y - DOT])` — the dashes are the dots — and every subpath's
  length is a whole number of dash periods, because the dasher carries its phase from one subpath to
  the next and unequal lengths would walk the dot rows out of line column by column. Columns are
  batched into `BODY_ZONES` (24) shared paths by colour, the lit tips into `ZONES` (8), and the caps
  and landing flashes into one path each, so a frame is about 34 painted pieces rather than the ~900
  it would be at one element per dot — plus up to 14 sparks and their trails. What moves over the
  matrix — a cap per column that sinks, sparks thrown off the tips on a hit, a flash where one lands —
  is described in `sky.js`.
- Each column is coloured by the frequency it stands for, from one ramp: the theme's accent taken down
  toward the background at the bass end and up toward white at the air end (`bandColor()` in `ui.js`),
  sampled at the 24 body zones (8 for the tips), so the ramp moves a step every two columns instead of
  jumping between four flat zones. A column's dots fade toward the baseline by absolute height, and the
  lit tip drawn over each column is what keeps a short column readable at its top.
- Covers are stored under a content-addressed name so a new track never shows a
  stale decoded image, and the previous cover is pruned.
- The matrix is redrawn while a track plays, and not at all while it is paused or the sidebar is
  folded below 160 px (there the row draws no bars; the header and art still do). Motion is data-driven: a painted path cannot be
  eased between values, so the update rate is the frame rate. `LEVELS_MS` in `main.js` is the row's
  clock (40 ms, 25 Hz): it re-reads the level stream, ages the motion, and asks for a frame only when
  something visible would change. `LEVELS_EVERY_S` in `store.py` is the helper's publish floor
  (0.030: the 30 ms floor against a 23.2 ms hop, so one write per two analyses and a 21.5 Hz stream).
  Reading the levels only on the folder watch — which coalesces at ~155 ms — drew the bars at 6.4 Hz
  against that 21.5 Hz stream, which is what looked like a low frame rate; the row's clock reads them
  now, deduped by body. Identical bodies are not rewritten. The level curve is linear (`LIFT` in
  `sky.js`), so a column's height is its level.
- The seam blend is in polar OKLCH (`blend()` in `ui.js`), not in channels. Blending channels
  passes through grey: red→green lands on tan (chroma 0.070) where interpolating the hue as an
  angle lands on amber (0.149). Measured both ways; the polar blend costs ~31 µs per render, i.e.
  nothing. The palette is one accent ramped to the background and to white, so the seams it smooths
  are between neighbouring columns rather than between four saturated hues.
- Painting one element per colour region instead was tried and rejected: 16 zone paths with
  horizontal gradients (plus 27 per-band washes) looked the same or worse — one tint per piece puts
  a colour edge at every piece boundary, and a single neutral overlay for the fade reads as frosted
  glass because it cannot match the backdrop the layout paints — and it measured no cheaper. In this
  build the cost tracks gradient brushes and draw calls, not element count: fewer, larger
  gradient-filled paths lost to more, smaller solid-coloured ones.
- The fade over the matrix runs across the band rather than per column, from the colour at full
  strength down to its transparent version; `Background.stop` percentages are not honoured in this
  build — they render flat — which is why it is a plain from→to gradient.

## Built from Rust

The helper is a Rust binary; `launch.ps1` starts it instead of `pythonw`. `helper.py`, `store.py`
and `levels.py` are kept as the **reference implementation** — the file contract, the band geometry
and the level curves live there in prose-and-code form, and a change can always be diffed against
them. They are no longer run.

The crate lives in `.rust/` (a dot-folder, so saving a file in it does not reload the mod while you
build): `src/lib.rs` holds the DSP (`dsp.rs`), the file contract (`contract.rs`), loopback capture
(`capture.rs`), the media session (`session.rs`) and the cover re-encode (`cover.rs`); `src/main.rs`
is argument parsing, the lock and thread startup; `tests/` compares against the reference and
`tools/gen_levels_vectors.py` regenerates the golden vectors from it.

Build and deploy (from `mods/media/.rust/`), on `cargo 1.100.1` / `rustc 1.100.1`, the
**`x86_64-pc-windows-gnu`** host — there is no MSVC toolchain here; scoop's `gcc` links it. rustup
owns the toolchain (`scoop install rustup-gnu`, then `rustup default stable-x86_64-pc-windows-gnu`),
edition 2021:

```powershell
$env:CARGO_TARGET_DIR = "$PWD\..\..\..\data\media\build"
cargo build --release --locked
Copy-Item "$env:CARGO_TARGET_DIR\release\media-helper.exe" ..\..\..\data\media\bin\media-helper.exe -Force
```

The exe ships to `data/media/bin/media-helper.exe`, beside `state.json` and the covers, so the mod
folder stays text-only and the hot-reload watcher never sees a multi-megabyte binary. `cargo test
--release` and `cargo clippy --release --all-targets -- -D warnings` are the gates (clippy is a
rustup component, not part of the compiler's own install); `herdr-app check
mods/media` must pass after any change to `helper.js` or `launch.ps1`.

One field deliberately differs from the reference: `posAt` is true UTC epoch milliseconds, from the
timeline's tick count. `helper.py` converts `last_updated_time` with `.timestamp()`, and the
projection hands back a naive datetime, so the reference reads UTC as local time. The reader treats
it as UTC.

The binary keeps the **console subsystem** on purpose: `launch.ps1` prints the pid on stdout, and a
`windows`-subsystem build would make stdout null and silently empty. `Start-Process -WindowStyle
Hidden` is what keeps it invisible.
