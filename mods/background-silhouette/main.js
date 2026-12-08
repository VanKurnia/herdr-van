// One picture, peeking in from the bottom-right, behind the live terminal text and in whatever colour
// the window is wearing: the helper turns the art into an accent-tinted PNG, and this mod points one
// layout node's background image at it. Nothing is drawn here — the block renders nothing and stays
// out of the way.
//
// What it will not do:
//   - touch the root background. `herdr-media-pywal` owns that field; this one owns `work-body`, and
//     its paths are under `silhouette/` so the two writers can never match each other's line.
//   - act on a picture it cannot read: no art, no edit.
//   - fight the user: once switched off (palette: Background silhouette), the field goes back to what
//     it was and nothing is painted again until it is switched back on.
//   - throw out of a pass: one failure must not stop the picture for the rest of the session.
import { View } from "gpui-kit";
import * as nfs from "fs/promises";
import {
  appHome, checking, exec, layout, nextCommand, notify, props, readTextFile, shared, theme, watchFolder,
  window as appWindow, writeTextFile,
} from "herdr";

const NAME = "background-silhouette";
const FLAG = "background-silhouette.disabled";
const NODE = "work-body";
const ART = "art/silhouette.png";
// The node cannot be measured from here, so the canvas is generated at the work area's aspect and the
// app's `fit: "cover"` scales it. A reshaped window is answered by `props.aspect`, not by new code.
const CANVAS_WIDTH = 1600;
const ASPECT = 1.54;
const IMAGE_PREFIX = "silhouette/";
const SHIPPED = ["main", "terminals", "win98"];
const POLL_MS = 1000;

const home = () => appHome();
const dataDir = () => `${home()}/data/herdr-van/${NAME}`;
const binaryPath = () => `${dataDir()}/bin/${NAME}.exe`;
const artPath = () => `${home()}/mods/${NAME}/${ART}`;
const artDir = () => `${home()}/mods/${NAME}/art`;
const outDir = () => `${home()}/silhouette`;
const logPath = () => `${dataDir()}/log.txt`;

// Herdr's layout() is an untyped tree; this walks the blocks, including floating ones.
function walk(node, visit) {
  if (!node || typeof node !== "object") return;
  visit(node);
  for (const child of node.children ?? []) walk(child, visit);
  for (const floating of node.floating ?? []) walk(floating, visit);
}

function findNode(tree, id) {
  let found = null;
  walk(tree, (node) => {
    if (!found && node.id === id) found = node;
  });
  return found;
}

function shownLayout() {
  const name = shared("layout");
  return typeof name === "string" && name ? name : null;
}

function imageOf(node) {
  const image = node?.background?.image;
  return typeof image === "string" ? image : "";
}

// The sandbox's fs/promises has no `stat` and no `appendFile`, so presence is asked as a question that
// works whichever shape the shim's `exists` has, and the log is rewritten from memory.
async function fileExists(path) {
  if (typeof nfs.exists === "function") {
    try {
      if (await nfs.exists(path)) return true;
    } catch {
      // A shim that wants a callback answers here; the read below settles it.
    }
  }
  try {
    await nfs.readFile(path);
    return true;
  } catch {
    return false;
  }
}

export default class BackgroundSilhouette extends View {
  init(props, cx) {
    this.props = props ?? {};
    this.lastAccent = null; // the accent the picture in place was painted in
    this.lastImage = null; // the path this mod last wrote into the node
    this.lastBackdrop = null; // the theme's background behind it
    this.lastLook = null; // aspect, art, inset and the two look knobs the last run used
    this.previous = undefined; // what the node's background was before the first overwrite
    this.dirty = true; // nothing painted since start, or something asked for a repaint
    this.disabled = localStorage.getItem(FLAG) === "1";
    this.lines = [];
    this.notified = new Set();
    this.watch = null; // the art folder's pending watch, kept so close() can release it
    if (checking()) return;

    // A loop, not a timer: one throw inside a timer callback and that timer never fires again, which
    // leaves the mod looking healthy while doing nothing.
    cx.spawn(async (cx) => {
      for (;;) {
        try {
          await this.sync(cx);
        } catch (error) {
          await this.log(`sync threw: ${error?.message ?? error}`);
        }
        await cx.sleep(POLL_MS);
      }
    });
    cx.spawn(async (cx) => {
      for (;;) {
        const name = await nextCommand();
        if (name === "toggle") await this.toggle(cx);
        if (name === "refresh") await this.refresh(cx);
      }
    });
    cx.spawn((cx) => this.observe(cx));
  }

