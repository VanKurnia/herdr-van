import { View, div, image, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { theme, props, settings, window, checking, openOverlay, closeOverlay, nextCommand, shared, appHome, watchFolder } from "herdr";
import { MOD, DIR, windowKey, sizeKey, on, setOn, picked, setPicked, sizeOf, setSize, listGifs, loadConfig, reloadConfig } from "./store.js";
import { ensurePlayback } from "./cache.js";
import { chooser } from "./picker.js";

const CELL = 240;
const MIN_SIDE = 96;
const MAX_SIDE = 900;
const GRIP = 6;
const CHECK_MS = 700;

const clamp = (value, low, high) => Math.min(high, Math.max(low, value));

export default class FloatingGif extends View {
  init(_props, cx) {
    const given = props() ?? {};
    if (given.file) this.startWindow(given.file, cx);
    else if (given.overlay) this.startChooser(cx);
    else this.startLauncher(cx);
  }

  startLauncher(cx) {
    this.windows = new Map();
    this.signature = null;
    this.syncing = false;
    // A check draws the mod once and starts neither the command loop nor the watcher: a watch left
    // pending when the check tears the build down is reported as a stranded task.
    if (checking()) return;
    // The settings file first, then a watch on the folder that holds it: a hand edit to
    // mods-config/floating-gif.json applies without a reload. The mod never writes that folder
    // except through save(), which mirrors the same values back, so the watcher settles at once.
    cx.spawn(async (cx) => {
      await loadConfig();
      cx.notify();
    });
    cx.spawn(async (cx) => {
      try {
        for (;;) {
          const changed = await watchFolder(`${appHome()}/mods-config`);
          if (!changed.some((path) => /floating-gif\.json$/.test(String(path)))) continue;
          await reloadConfig();
          cx.notify();
        }
      } catch { /* watcher ends with the copy */ }
    });
    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "choose") this.openChooser();
        else if (command === "hide") setOn(false);
        else if (command === "toggle") setOn(!on());
      }
    });
  }

  syncWindows(cx) {
    if (this.syncing) return;

    const want = on() ? picked() : [];
    const signature = `${shared("layout")}|${want.join("\u0000")}`;
    if (signature === this.signature) return;

    this.syncing = true;
    cx.spawn(async (cx) => {
      try {
        const available = want.length ? await listGifs().catch(() => want) : want;
        const keep = want.filter((file) => available.includes(file));
        if (keep.length !== want.length) {
          setPicked(keep);
          if (!keep.length) setOn(false);
        }

        for (const [file, id] of [...this.windows]) {
          if (keep.includes(file)) continue;
          closeOverlay(id);
          this.windows.delete(file);
        }

        keep.forEach((file, index) => {
          if (this.windows.has(file)) return;
          const spec = { mod: MOD, kind: "window", frame: "none", key: windowKey(file), props: { file } };
          if (!sizeOf(file)) spec.at = { x: 60 + (index % 4) * 300, y: 180 + Math.floor(index / 4) * 300 };
          const id = openOverlay(spec);
          if (id) this.windows.set(file, id);
        });

        this.signature = signature;
      } finally {
        this.syncing = false;
      }
    });
  }

  openChooser() {
    return openOverlay({ mod: MOD, kind: "dialog", width: 400, height: 380, props: { picker: true } });
  }

  startChooser(cx) {
    this.chooserNames = [];
    this.chosen = new Set(picked());
    this.chooserHover = null;
    this.chooserError = null;
    this.loaded = false;
    cx.spawn(async (cx) => {
      try {
        this.chooserNames = await listGifs();
        const present = new Set(this.chooserNames);
        for (const name of [...this.chosen]) if (!present.has(name)) this.chosen.delete(name);
      } catch (error) {
        this.chooserError = `no ${DIR}/ — ${error?.message ?? error}`;
      }
      this.loaded = true;
      cx.notify();
    });
  }

  toggleChoice(name) {
    if (this.chosen.has(name)) this.chosen.delete(name);
    else this.chosen.add(name);
  }

  confirmChoice() {
    if (!this.loaded || !this.chosen.size) return;
    setPicked([...this.chosen]);
    setOn(true);
    this.closeSelf();
  }

  hideAll() {
    setOn(false);
    this.closeSelf();
  }

  closeSelf() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  startWindow(file, cx) {
    this.file = file;
    this.ratio = 1;
    this.source = 0;
    this.frames = [];
    this.index = 0;
    this.hover = false;
    this.grab = null;

    const box = sizeOf(file);
    if (box) {
      this.ratio = box.w / box.h;
      this.setWidth(box.w);
    } else {
      this.w = CELL;
      this.h = CELL;
    }

    if (!checking()) cx.spawn(async (cx) => this.load(cx));

    cx.timer.every(CHECK_MS, () => {
      if (window()?.visible === false) return;
      if (!on() || !picked().includes(this.file)) this.closeSelf();
    });

    cx.spawn(async (cx) => {
      for (;;) {
        const command = await nextCommand();
        if (command === "close") this.shut();
      }
    });
  }

  async load(cx) {
    const playback = await ensurePlayback(this.file);
    this.ratio = playback.width / playback.height;
    this.source = playback.width;
    this.frames = playback.frames;
    this.index = 0;
    this.setWidth(sizeOf(this.file)?.w ?? this.naturalWidth());
    this.save();
    cx.notify();
    this.step(cx);
  }

  step(cx) {
    const frame = this.frames[this.index];
    cx.timer.after(frame.delay, (cx) => {
      if (!this.frames.length) return;
      if (window()?.visible !== false) {
        this.index = (this.index + 1) % this.frames.length;
        cx.notify();
      }
      this.step(cx);
    });
  }

  naturalWidth() {
    return Math.min(this.source, CELL);
  }

  setWidth(width) {
    const low = Math.max(MIN_SIDE, Math.ceil(MIN_SIDE * this.ratio));
    const high = Math.max(low, Math.min(MAX_SIDE, Math.floor(MAX_SIDE * this.ratio)));
    this.w = clamp(Math.round(width), low, high);
    this.h = clamp(Math.round(this.w / this.ratio), MIN_SIDE, MAX_SIDE);
  }

  save() {
    setSize(this.file, { w: this.w, h: this.h });
  }

  shut() {
    const rest = picked().filter((name) => name !== this.file);
    setPicked(rest);
    if (!rest.length) setOn(false);
    this.closeSelf();
  }

  async close(_cx) {}

  begin(edges, event, cx) {
    cx.stop_propagation();
    this.grab = { edges, x: event.position.x, y: event.position.y, w: this.w, h: this.h };
  }

  endGrab() {
    if (!this.grab) return false;
    this.grab = null;
    this.save();
    return true;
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
      .absolute().right(10).top(4).size(20)
      .items_center().justify_center()
      .rounded(999).bg(t.surface).text_color(t.accent)
      .hover((s) => s.bg(t.accent).text_color(t.accent_foreground))
      .cursor_pointer()
      .on_mouse_down("left", (_event, cx) => cx.stop_propagation())
      .on_click(() => this.shut())
      .child(svg("mods/floating-gif/icons/x.svg").size(12));
  }

  picture() {
    const layer = (offset, visible) => {
      const frame = this.frames[(this.index + offset + this.frames.length) % this.frames.length];
      return div().absolute().top(0).left(0).w(this.w).h(this.h).opacity(visible ? 1 : 0)
        .child(image(frame.path).w(this.w).h(this.h));
    };
    if (!this.frames.length) return div().w(this.w).h(this.h);
    return div()
      .id("gif-picture")
      .relative()
      .w(this.w).h(this.h)
      .children([layer(-1, false), layer(1, false), layer(0, true)]);
  }

  render(cx) {
    const t = theme();
    const given = props() ?? {};
    if (given.picker || (given.overlay && !given.file)) return chooser(this, t);
    if (!given.file) {
      this.syncWindows(cx);
      return div().id("gif-launcher");
    }

    const hover = (value, cx) => {
      if (value === this.hover) return;
      this.hover = value;
      cx.notify();
    };

    return div()
      .id("gif-root")
      .w(this.w).h(this.h)
      .on_hover(hover)
      .on_mouse_down("left", () => { this.grab = null; })
      .on_mouse_down("right", (_event, cx) => {
        cx.stop_propagation();
        this.setWidth(this.naturalWidth());
        this.save();
        cx.notify();
      })
      .on_window_mouse_move((event, cx) => {
        if (!this.grab) return;
        if (event.pressed_button !== "left") {
          if (this.endGrab()) cx.notify();
          return;
        }
        const zoom = settings().zoom ?? 1;
        const dx = (event.position.x - this.grab.x) / zoom;
        const dy = (event.position.y - this.grab.y) / zoom;
        if (this.grab.edges.includes("e")) this.setWidth(this.grab.w + dx);
        else if (this.grab.edges.includes("s")) this.setWidth((this.grab.h + dy) * this.ratio);
        cx.notify();
      })
      .on_window_mouse_up("left", (_event, cx) => {
        if (this.endGrab()) cx.notify();
      })
      .child(this.picture())
      .when(this.hover, (el) =>
        el.child(div().id("gif-edge").absolute().top(0).left(0).w(this.w).h(this.h).border(1).border_color(t.accent)),
      )
      .child(this.gripEast())
      .child(this.gripSouth())
      .child(this.gripCorner())
      .when(this.hover, (el) => el.child(this.closeButton()));
  }
}
