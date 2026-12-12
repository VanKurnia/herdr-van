import * as nfs from "fs/promises";
import { appHome, checking, shared, setShared } from "herdr";

export const MOD = "floating-gif";
export const DIR = "custom-gif";

const MEDIA = /\.gif$/i;
const K_ON = "floating-gif.on";
const K_PICKED = "floating-gif.picked";

// The settings live in one file of their own — mods-config/floating-gif.json — so they are kept when
// the person switches layout, and can be edited by hand (a save there applies live: see loadConfig and
// the watcher in startLauncher). shared() stays the live copy the render reads: the app persists it
// across a restart, so a toggle shows at once and a second window of the mod agrees without a read.
const dirPath = () => `${appHome()}/mods-config`;
const configPath = () => `${dirPath()}/${MOD}.json`;

const isClip = (name) => typeof name === "string" && MEDIA.test(name);

// Which clips have a box this session. shared() cannot list its own keys, so the file records the
// sizes of the files this mod has actually drawn.
const sized = new Set();

let reading = null;
let writing = Promise.resolve();

export const windowKey = (file) => `${MOD}:${file}`;
export const sizeKey = (file) => `${MOD}.size.${file}`;

export const on = () => shared(K_ON) === true;

export function setOn(value) {
  const next = Boolean(value);
  setShared(K_ON, next);
  void save({ on: next });
}

export const picked = () => {
  const list = shared(K_PICKED);
  return Array.isArray(list) ? list.filter(isClip) : [];
};

export function setPicked(list) {
  const keep = list.filter(isClip);
  setShared(K_PICKED, keep);
  void save({ picked: keep });
}

export function sizeOf(file) {
  if (isClip(file)) sized.add(file);
  const box = shared(sizeKey(file));
  return box && typeof box === "object" ? box : null;
}

export function setSize(file, box) {
  if (isClip(file)) sized.add(file);
  setShared(sizeKey(file), box);
  void save();
}

function body(over = {}) {
  const sizes = {};
  for (const file of sized) {
    const box = shared(sizeKey(file));
    if (box && typeof box === "object") sizes[file] = box;
  }
  return {
    _: "floating-gif: which clips float and how big. Written by the mod; a hand edit applies live.",
    on: on(),
    picked: picked(),
    sizes,
    ...over,
  };
}

// Serialised, so two quick changes cannot interleave into half a file, and the last one wins. A
// failed write is swallowed: a config the user cannot save must not stop a clip from floating.
function save(over = {}) {
  if (checking()) return writing;
  writing = writing.then(async () => {
    try {
      await nfs.mkdir(dirPath(), { recursive: true });
      await nfs.writeFile(configPath(), `${JSON.stringify(body(over), null, 2)}\n`, "utf8");
    } catch { /* next change writes the whole file again */ }
  });
  return writing;
}

// Read once, when the launcher starts, and mirror the file into shared() so the render needs no
// await. With no file yet, what is already in shared() is written out: the move loses nothing.
export function loadConfig() {
  reading ??= (async () => {
    try {
      const text = await nfs.readFile(configPath(), "utf8");
      const cfg = JSON.parse(text);
      if (typeof cfg?.on === "boolean") setShared(K_ON, cfg.on);
      if (Array.isArray(cfg?.picked)) setShared(K_PICKED, cfg.picked.filter(isClip));
      const sizes = cfg?.sizes && typeof cfg.sizes === "object" ? cfg.sizes : {};
      for (const [file, box] of Object.entries(sizes)) {
        if (!isClip(file) || !box || typeof box !== "object") continue;
        sized.add(file);
        setShared(sizeKey(file), box);
      }
      return true;
    } catch {
      await save();
      return false;
    }
  })();
  return reading;
}

export function reloadConfig() {
  reading = null;
  return loadConfig();
}

export async function listGifs() {
  const folder = `${appHome()}/${DIR}`;
  await nfs.mkdir(folder, { recursive: true });
  const entries = await nfs.readdir(folder, { withFileTypes: true });
  return entries
    .filter((entry) => !entry.isDirectory() && MEDIA.test(entry.name))
    .map((entry) => entry.name)
    .sort((a, b) => a.localeCompare(b));
}
