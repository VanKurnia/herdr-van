// floating-gif: a GIF from `custom-dir/`, drawn with no frame of its own so it looks
// like it is standing on the desktop.
//
// Two roles, the way a launcher/window pair works in this app:
//
//   - the launcher (no `props().overlay`) is an invisible block in the layout's
//     `floating` array. It renders an empty div and owns the window: it opens
//     `openOverlay({ kind: "window", frame: "none" })` while `shared("floating-gif.on")` says
//     show, and closes it when that says hide. Empty content means the floating block
//     draws no frame either, so the launcher is not visible at all.
//   - the window (the copy with `props().overlay`) is the GIF itself: a box with the
//     image, resize handles, and a close button. It never opens itself, because a mod
//     that is not open cannot run.
//
// A window and not a layout `floating` block: Herdr draws a border, background,
// corners and shadow around a floating block, and there is no way to ask it not to.
// `frame: "none"` is the only description in this build that draws nothing around a
// mod, and it is what lets the GIF float.
//
// Why frames.py: `image()` draws a GIF's first frame and nothing else, so the frames
// are cut into one PNG each, once, and this mod shows one at a time on a wall clock.

import { View, div, image, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import * as nfs from "fs/promises";
import {
  theme, shared, setShared, props, settings, window, appHome, exec, checking,
  openOverlay, closeOverlay, watchFolder, nextCommand,
} from "herdr";

const DIR = "custom-dir"; // where the person drops their own GIFs, beside custom-icons/
// The frames are cached under `data/`, not inside custom-dir: that folder is watched, so
// writing 164 PNGs into it would retrigger the watch and race itself.
const CACHE = "data/floating-gif"; // one folder per GIF; safe to delete
const MOD = "floating-gif"; // this folder, and the window's own key (it remembers where it was dropped)
const FILE = "floating-gif.file"; // shared: which GIF is showing
const SIZE = "floating-gif.size"; // shared: { w, h, sized }
const FLAG = "floating-gif.on"; // shared: show or hide, so the button and the launcher agree
const FPS = 12; // frames kept per second of the GIF; the rest are skipped, not slowed
const CELL_W = 240; // px the frames are cut at — the box's default width, so it starts sharp
const MIN_SIDE = 56;
const MAX_SIDE = 900;
const TICK_MS = 40; // how often the frame index is recomputed, never how often it changes
const GRIP = 6; // px of edge that resizes; the corners are GRIP * 2
const SHORT = 160; // the placeholder box is never taller than this

const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, n));
const slug = (name) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "gif";
const shown = () => shared(FLAG) !== false; // absent means show: a fresh install draws it

export default class FloatingGif extends View {
  init(_props, cx) {
    if (props()?.overlay) this.startWindow(cx);
    else this.startLauncher(cx);
  }

