// Workspace snapshots: what each live space is shaped like, kept in shared
// state so the sidebar list and restore can render it. No UI here, only the
// store and the readers that fill it.

import { readTextFile, exec, spaces, panes, shared, setShared, run, notify, window } from "herdr";
import { park, userHome } from "./lib.js";

export const LIST = "workspace.list";
export const MODE = "workspace.mode";

// The store, always shaped: a version and the saved records.
export function list() {
  const s = shared(LIST);
  if (s && typeof s === "object" && Array.isArray(s.records)) return { v: 1, records: s.records };
  return { v: 1, records: [] };
}

// A write re-renders every part, so only a real change is written.
export function writeList(next) {
  if (JSON.stringify(shared(LIST)) === JSON.stringify(next)) return;
  setShared(LIST, next);
}

// One pass per render: the record behind each live space, for its icon.
export function liveRecords() {
  const map = new Map();
  for (const r of list().records) if (r.live != null) map.set(r.live, r);
  return map;
}

const patchIcon = (id, icon) => writeList({ v: 1, records: list().records.map((r) => (r.id === id ? { ...r, icon } : r)) });

// The icon of a saved record, or of a live space that has none yet: a live
// space with no record gets one first, because the record is the only thing
// that outlives the space. Returns { error } when the save cannot happen.
export async function setIcon({ space, record: id }, icon) {
  // A row's record can lag a render behind, so the live space answers for it.
  const target = id ?? liveRecords().get(space)?.id;
  if (target) { patchIcon(target, icon); return null; }
  if (!icon) return null;
  const saved = await saveSpace(space);
  if (saved.error) return saved;
  patchIcon(saved.id, icon);
  return null;
}

// The core keeps one `default/docs.json` in its data folder: %LOCALAPPDATA%\herdr-core on
// Windows, $XDG_DATA_HOME/herdr-core (else ~/.local/share) elsewhere. The file that answered is
// kept, so the search runs once per copy.
const DOC_DIRS = ["AppData/Local/herdr-core", ".local/share/herdr-core"];
let docPath = null;
let askedOs = false;

async function findDoc() {
  if (docPath) return docPath;
  for (const dir of DOC_DIRS) {
    const path = `${userHome()}/${dir}/default/docs.json`;
    const text = await readTextFile(path).catch(() => null);
    if (text != null) return (docPath = path);
  }
  // Last resort, once: ask the OS, for a home folder that is not where the app sits.
  if (!askedOs) {
    askedOs = true;
    const r = await (window()?.platform === "windows"
      ? exec("powershell", ["-NoProfile", "-NonInteractive", "-Command",
          "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); Write-Output $env:LOCALAPPDATA"], {})
      : exec("sh", ["-c", 'printf %s "${XDG_DATA_HOME:-$HOME/.local/share}"'], {})).catch(() => null);
    const data = r?.code === 0 ? r.stdout.trim().replace(/\\/g, "/").replace(/\/$/, "") : "";
    if (data) {
      const path = `${data}/herdr-core/default/docs.json`;
      if ((await readTextFile(path).catch(() => null)) != null) return (docPath = path);
    }
  }
  return null;
}

// The core's app document (spaces and their tab trees), or null. Never throws: a
// mod must not throw in init, or the sidebar keeps the last good build.
export async function readDoc() {
  try {
    const path = await findDoc();
    if (!path) return null;
    const text = await readTextFile(path);
    const value = text == null ? null : JSON.parse(text)?.["herdr-app"]?.value;
    if (Array.isArray(value?.spaces)) return value;
    docPath = null; // it went away or changed shape: look again next time
  } catch {}
  return null;
}

// Cheap string for "did the structure change": space and tab ids with pane
// counts, plus each pane's id and live folder. Takes the arrays the caller
// already read — never calls spaces()/panes() here (the 1 s tick copies both).
export function signature(sp, ps) {
  const tabs = sp.map((s) => `${s.id}:${(s.tabs ?? []).map((t) => `${t.id}/${t.panes}`).join(",")}`).join(";");
  const folders = ps.map((p) => `${p.pane}=${p.cwd ?? ""}`).join(";");
  return `${tabs}|${folders}`;
}

// A doc tree with ids and weights stripped (they change on re-creation and
// weights are not restorable): containers keep type and children only, leaves
// keep their content verbatim plus their live folder, matched by terminal
// address rather than array position.
function copyRoot(root, ps) {
  if (!root) return root;
  if (root.type === "block") {
    const term = root.content?.terminal;
    const cwd = term == null ? null : (ps.find((p) => p.terminal === term)?.cwd ?? null);
    return { type: "block", content: root.content, cwd };
  }
  return { type: root.type, children: (root.children ?? []).map((c) => copyRoot(c, ps)) };
}

