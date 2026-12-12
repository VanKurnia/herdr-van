// Follow the artwork: the cover the media mod is playing becomes the window's colours.
//
// The media mod already publishes what it is playing in data/media/state.json, cover included. This
// mod reads that, has pywal.py turn the cover into a wallpaper and a theme, and puts both in front of
// the user. Nothing here draws: it renders nothing, so its floating slot stays out of the way.
//
// What it will not do:
//   - fight the user: a theme they pick stays picked until the next cover arrives, and once this mod
//     has been told to stop (palette: Follow the artwork), it stops for good (the flag is sticky).
//   - change a window it never changed: if it has not applied anything, it has nothing to revert.
//   - act on a picture it could not read: a failed generation leaves the current colours alone.
//
// The base theme and the base wallpaper are never touched. `tokyo-night` and the base wallpaper are
// what "off" means, and they are restored as paths, not as regenerated colours.
import { View } from "gpui-kit";
import * as nfs from "fs/promises";
import {
  appHome, checking, exec, home, layout, nextCommand, notify, readTextFile, run, shared,
  watchFolder, writeTextFile,
} from "herdr";

const STATE = "data/media/state.json"; // the media mod's contract: title, playing, cover
const THEME = "pywal"; // written here, applied here
const BASE_THEME = "tokyo-night"; // the theme to come back to
const BASE_WALLPAPER = "backgrounds/tokyo-grid.png";
const FLAG = "herdr-media-pywal.disabled"; // sticky: the user turned it off
// The same flag also lives in a file of its own — mods-config/herdr-media-pywal.json — so it is kept
// when the layout is switched and can be edited by hand. localStorage stays the copy the render reads.
const configPath = () => `${appHome()}/mods-config/herdr-media-pywal.json`;

// GlazeWM wears the palette too: focused border ← accent, other windows ← ansi[8], the pair its config
// already carried by hand. It has no colour IPC, so the borders follow by rewriting the two anchored
// colour lines and asking the window manager to reload. Another machine may have no GlazeWM at all:
// the config file and the command are both checked before anything is written.
const GLAZE_CFG = () => `${home()}/.glzr/glazewm/config.yaml`;
const GLAZE_EXE = "glazewm";
const GLAZE_ACCENT = /(&herdr_accent\s+)'#[0-9a-fA-F]{6}'/;
const GLAZE_BORDER = /(&herdr_border\s+)'#[0-9a-fA-F]{6}'/;

// `home()` is documented as the user's home but has been the app folder on this build, so both bases
// are tried and the one that exists is kept: a machine with its own HERDR_APP_HOME still finds it.
function glazeCandidates() {
  const paths = [];
  const user = home();
  if (typeof user === "string" && user) paths.push(`${user}/.glzr/glazewm/config.yaml`);
  const app = appHome();
  if (typeof app === "string" && app) {
    const stripped = app.replace(/[\\/]\.config[\\/]herdr-app[\\/]?$/, "");
    if (stripped && stripped !== app) paths.push(`${stripped}/.glzr/glazewm/config.yaml`);
  }
  return [...new Set(paths)];
}
const POLL_MS = 5000;
const DEBOUNCE_MS = 400; // a burst of track changes (skipping) must not run python once per track

// The payload a palette is made from. The helper also writes `beat`, `tick` and `levels.json` twelve
// times a second; a watch batch carrying only those has nothing to say about colours.
const PAYLOAD = /(state\.json|cover-[^/\\]+\.png)$/i;

const home = () => appHome();
const statePath = () => `${home()}/${STATE}`;
const dataDir = () => `${home()}/data/herdr-van/herdr-media-pywal`;
// Other apps follow the colours through this file — pi's artwork-theme extension does. It is the one
// place that says whether the window is painted from a cover, and with which one.
const nowPath = () => `${home()}/data/herdr-media-pywal/now.json`;
const binaryPath = () => `${home()}/data/herdr-van/herdr-media-pywal/bin/pywal.exe`;
const themePath = () => `${home()}/themes/${THEME}.json`;

