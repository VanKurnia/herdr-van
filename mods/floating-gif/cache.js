import * as nfs from "fs/promises";
import { appHome, exec } from "herdr";
import { DIR } from "./store.js";

const CACHE = "play-cache";
const GENERATOR = "data/floating-gif/bin/gif-frames.exe";

async function manifestOf(folder) {
  const saved = JSON.parse(await nfs.readFile(`${appHome()}/${folder}/frames.json`, "utf8"));
  return saved.frames.length ? saved : null;
}

export async function ensurePlayback(file) {
  const folder = `${DIR}/${CACHE}/${file.replace(/\.[a-z0-9]+$/i, "")}`;

  let saved = null;
  try {
    saved = await manifestOf(folder);
  } catch {}

  if (!saved) {
    await exec(
      `${appHome()}/${GENERATOR}`,
      [`${appHome()}/${DIR}/${file}`, `${appHome()}/${folder}`],
      { timeout: 180000 },
    );
    saved = await manifestOf(folder);
  }

  return {
    width: saved.width,
    height: saved.height,
    frames: saved.frames.map((entry) => ({ path: `${folder}/${entry.name}`, delay: entry.delay })),
  };
}