  // Read live, not once: the person can edit this block's props in the layout and the picture follows
  // without a restart.
  get p() {
    return props() ?? this.props;
  }

  get node() {
    return this.p.node ?? NODE;
  }

  get aspect() {
    const aspect = Number(this.p.aspect);
    return Number.isFinite(aspect) && aspect > 0 ? aspect : ASPECT;
  }

  get art() {
    return this.p.art ?? ART;
  }

  // Everything that changes the generated picture. Any change here is a repaint, even when the accent
  // and the backdrop are the same as last time.
  get look() {
    return [this.aspect, this.art, this.p.inset, this.p.insetX, this.p.insetY, this.p.opacity, this.p.fade].join("|");
  }

  artFile() {
    return `${home()}/mods/${NAME}/${this.art}`;
  }

  // A watched art folder is the file-system signal that the picture was swapped or dropped in: a watch
  // can be reclaimed or start before the folder exists, so a failure here only means waiting again.
  async observe(cx) {
    for (;;) {
      try {
        this.watch = watchFolder(artDir());
        const changed = await this.watch;
        this.watch = null;
        if (changed.length) this.dirty = true;
      } catch {
        this.watch = null;
        await cx.sleep(3000);
      }
    }
  }

  close() {
    this.watch?.cancel();
    this.watch = null;
  }

  async sync(cx) {
    if (appWindow()?.visible === false) return;
    const name = shownLayout();
    if (!name || SHIPPED.includes(name)) return;
    const live = layout();
    const node = findNode(live, this.node);
    if (!node) return;

    if (this.disabled) {
      if (imageOf(node).startsWith(IMAGE_PREFIX)) await this.clear(name);
      return;
    }

    // The cheap question first: the accent, the backdrop and this mod's own path. Anything else — a
    // swapped picture, a missing field, a repaint request — sets `dirty`.
    const accent = theme().accent;
    const backdrop = theme().background;
    const current = imageOf(node);
    if (!this.dirty && this.look === this.lastLook && accent === this.lastAccent && backdrop === this.lastBackdrop && current === this.lastImage) {
      return;
    }

    if (!(await fileExists(this.artFile()))) {
      this.once("missing-art", {
        title: "Silhouette: no art",
        body: `Drop a picture at mods/${NAME}/${this.art} and it appears behind the terminal.`,
      });
      return;
    }

    const height = Math.max(1, Math.round(CANVAS_WIDTH / this.aspect));
    const args = [
      "--source", this.artFile(),
      "--out-dir", outDir(),
      "--accent", accent,
      "--width", String(CANVAS_WIDTH),
      "--height", String(height),
    ];
    // The look lives in the helper's defaults — light polarity, 0.80, a 40% bottom fade — so only a
    // person tuning those knobs ever puts them on the command line.
    if (Number.isFinite(Number(this.p.opacity))) args.push("--opacity", String(this.p.opacity));
    if (Number.isFinite(Number(this.p.fade))) args.push("--fade-bottom", String(this.p.fade));
    if (Number.isFinite(Number(this.p.inset))) args.push("--inset", String(this.p.inset));
    if (Number.isFinite(Number(this.p.insetX))) args.push("--inset-x", String(this.p.insetX));
    if (Number.isFinite(Number(this.p.insetY))) args.push("--inset-y", String(this.p.insetY));

    const result = await this.generate(args);
    await this.editLayout(name, result.rel);
    this.lastAccent = accent;
    this.lastBackdrop = backdrop;
    this.lastImage = result.rel;
    this.lastLook = this.look;
    this.dirty = false;

    if (Number(result.mean_alpha) < 0.05) {
      this.once("faint", {
        title: "Silhouette: nearly invisible",
        body: "The art reads at almost no opacity. Raise --white or lower --black on the helper.",
      });
    }
  }