// Every live space's shape, keyed by space id: name and folder from the space as it is now,
// named/machine/active from spaces() (live-only; the doc has no such fields). The doc's `name`
// is null for a space nobody named and its `folder` is where the space was made, not where its
// terminals are now, so spaces() answers both first and the doc is only the fallback: otherwise
// saving an unnamed space stored "" and the reopen went back to the folder it started in.
export function snapshotDoc(doc) {
  const sp = spaces();
  const ps = panes();
  const out = {};
  for (const s of doc.spaces ?? []) {
    if (!s || !s.id) continue;
    const live = sp.find((x) => x.id === s.id);
    out[s.id] = {
      name: live?.name || s.name || "",
      named: live?.named ?? false,
      folder: live?.folder || s.folder || null,
      machine: live?.machine ?? null,
      tabs: (s.tabs ?? []).map((t) => {
        const lt = live?.tabs?.find((x) => x.id === t.id);
        return { name: t.name, named: lt?.named ?? false, active: lt?.active ?? false, root: copyRoot(t.root, ps) };
      }),
    };
  }
  return out;
}

// The store's only constructor, so the record shape lives in one place.
// `machine` stays null: only this machine's spaces are saved.
function record(snap, { id, auto, live, icon }) {
  const now = Date.now();
  return {
    id: id ?? "w" + now.toString(36) + Math.random().toString(36).slice(2, 5),
    name: snap.name,
    named: snap.named,
    folder: snap.folder,
    machine: null,
    auto,
    saved_at: now,
    live,
    icon: icon ?? null,
    tabs: snap.tabs,
  };
}

// Save a live space as an explicit workspace. A record with the same folder and
// name is refreshed in place, so saving twice never appends.
export async function saveSpace(spaceId) {
  const doc = await readDoc();
  if (!doc) return { error: "docs.json unavailable" };
  const snap = snapshotDoc(doc)[spaceId];
  if (!snap) return { error: "space not in docs.json" };
  if (snap.machine != null) return { error: "remote spaces cannot be saved here" };
  const { records } = list();
  // Prefer the record already attached to this live space: a renamed space
  // would otherwise fork a second record for the same space.
  const attached = records.findIndex((r) => !r.auto && r.live === spaceId);
  const at = attached >= 0 ? attached : records.findIndex((r) => !r.auto && r.folder === snap.folder && r.name === snap.name);
  const rec = record(snap, { id: records[at]?.id, auto: false, live: spaceId, icon: records[at]?.icon ?? null });
  writeList({ v: 1, records: at < 0 ? [...records, rec] : records.map((r, i) => (i === at ? rec : r)) });
  return { id: rec.id };
}

// A workspace saved while its space was unnamed kept the doc's empty name, and the folder the
// space was made in rather than where it is now. A record still attached to a live space can be
// filled in from that space, once — written only when something actually differs, and only while
// the space is here to ask.
export function adoptNames() {
  const byId = new Map(spaces().map((s) => [s.id, s]));
  const records = list().records;
  let changed = false;
  const next = records.map((r) => {
    const live = r.live != null ? byId.get(r.live) : null;
    if (!live) return r;
    const name = r.name || live.name || "";
    const folder = live.folder || r.folder;
    if (name === r.name && folder === r.folder) return r;
    changed = true;
    return { ...r, name, folder };
  });
  if (changed) writeList({ v: 1, records: next });
}

// Keep spaces that vanished as automatic workspaces, newest first, at most
// AUTO_CAP of them; explicit saves are never pruned.
const AUTO_CAP = 20;

export function saveAuto(spaceSnapshots) {
  const snaps = spaceSnapshots.filter((s) => s && s.machine == null);
  if (!snaps.length) return;
  const records = [...list().records, ...snaps.map((snap) => record(snap, { auto: true, live: null }))];
  const autos = records.filter((r) => r.auto).sort((a, b) => b.saved_at - a.saved_at);
  const drop = new Set(autos.slice(AUTO_CAP).map((r) => r.id));
  writeList({ v: 1, records: drop.size ? records.filter((r) => !drop.has(r.id)) : records });
}

// Forget one saved workspace.
export function dropRecord(id) {
  writeList({ v: 1, records: list().records.filter((r) => r.id !== id) });
}

// A container with one child is that child.
const unwrap = (n) =>
  n && n.type !== "block" && (n.children?.length ?? 0) === 1 ? unwrap(n.children[0]) : n;

// A node's children, with same-type nesting flattened: row[row[a,b],c] -> [a,b,c].
const kids = (n) =>
  (n.children ?? []).flatMap((c) => (c.type === n.type && c.children ? kids(c) : [c]));

// Every leaf, in document order, and the pane ids of the first and last.
const leaves = (n) => (n?.type === "block" ? [n] : (n?.children ?? []).flatMap(leaves));
const firstLeaf = (n) => leaves(n)[0];
const lastLeafPane = (n) => leaves(n).at(-1).id;