  // ── The launcher: an invisible block that owns the window ──────────────
  startLauncher(cx) {
    this.overlayId = null;
    const sync = (cx) => {
      const want = shown();
      if (want && !this.overlayId) {
        this.overlayId = openOverlay({ mod: MOD, kind: "window", frame: "none", key: MOD, keep: true });
      } else if (!want && this.overlayId) {
        closeOverlay(this.overlayId);
      }
      if (!want) this.overlayId = null;
      cx.notify();
    };
    // Opened from the timer, never from init: a window cannot be created while a render is
    // in progress, and init runs inside one. The first tick is 300 ms away, which is why the
    // launcher opens the window on that tick rather than here.
    cx.timer.every(300, (cx) => sync(cx));
    // The palette's toggle lands here: the launcher is the copy that always exists.
    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "toggle") { setShared(FLAG, !shown()); cx.notify(); }
      }
    });
  }

  // ── The window: the GIF, its handles, its close button ────────────────
  startWindow(cx) {
    const box = this.load();
    this.file = typeof box.file === "string" ? box.file : null;
    this.w = clamp(box.w ?? CELL_W, MIN_SIDE, MAX_SIDE);
    this.h = clamp(box.h ?? CELL_W, MIN_SIDE, MAX_SIDE);
    this.sized = Boolean(box.sized); // the person has dragged a handle: keep their shape
    this.gifs = [];
    this.meta = null; // frames.py's JSON: frames[], count, cellW, cellH, delayMs
    this.busy = "Reading custom-dir";
    this.error = null;
    this.frame = 0;
    this.epoch = Date.now();
    this.hover = false;
    this.grab = null; // { edges: {n,s,e,w}, x, y, w, h } while a handle is held
    // The window never writes the flag on mount or on teardown: publishing it from here made
    // the two copies argue — a window torn down on its way to being replaced set the flag off,
    // the launcher closed it, and the pair flickered. Only `shut()` (the × or the palette's
    // close) writes it false, which is one direction and cannot loop.

    cx.spawn(async (cx) => {
      await this.scan(cx);
      // A GIF added or replaced while the window is open appears by itself: the folder
      // is the interface, so dropping a file in it is the whole gesture.
      try {
        for (;;) {
          const changed = await watchFolder(`${appHome()}/${DIR}`);
          if (changed.some((p) => /\.gif$/i.test(p))) await this.scan(cx);
        }
      } catch { /* the watch ends with this window */ }
    });

    // The frame is a function of the clock, not a count of ticks: a late tick shows the
    // frame that should be up now instead of drifting behind (gifler's "compensate for
    // render delays"), and a frame that has not changed asks for no repaint at all.
    cx.timer.every(TICK_MS, (cx) => {
      if (window()?.visible === false) return;
      // Hide means hide, whichever side asked for it: the footer button flips the flag and
      // this copy takes itself down, which is the one direction that cannot loop.
      if (!shown()) {
        const id = props()?.overlay;
        if (id) closeOverlay(id);
        return;
      }
      if (!this.meta) return;
      const index = Math.floor((Date.now() - this.epoch) / this.meta.delayMs) % this.meta.count;
      if (index === this.frame) return;
      this.frame = index;
      cx.notify();
    });

    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "next") await this.step(1, cx);
        else if (command === "reset") { this.sized = false; this.fit(); this.save(); cx.notify(); }
        else if (command === "refresh") await this.prepare(cx, true);
        else if (command === "close") this.shut();
      }
    });
  }

  // Shared state, not localStorage: localStorage is keyed by the copy's own props, and a
  // window's props carry its unique overlay id, so every open read and wrote a different
  // store and the size never survived being put away.
  load() {
    const size = shared(SIZE);
    const file = shared(FILE);
    const box = size && typeof size === "object" ? size : {};
    return { file: typeof file === "string" ? file : null, w: box.w, h: box.h, sized: box.sized };
  }

  save() {
    setShared(SIZE, { w: this.w, h: this.h, sized: this.sized });
    if (shared(FILE) !== this.file) setShared(FILE, this.file);
  }

  // The GIF's own shape, until the person drags a handle.
  fit() {
    if (!this.meta) return;
    this.w = clamp(CELL_W, MIN_SIDE, MAX_SIDE);
    this.h = clamp(Math.round(this.w * this.meta.cellH / this.meta.cellW), MIN_SIDE, MAX_SIDE);
  }

  async scan(cx) {
    const home = appHome();
    this.busy = "Reading custom-dir";
    this.error = null;
    cx.notify();
    let names = [];
    try {
      // The folder is the interface, so it makes itself rather than failing on a fresh
      // install: there is nothing to read until the person drops something in it.
      await nfs.mkdir(`${home}/${DIR}`, { recursive: true });
      const entries = await nfs.readdir(`${home}/${DIR}`, { withFileTypes: true });
      names = entries.filter((e) => !e.isDirectory() && /\.gif$/i.test(e.name)).map((e) => e.name).sort();
    } catch (error) {
      this.error = `no ${DIR}/ — ${error?.message ?? error}`;
      this.busy = null;
      cx.notify();
      return;
    }
    this.gifs = names;
    if (!names.length) {
      this.meta = null;
      this.file = null;
      this.busy = null;
      cx.notify();
      return;
    }
    const keep = this.file && names.includes(this.file);
    if (!keep) this.file = names[0];
    if (keep && this.meta) { this.busy = null; cx.notify(); return; }
    await this.prepare(cx);
  }

  // Runs frames.py once per GIF. The script caches by size and mtime, so reopening the
  // window costs one python start, not another cut.
  async prepare(cx, force = false) {
    if (!this.file) return; // before the guard: a return past it would leave `preparing` set
    // One cut at a time: two would race over the same folder, and the second would finish
    // after the first and write the wrong frames. A request that arrives while a cut runs is
    // remembered and answered once, after it, for whatever file is current by then.
    if (this.preparing) { this.again = true; return; }
    const home = appHome();
    const wanted = this.file;
    this.preparing = true;
    const folder = `${CACHE}/${slug(wanted)}`;
    const cache = `${home}/${folder}`;
    this.busy = this.meta ? null : `Cutting ${wanted}`;
    this.error = null;
    cx.notify();
    if (checking()) { this.busy = null; this.preparing = false; cx.notify(); return; }
    try {
      if (force) {
        for (const name of ["index.json"]) {
          try { await nfs.unlink(`${cache}/${name}`); } catch { /* not there: fine */ }
        }
      }
      const script = `${home}/mods/floating-gif/frames.py`;
      const result = await exec("python", [script, `${home}/${DIR}/${wanted}`, cache, "--fps", String(FPS), "--width", String(CELL_W)], { timeout: 300000 });
      const raw = String(result.stdout || "").trim();
      const complaint = String(result.stderr || "").trim();
      if (!raw) {
        throw new Error(`frames.py said nothing${complaint ? `: ${complaint}` : " (is python with Pillow on PATH?)"}`);
      }
      const meta = JSON.parse(raw.split("\n").filter(Boolean).pop() || "{}");
      if (!meta.count || !Array.isArray(meta.frames) || !meta.frames.length) throw new Error("frames.py listed no frames");
      // The folder may have moved on while this ran: the result belongs to `wanted`, not to
      // whatever is current now, so it is dropped and the request re-run instead.
      if (this.file !== wanted) {
        this.again = true;
      } else {
        meta.dir = folder; // image() resolves against the Herdr home
        this.meta = meta;
        this.frame = 0;
        this.epoch = Date.now();
        if (!this.sized) this.fit();
        this.save();
      }
    } catch (error) {
      const detail = String(error?.stderr || error?.message || error).trim().split("\n").filter(Boolean).slice(-2).join(" ");
      this.error = detail || "frames.py failed";
      if (this.file === wanted) this.meta = null;
    }
    this.busy = null;
    this.preparing = false;
    cx.notify();
    if (this.again) {
      this.again = false;
      await this.prepare(cx, force);
    }
  }

  async step(direction, cx) {
    if (!this.gifs.length) return;
    // Mid-cut, the request is remembered instead of racing the running cut: `prepare`
    // answers it once with whatever is current by then.
    if (this.preparing) { this.again = true; return; }
    const at = this.gifs.indexOf(this.file);
    this.file = this.gifs[(at + direction + this.gifs.length) % this.gifs.length];
    this.meta = null;
    this.frame = 0;
    this.save();
    cx.notify();
    await this.prepare(cx);
  }

  shut() {
    setShared(FLAG, false);
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  // Being taken down by the host — the × leading here, the button, a layout switch,
  // quitting — leaves the flag as it is: the launcher owns it, and a kept window comes back
  // with the layout on its own.
  async close(_cx) {}

  // ── Drawing ───────────────────────────────────────────────────────────
  framePath(offset = 0) {
    const { dir, frames, count } = this.meta;
    const index = ((this.frame + offset) % count + count) % count;
    return `${dir}/${frames[index]}`;
  }

  // Handles. The box is anchored at the window's top-left, so the right and bottom
  // sides are the ones with somewhere to go: dragging a left edge would move the
  // window's own left edge, which the app owns and this box cannot.
  begin(edges, event, cx) {
    // Stop the press reaching the window, which would drag the whole thing instead.
    cx.stop_propagation();
    this.grab = { edges, x: event.position.x, y: event.position.y, w: this.w, h: this.h };
  }

  gripEast() {
    return div().id("gif-grip-e").absolute().right(0).top(0).bottom(0).w(GRIP)
      .cursor_ew_resize()
      .on_mouse_down("left", (event, cx) => this.begin("e", event, cx));
  }

  gripSouth() {
    return div().id("gif-grip-s").absolute().bottom(0).left(0).right(0).h(GRIP)
      .cursor_ns_resize()
      .on_mouse_down("left", (event, cx) => this.begin("s", event, cx));
  }

  gripCorner() {
    return div().id("gif-grip-se").absolute().right(0).bottom(0).w(GRIP * 2).h(GRIP * 2)
      .cursor_nwse_resize()
      .on_mouse_down("left", (event, cx) => this.begin("es", event, cx));
  }

  closeButton() {
    const t = theme();
    return h_flex()
      .id("gif-close")
      .absolute().right(3).top(3).size(18)
      .items_center().justify_center()
      .rounded(999).bg(t.surface).text_color(t.muted)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .cursor_pointer()
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .on_click(() => this.shut())
      .child(svg("mods/floating-gif/icons/x.svg").size(11));
  }

  note(text, tone) {
    const t = theme();
    return v_flex()
      .size_full().items_center().justify_center().p(10).rounded(8).gap(4)
      .bg(t.surface).border(1).border_color(tone ?? t.border)
      .child(div().text_size(11).text_color(t.muted).child(text));
  }

  // The GIF, with a hairline and its handles while the pointer is on it. Nothing when it
  // is not: that is the whole look.
  //
  // The frame before and the frame after are drawn too, at zero opacity, underneath the one
  // on screen. A window that only ever draws the current frame blanks on every change: the
  // host paints the box before the next PNG's texture is ready (12 blanks in 24 captures
  // with one image, 0 with the neighbours painted). They must stay invisible — the GIF's
  // background is keyed out, so neighbours drawn at full opacity showed through it as a
  // ghost of the next pose (measured at 17 % of the box, two characters on screen).
  picture(t) {
    const cell = (i, visible) =>
      div().absolute().top(0).left(0).w(this.w).h(this.h).opacity(visible ? 1 : 0)
        .child(image(this.framePath(i)).w(this.w).h(this.h));
    return div()
      .id("gif-picture")
      .relative()
      .w(this.w).h(this.h)
      .children([cell(-1, false), cell(1, false), cell(0, true)]) // last is on top
      // The hairline is its own layer on top of the picture, not a border on the box: a
      // border would inset the images by a pixel and make the whole GIF shift while hovered.
      .when(this.hover, (el) =>
        el.child(div().id("gif-edge").absolute().top(0).left(0).w(this.w).h(this.h).border(1).border_color(t.border)),
      );
  }

  render(cx) {
    if (!props()?.overlay) return div().id("gif-launcher"); // the launcher draws nothing

    const t = theme();
    const hover = (on) => { if (on !== this.hover) { this.hover = on; cx.notify(); } };

    if (!this.gifs.length || !this.meta) {
      const text = this.error ? this.error : this.gifs.length ? `${this.busy ?? "Preparing"}…` : `drop a .gif into ${DIR}/`;
      return div()
        .id("gif-root")
        .w(this.w).h(clamp(this.h, MIN_SIDE, SHORT))
        .on_hover(hover)
        .child(this.note(text, this.error ? t.blocked : undefined))
        .child(this.closeButton());
    }

    return div()
      .id("gif-root")
      .w(this.w).h(this.h)
      .on_hover(hover)
      // Right-click walks the folder: the lightest chooser for files that already
      // belong to the person.
      .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); this.step(-1, cx); })
      // A held handle follows the pointer across the window; any release ends it,
      // including one outside the box.
      .on_window_mouse_move((event, cx) => {
        if (!this.grab) return;
        // The move stream itself says when the button is no longer held: a release outside
        // the window never reaches the up handler, so the size is saved here too.
        if (event.pressed_button !== "left") {
          this.grab = null;
          this.save();
          cx.notify();
          return;
        }
        const zoom = settings().zoom ?? 1;
        const dx = (event.position.x - this.grab.x) / zoom;
        const dy = (event.position.y - this.grab.y) / zoom;
        if (this.grab.edges.includes("e")) this.w = clamp(Math.round(this.grab.w + dx), MIN_SIDE, MAX_SIDE);
        if (this.grab.edges.includes("s")) this.h = clamp(Math.round(this.grab.h + dy), MIN_SIDE, MAX_SIDE);
        this.sized = true;
        cx.notify();
      })
      .on_window_mouse_up("left", (_event, cx) => {
        if (!this.grab) return;
        this.grab = null;
        this.save(); // written once at the end of the drag, not on every move
        cx.notify();
      })
      .child(this.picture(t))
      // The handles are always mounted, not hover-gated: the first thing a pointer does is
      // look for the edge to grab, and an edge that appears only after hovering has nothing
      // to hover. They are invisible (6 px, no background) and only their cursor shows.
      .child(this.gripEast())
      .child(this.gripSouth())
      .child(this.gripCorner())
      .when(this.hover, (el) => el.child(this.closeButton()));
  }
}
