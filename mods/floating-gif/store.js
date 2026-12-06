import * as nfs from "fs/promises";
import { appHome, shared, setShared } from "herdr";

export const MOD = "floating-gif";
export const DIR = "custom-gif";

const MEDIA = /\.gif$/i;
const K_ON = "floating-gif.on";
const K_PICKED = "floating-gif.picked";

const isClip = (name) => typeof name === "string" && MEDIA.test(name);

export const windowKey = (file) => `${MOD}:${file}`;
export const sizeKey = (file) => `${MOD}.size.${file}`;

export const on = () => shared(K_ON) === true;
export const setOn = (value) => setShared(K_ON, Boolean(value));

export const picked = () => {
  const list = shared(K_PICKED);
  return Array.isArray(list) ? list.filter(isClip) : [];
};

export const setPicked = (list) => setShared(K_PICKED, list.filter(isClip));

export function sizeOf(file) {
  const box = shared(sizeKey(file));
  return box && typeof box === "object" ? box : null;
}

export const setSize = (file, box) => setShared(sizeKey(file), box);

export async function listGifs() {
  const folder = `${appHome()}/${DIR}`;
  await nfs.mkdir(folder, { recursive: true });
  const entries = await nfs.readdir(folder, { withFileTypes: true });
  return entries
    .filter((entry) => !entry.isDirectory() && MEDIA.test(entry.name))
    .map((entry) => entry.name)
    .sort((a, b) => a.localeCompare(b));
}