// Herdr's layout() is an untyped tree; this walks it for the blocks it needs to know about.
function walk(node, visit) {
  if (!node || typeof node !== "object") return;
  visit(node);
  for (const child of node.children ?? []) walk(child, visit);
  for (const floating of node.floating ?? []) walk(floating, visit);
}

function showsMedia() {
  let found = false;
  walk(layout(), (node) => {
    const content = node.content;
    if (content?.mod === "media" && !node.hidden) found = true;
  });
  return found;
}

function shownLayout() {
  const name = shared("layout");
  return typeof name === "string" && name ? name : null;
}

export default class MediaPywal extends View {
  init(_props, cx) {
    this.applied = null; // the cover we generated for last
    this.touched = false; // whether the theme or wallpaper has been changed by this mod
    this.problem = null; // the last failure, for the palette to report
    this.busy = false;
    this.watch = null; // the pending folder watch, kept so close() can release it
    this.wmPending = null; // the theme whose borders still have to reach GlazeWM
    this.glazeMissing = false; // no config or no command on this machine: stop asking
    this.glazeCfg = null; // the config path that exists here
    this.disabled = localStorage.getItem(FLAG) === "1";
    if (checking()) return;
    this.log(`init: following covers; log at ${dataDir()}/log.txt`);
    cx.spawn(async (cx) => {
      await this.loadConfig();
      cx.notify();
    });
    // A hand edit to the config applies live: one watch on the folder that holds it, settled by the
    // fact that this mod writes the same values back on a toggle.
    cx.spawn(async (cx) => {
      for (;;) {
        try {
          const changed = await watchFolder(`${home()}/mods-config`);
          if (!changed.some((path) => /herdr-media-pywal\.json$/.test(String(path)))) continue;
          await this.loadConfig();
          cx.notify();
          this.sync(cx);
        } catch {
          await cx.sleep(3000);
        }
      }
    });
    cx.spawn((cx) => this.observe(cx));
    // A loop, not a timer: a callback that throws takes its timer with it, and this mod has already
    // died that way once. Every pass is caught, so one bad generation cannot stop the colours for
    // the rest of the session, and each failure is written down instead of vanishing into a console
    // that only a check reads. The watch is the fast path; this is the fallback that always runs.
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
        if (name === "toggle") this.toggle(cx);
        if (name === "refresh") {
          this.applied = null;
          this.sync(cx);
        }
      }
    });
  }

  // The media mod writes state.json and a cover in one go; watching the folder means a track change
  // is answered at once instead of at the next poll. The poll is the fallback: a watch can be
  // reclaimed, and a failure must not leave the colours stuck on the last song forever.
  //
  // The handle is kept so close() can cancel it, and a batch of the helper's per-frame files is
  // dropped: watching a folder is cheap, reacting to every beat it writes is not.
  async observe(cx) {
    for (;;) {
      try {
        this.watch = watchFolder(`${home()}/data/media`);
        const changed = await this.watch;
        this.watch = null;
        if (changed.some((path) => PAYLOAD.test(String(path)))) {
          await this.sync(cx).catch((error) => this.log(`sync threw: ${error?.message ?? error}`));
        }
      } catch {
        // Nothing to watch yet, or the watch was reclaimed: wait, then try again.
        this.watch = null;
        await cx.sleep(3000);
      }
    }
  }

  // The watch is the only thing this copy holds. Cancel it on close so the next copy is not
  // competing for the app's pending watches; the colours stay as they were last applied, because
  // unmounting a floating slot is not the user asking for the base theme back.
  close() {
    this.watch?.cancel();
    this.watch = null;
  }

  // Read from mods-config/herdr-media-pywal.json when this copy starts and whenever that file is
  // saved, and written back on every toggle. With no file yet, the localStorage copy is written out,
  // so a person who already turned this off keeps it off.
  async loadConfig() {
    try {
      const text = await readTextFile(configPath());
      const cfg = text ? JSON.parse(text) : null;
      if (typeof cfg?.disabled !== "boolean" || cfg.disabled === this.disabled) return;
      this.disabled = cfg.disabled;
      localStorage.setItem(FLAG, this.disabled ? "1" : "0");
    } catch {
      this.saveConfig();
    }
  }

  saveConfig() {
    if (checking()) return;
    const body = {
      _: "herdr-media-pywal: the sticky off switch. Written by the mod; a hand edit applies live.",
      disabled: this.disabled,
    };
    nfs.mkdir(`${home()}/mods-config`, { recursive: true })
      .then(() => writeTextFile(configPath(), `${JSON.stringify(body, null, 2)}\n`))
      .catch(() => { /* the flag still holds for this session */ });
  }

  toggle(cx) {
    this.disabled = !this.disabled;
    localStorage.setItem(FLAG, this.disabled ? "1" : "0");
    this.saveConfig();
    this.applied = null;
    notify({
      title: this.disabled ? "Colours follow the artwork: off" : "Colours follow the artwork: on",
      body: this.disabled ? "Back to the base theme and wallpaper." : "The next cover repaints the window.",
    });
    this.sync(cx);
  }

  // One line per event, appended under the mod's data folder. `console.log` goes nowhere a person
  // can look, and this mod has now died twice while looking healthy from outside (errors empty,
  // check passing). A trace on disk is the difference between a diagnosis and a guess.
  log(line) {
    const file = `${dataDir()}/log.txt`;
    const stamp = new Date().toISOString().slice(0, 19);
    const lines = this.lines ?? [];
    // A condition that persists — an unreadable state.json, say — is asked about every five seconds,
    // and appending it each time would push the one line that explains it out of a 200-line log. A
    // repeat replaces the line before it instead.
    if (lines.length && lines[lines.length - 1].slice(20) === line) lines[lines.length - 1] = `${stamp} ${line}`;
    else lines.push(`${stamp} ${line}`);
    this.lines = lines.slice(-200);
    this.chain = (this.chain ?? Promise.resolve()).then(async () => {
      // The folder exists only after pywal.py has cached its fit into it, and writeFile never makes
      // one: without this the first generation's failure — the line worth having — is the one lost
      // to the catch, which is how this mod has twice looked healthy while doing nothing.
      try {
        await nfs.mkdir(dataDir(), { recursive: true });
        await nfs.writeFile(file, `${this.lines.join("\n")}\n`, "utf8");
      } catch {}
    });
    return this.chain;
  }

  async sync(cx) {
    if (this.busy) return; // one generation at a time: a second would race the files
    // A reload clears active binding modes, so borders that could not be written while one was open
    // are retried here — the poll is the retry, no timer of its own.
    if (this.wmPending) await this.syncGlazeWm(this.wmPending);
    if (this.disabled) {
      await this.revert(cx, "off");
      return;
    }
    if (!showsMedia()) {
      // Toggled off by the user: the media mod is not in this layout, so nothing is playing here.
      await this.revert(cx, "media not shown");
      return;
    }
    // readTextFile resolves with null for a file that is not there, and rejects only for a real
    // failure. Those are different things: absent means nothing is playing; unreadable means the
    // colours should stay as they are rather than flap to the base theme over a locked file.
    let text = null;
    try {
      text = await readTextFile(statePath());
    } catch (error) {
      // console.log goes somewhere the person cannot look, and this is the failure that leaves the
      // window stuck: an unreadable state.json means the colours are neither applied nor reverted.
      await this.log(`reading state.json failed: ${error?.message ?? error}`);
      return;
    }
    if (!text) {
      await this.revert(cx, "nothing playing");
      return;
    }
    let state;
    try {
      state = JSON.parse(text);
    } catch {
      await this.log("state.json is not JSON; leaving the colours alone");
      return;
    }
    const cover = typeof state?.cover === "string" ? state.cover : "";
    if (!cover) {
      await this.revert(cx, "no cover");
      return;
    }
    if (cover === this.applied) return; // already the window's colours
    // A paused track keeps its cover: the window stays on it rather than flashing back.
    if (state.playing === false && state.session === false) {
      await this.revert(cx, "stopped");
      return;
    }

    // Debounce and staleness in one mechanism: skipping five tracks in a row runs python once, and a
    // generation that finishes after the track changed again is dropped instead of painting the
    // cover the user already left.
    const token = (this.token ?? 0) + 1;
    this.token = token;
    await cx.sleep(DEBOUNCE_MS);
    if (token !== this.token) return; // another cover arrived while this one was settling

    this.busy = true;
    try {
      const result = await this.generate(cx, cover, state);
      if (token !== this.token) return; // the track moved on while the palette was being built
      if (!result?.ok) {
        this.problem = result?.error ?? "generation failed";
        await this.log(`generation failed for ${cover}: ${this.problem}`);
        return;
      }
      await this.paint(cx, result);
      this.applied = cover;
      this.problem = null;
      await this.publish(true, {
        theme: result.theme,
        wallpaper: result.wallpaper,
        cover,
        title: typeof state?.title === "string" ? state.title : "",
      });
      await this.log(`applied ${result.digest ?? cover} (${state?.title ?? ""})`);
    } catch (error) {
      this.problem = String(error?.message ?? error);
      await this.log(`threw for ${cover}: ${this.problem}`);
    } finally {
      this.busy = false;
    }
  }

  async generate(cx, cover, state) {
    // `--write-pi-theme` / `--write-pig-theme` colour pi and PiG from the same palette: each one
    // watches the themes folder of the theme it has active, so writing that file is all it takes —
    // no extension, no reload.
    const args = [
      "--cover", `${home()}/${cover}`,
      "--app-home", home(),
      "--data-dir", dataDir(),
      "--write-pi-theme",
      "--write-pig-theme",
      "--title", typeof state?.title === "string" ? state.title : "",
    ];
    const out = await exec(binaryPath(), args, { timeout: 120000 });
    const text = String(out.stdout ?? "").trim();
    const line = text.split("\n").filter(Boolean).pop() ?? "";
    try {
      return JSON.parse(line);
    } catch {
      throw new Error(`pywal.py said: ${line || String(out.stderr ?? "").slice(0, 200)}`);
    }
  }

  // Both halves are the app's own files: the theme is a file in themes/, the wallpaper a path in the
  // shown layout. Writing the layout's background is a text edit of the one field, so everything
  // else in that file — sizes, colours, mods — is left exactly as the user wrote it.
  async paint(cx, result) {
    run("app.theme", { name: result.theme });
    await this.setBackground(result.wallpaper);
    await this.syncGlazeWm(result.theme);
    this.touched = true;
  }

  async revert(cx, why) {
    if (!this.touched) return; // never changed it, so there is nothing to put back
    run("app.theme", { name: BASE_THEME });
    await this.setBackground(BASE_WALLPAPER);
    await this.restorePiTheme();
    await this.syncGlazeWm(BASE_THEME);
    this.touched = false;
    this.applied = null;
    await this.publish(false, { theme: BASE_THEME });
    await this.log(`reverted (${why})`);
  }

  // pi and PiG wear a custom theme of their own (`artwork`), so putting it back means mapping the
  // base theme onto that file again — not calling into either: while the file is the active theme,
  // they reload it. Same shape of palette, same mapping; only the source differs.
  async restorePiTheme() {
    try {
      await exec(binaryPath(), ["--base", "--app-home", home(), "--write-pi-theme", "--write-pig-theme"], {
        timeout: 60000,
      });
    } catch (error) {
      await this.log(`pi/pig theme restore failed: ${error?.message ?? error}`);
    }
  }

  // The colours of a theme file, in the two shapes GlazeWM wants. Absent or malformed means "leave
  // the borders alone": a half-read theme must not paint half a palette.
  async themeColors(themeName) {
    let text = null;
    try {
      text = await readTextFile(`${home()}/themes/${themeName}.json`);
    } catch {
      return null;
    }
    if (!text) return null;
    try {
      const theme = JSON.parse(text);
      const accent = theme?.colors?.accent;
      const dim = Array.isArray(theme?.ansi) ? theme.ansi[8] : null;
      if (typeof accent !== "string" || typeof dim !== "string") return null;
      return { accent, dim };
    } catch {
      return null;
    }
  }

  // One more consumer of the palette, next to the theme, the wallpaper and pi. Every step is guarded:
  // a machine without GlazeWM, a config without the anchors, a window manager that refuses to reload
  // — each is logged once and then skipped, never retried in a loop.
  async syncGlazeWm(themeName) {
    if (this.glazeMissing) return;
    const colors = await this.themeColors(themeName);
    if (!colors) return;

    let text = null;
    let cfgPath = this.glazeCfg;
    try {
      if (cfgPath) {
        text = await readTextFile(cfgPath);
      } else {
        for (const path of glazeCandidates()) {
          text = await readTextFile(path);
          if (text) {
            cfgPath = path;
            break;
          }
        }
      }
    } catch (error) {
      await this.log(`glazewm: cannot read ${cfgPath ?? glazeCandidates().join(" / ")}: ${error?.message ?? error}`);
      return; // unreadable config: the borders stay as they are rather than flapping
    }
    if (!text) {
      this.glazeMissing = true;
      await this.log(`glazewm: no config at ${glazeCandidates().join(" / ")}, leaving borders alone`);
      return;
    }
    this.glazeCfg = cfgPath;
    if (!GLAZE_ACCENT.test(text) || !GLAZE_BORDER.test(text)) {
      this.glazeMissing = true;
      await this.log("glazewm: anchors missing in config.yaml, leaving borders alone");
      return;
    }

    const next = text
      .replace(GLAZE_ACCENT, `$1'${colors.accent}'`)
      .replace(GLAZE_BORDER, `$1'${colors.dim}'`);
    if (next === text) {
      this.wmPending = null; // already those colours
      return;
    }

    // Everything else is deferred while a binding mode is open: reloading clears it.
    try {
      const out = await exec(GLAZE_EXE, ["query", "binding-modes"], { timeout: 10000 });
      const modes = JSON.parse(String(out.stdout ?? "").trim() || "{}")?.data?.bindingModes ?? [];
      if (modes.length) {
        this.wmPending = themeName;
        return;
      }
    } catch (error) {
      this.glazeMissing = true;
      await this.log(`glazewm: not available (${error?.message ?? error}), leaving borders alone`);
      return;
    }

    try {
      await writeTextFile(cfgPath, next, text); // a hand edit mid-write wins over this
      await exec(GLAZE_EXE, ["command", "wm-reload-config"], { timeout: 15000 });
      this.wmPending = null;
      await this.log(`glazewm: borders ${colors.accent} / ${colors.dim}`);
    } catch (error) {
      await this.log(`glazewm: update failed (${error?.message ?? error})`);
    }
  }

  // The state other apps read: `active` and what is painted. Written only when it changes, so a reader
  // polling the file sees one write per cover rather than one per poll — and the timestamp is added
  // after that comparison, or nothing would ever match.
  async publish(active, extra = {}) {
    const body = { active, v: 1, ...extra };
    const key = JSON.stringify(body);
    if (key === this.published) return;
    this.published = key;
    const text = `${JSON.stringify({ ...body, at: new Date().toISOString() }, null, 2)}\n`;
    try {
      await nfs.mkdir(`${home()}/data/herdr-media-pywal`, { recursive: true });
      await nfs.writeFile(nowPath(), text, "utf8");
    } catch (error) {
      await this.log(`cannot write now.json: ${error?.message ?? error}`);
    }
  }

  async setBackground(path) {
    const name = shownLayout();
    if (!name) return;
    const file = `${home()}/layouts/${name}.json`;
    let text = null;
    try {
      text = await readTextFile(file);
    } catch (error) {
      await this.log(`cannot read ${file}: ${error?.message ?? error}`);
      return;
    }
    if (!text) return;
    const next = text.replace(/"image"\s*:\s*"backgrounds\/[^"]*"/, `"image": "${path}"`);
    if (next === text) return; // already that picture: rewriting would only churn the file
    try {
      await writeTextFile(file, next, text);
    } catch (error) {
      await this.log(`cannot write ${file}: ${error?.message ?? error}`);
    }
  }

  // Nothing is drawn. `render` must return an element, an entity or a string, and an empty string is
  // the only description that draws nothing; a floating block sizes to its content, so this copy keeps
  // running with no frame over the layout.
  render() {
    return "";
  }
}