  async generate(args) {
    const out = await exec(binaryPath(), args, { timeout: 120000 });
    const text = String(out.stdout ?? "").trim();
    const line = text.split("\n").filter(Boolean).pop() ?? "";
    let result = null;
    try {
      result = JSON.parse(line);
    } catch {
      throw new Error(`the helper said: ${line || String(out.stderr ?? "").slice(0, 200)}`);
    }
    if (!result?.ok) throw new Error(String(result?.error ?? "the helper failed without a reason"));
    return result;
  }

  // The only writer. It reads the layout file, changes this node's `background` and nothing else, and
  // writes it back only against the text it read.
  async editLayout(name, rel) {
    const file = `${home()}/layouts/${name}.json`;
    const text = await readTextFile(file);
    if (!text) {
      this.once(`unreadable:${file}`, { title: "Silhouette: cannot read the layout", body: file });
      return;
    }
    let tree = null;
    try {
      tree = JSON.parse(text);
    } catch (error) {
      throw new Error(`layouts/${name}.json is not JSON: ${error?.message ?? error}`);
    }
    const node = findNode(tree, this.node);
    if (!node) return;
    const root = tree.background?.image ?? "";

    const next = { image: rel, fit: "cover" };
    if (JSON.stringify(node.background ?? null) === JSON.stringify(next)) return;
    if (this.previous === undefined) this.previous = node.background ?? null;
    node.background = next;
    await writeTextFile(file, `${JSON.stringify(tree, null, 2)}\n`, text);

    const written = JSON.parse((await readTextFile(file)) ?? "{}");
    const checked = findNode(written, this.node);
    const rootAfter = written.background?.image ?? "";
    if (imageOf(checked) !== rel || rootAfter !== root) {
      this.once(`write:${rel}`, {
        title: "Silhouette: the layout did not take the picture",
        body: `layouts/${name}.json reads back as ${imageOf(checked) || "(nothing)"}.`,
      });
    }
  }

  async clear(name) {
    const file = `${home()}/layouts/${name}.json`;
    const text = await readTextFile(file);
    if (!text) return;
    const tree = JSON.parse(text);
    const node = findNode(tree, this.node);
    if (!node || !imageOf(node).startsWith(IMAGE_PREFIX)) return;
    const before = JSON.stringify(tree);
    if (this.previous === undefined || this.previous === null) delete node.background;
    else node.background = this.previous;
    if (JSON.stringify(tree) === before) return;
    await writeTextFile(file, `${JSON.stringify(tree, null, 2)}\n`, text);
    this.lastImage = null;
    this.dirty = true;
  }

  async toggle(cx) {
    this.disabled = !this.disabled;
    localStorage.setItem(FLAG, this.disabled ? "1" : "0");
    this.dirty = true;
    notify({
      title: this.disabled ? "Silhouette: off" : "Silhouette: on",
      body: this.disabled ? "The node is back to what it was." : "The picture follows the accent again.",
    });
    await this.sync(cx);
  }

  async refresh(cx) {
    this.dirty = true;
    await this.sync(cx);
    notify({ title: "Silhouette: repainted", body: `layouts/${shownLayout() ?? "?"}.json is up to date.` });
  }

  once(key, message) {
    if (this.notified.has(key)) return;
    this.notified.add(key);
    notify(message);
  }

  // In memory, then one write: the sandbox's fs/promises has no appendFile, and a swallowed append
  // inside a catch is a log that never says anything. A repeat replaces the line before it, so a
  // condition that persists cannot push the one line that explains it off the end.
  async log(line) {
    const stamp = new Date().toISOString().slice(0, 19);
    const entry = `${stamp} ${line}`;
    if (this.lines[this.lines.length - 1]?.slice(20) === line) this.lines.pop();
    this.lines.push(entry);
    if (this.lines.length > 200) this.lines = this.lines.slice(-200);
    try {
      await nfs.mkdir(dataDir(), { recursive: true });
      await nfs.writeFile(logPath(), `${this.lines.join("\n")}\n`, "utf8");
    } catch {
      // Nothing to say to: the log is the last resort.
    }
  }

  // A floating block sizes to its content, and an empty string is the only description that draws
  // nothing — the picture is the app's own node background, never this copy.
  render() {
    return "";
  }
}