// One step: which leaf to add next, beside which pane, in which direction.
// null means the two trees already have the same shape.
export function nextAdd(target, live) {
  const walk = (t, l) => {
    t = unwrap(t);
    l = unwrap(l);
    if (!t || !l) return null;
    // The live side is still one pane: split it toward the target's second
    // child. Fresh spaces start here, so this is the first step of every
    // multi-pane restore.
    if (l.type === "block" && t.type !== "block") {
      const tk = kids(t);
      if (tk.length < 2) return null;
      return {
        direction: t.type === "row" ? "right" : "down",
        anchor: l.id,
        leaf: firstLeaf(tk[1]),
      };
    }
    if (t.type === "block" || l.type === "block" || t.type !== l.type) return null;
    const tk = kids(t);
    const lk = kids(l);
    if (lk.length < tk.length) {
      return {
        direction: t.type === "row" ? "right" : "down",
        anchor: lastLeafPane(lk[lk.length - 1]),
        leaf: firstLeaf(tk[lk.length]),
      };
    }
    for (let i = 0; i < tk.length; i++) {
      if (tk[i].type === "block") continue;
      const deeper = walk(tk[i], lk[i]);
      if (deeper) return deeper;
    }
    return null;
  };
  return walk(unwrap(target), unwrap(live));
}

// The folder a restored space (and each of its tabs) starts in.
const startFolder = (rec) => (rec.tabs ?? []).map((t) => firstLeaf(t.root)).find((l) => l?.cwd)?.cwd ?? rec.folder;

// One restore at a time, shared by every copy of the mod (module scope). A copy can be torn
// down mid-restore without running its `finally`, so a claim older than this is ignored.
const OPEN_STALE = 120000;
let opening = null; // { name, at }

// Waits until probe() returns something truthy; issues no commands itself.
async function until(cx, probe, tries = 40, ms = 150) {
  for (let i = 0; i < tries; i++) {
    const v = probe();
    if (v) return v;
    await park(cx, ms);
  }
  return null;
}

export function openWorkspace(rec, cx) {
  if (rec.live && spaces().some((s) => s.id === rec.live)) {
    run("space.select", { id: rec.live });
    return;
  }
  if (opening && Date.now() - opening.at < OPEN_STALE) {
    notify({ title: "Already opening a workspace", body: opening.name, level: "warning" });
    return;
  }
  opening = { name: rec.name, at: Date.now() };
  const before = new Set(spaces().map((s) => s.id));
  run("space.new", { name: rec.name, folder: startFolder(rec) });
  // cx.spawn's context stays valid for this whole task, across awaits.
  cx.spawn(async (cx) => {
    try {
      await build(cx, rec, before);
    } catch (e) {
      notify({ title: "Could not open workspace", body: `${rec.name}: ${e?.message ?? e}`, level: "error" });
    } finally {
      opening = null;
    }
  });
}

async function build(cx, rec, before) {
  const made = await until(cx, () => spaces().find((s) => !before.has(s.id)));
  if (!made) throw new Error("the space never appeared");
  const spaceId = made.id;

  for (let i = 0; i < rec.tabs.length; i++) {
    const want = rec.tabs[i];
    const find = () => spaces().find((s) => s.id === spaceId)?.tabs[i];
    let tab = find();
    if (!tab) {
      // Tab 1 arrives with the space; the rest are created here. Built without the keyboard: a new
      // tab would otherwise take the focus and flash the window through the restore. Everything
      // after this targets panes by id, and the tab.select below sets the recorded active tab.
      run("tab.new", { name: want.named ? want.name : undefined, space: spaceId, folder: startFolder({ tabs: [want] }), focus: false });
      tab = await until(cx, find);
      if (!tab) throw new Error(`tab ${i + 1} never appeared`);
    } else if (want.named && tab.name !== want.name) {
      run("tab.rename", { id: tab.id, name: want.name });
    }
    await buildTree(cx, rec, spaceId, i, want.root);
  }

  const activeIndex = rec.tabs.findIndex((t) => t.active);
  const tabs = spaces().find((s) => s.id === spaceId)?.tabs ?? [];
  if (activeIndex >= 0 && tabs[activeIndex]) run("tab.select", { id: tabs[activeIndex].id });
  run("space.select", { id: spaceId });
  writeList({ v: 1, records: list().records.map((r) => (r.id === rec.id ? { ...r, live: spaceId } : r)) });
  notify({ title: "Opened workspace", body: rec.name, level: "success" });
}

// Act, re-read the live tree, compare, act again, until nextAdd() returns null.
async function buildTree(cx, rec, spaceId, tabIndex, root) {
  for (let guard = 0; guard < 60; guard++) {
    const doc = await readDoc();
    const liveRoot = doc?.spaces?.find((s) => s.id === spaceId)?.tabs?.[tabIndex]?.root;
    if (!liveRoot) throw new Error("the tab's tree is unreadable");
    const step = nextAdd(root, liveRoot);
    if (!step) return;
    if (step.leaf.content?.mod) {
      run("pane.split", { direction: step.direction, pane: step.anchor, mod: step.leaf.content.mod, props: step.leaf.content.props });
    } else {
      // terminal.open's place is relative to the FOCUSED pane, so focus first
      // and let it land before opening.
      run("pane.focus", { pane: step.anchor });
      await park(cx, 120);
      run("terminal.open", { folder: step.leaf.cwd ?? rec.folder, place: step.direction });
    }
    await park(cx, 200);
  }
  throw new Error("the tree did not converge");
}
