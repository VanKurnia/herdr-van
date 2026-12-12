// The names that belong to other mods, in one place: this is the only file in herdr-van that may
// name another mod's assets, commands or state. A part that needs a missing counterpart hides itself
// instead of throwing.
import { shared } from "herdr";

export const MEDIA = {
  block: "media",
  state: "media.now",
  commands: { prev: "media.prev", toggle: "media.toggle", next: "media.next" },
  icon: (name) => `mods/media/icons/${name}.svg`,
  rowIcon: "mods/media/audio-lines.svg",
};

export const GIF = { state: "floating-gif.on", icon: "mods/floating-gif/icon.svg", chooser: "floating-gif" };

export const CHANGES = {
  block: "herdr-filechanges",
  label: "Pi Changes",
  icon: "custom-icons/pig.svg",
  state: "herdr-filechanges.panels",
};

export const PREFIX = { state: "prefix.armed" };

// The prefix mod publishes when its wait ends (epoch ms); a value that is not a future number is a
// stale flag from a copy that died, and the badge stays dark.
export const armed = () => Number(shared(PREFIX.state)) > Date.now();

export const OVERLAYS = { spaceMenu: "menu", tabMenu: "menu", newTab: "new-menu", picker: "picker" };
