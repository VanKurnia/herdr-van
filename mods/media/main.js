// Now playing, for the bottom of the sidebar: cover art, title and artist, over
// a small live spectrum.
//
// The WinRT and loopback-audio work lives in helper.py, started once as a hidden
// background process; this mod only reads what it publishes. Each file has one
// writer, because herdr's file write is a read-modify-write that needs the
// content it expects to find:
//   helper -> state.json, levels.json, tick, cover-*.png
//   mod    -> beat, whose staleness tells the helper the window is gone; cmd, a transport click
// close() kills the helper; a window that died without closing is caught by the
// beat going stale.
//
// This file is the view: the file protocol is state.js, the process lifecycle is
// helper.js, the row's pixels are ui.js.

import { View } from "gpui-kit";
import { appHome, checking, layout, nextCommand, props, setShared, settings, theme, watchFolder, window, writeTextFile } from "herdr";
import { readText, writeFile } from "./state.js";
import { backoffMs, startHelper, stopHelper } from "./helper.js";
import { row, bandOf, artShape, HEAD_PAD } from "./ui.js";
import { Sky } from "./sky.js";

const COMPACT_PX = 160; // below this the row stops drawing the bars; the header and art still draw
const REST_GAIN = 0.5; // the art's weight with no voice to follow: half way between floor and full
const LEVELS_MS = 40; // the row's clock: it re-reads the level stream and advances the sky. 40 ms is
// 25 Hz against a helper that publishes at 21.5, so a tick rarely has nothing new; the read is deduped
// by body, so one that does costs a file read and no repaint. The bars used to be read only on the
// folder watch, which coalesces at ~155 ms: that drew the spectrum at 6.4 Hz, and every frame the
// sparks asked for was spent over bars that had not changed.
const READ_TIMEOUT_MS = 1000; // a level read that never settles must not lock the bars out
const FRAME_MS = 90; // the smallest gap between two repaints of this row: 11 Hz. One repaint of the
// window measured ~35 ms here with a busy terminal beside the row, so the rate IS the cost: 25 Hz drew
// 97 % of a core, 16.7 Hz ~55 %, this ~45 %. The data arrives at 21.5 Hz with ten dot heights to show
// it, so a frame past this rate is a redraw that differs by less than one row. Raise it if the sparks
// look stepped; lower it if the window matters more than they do.
const BEAT_MS = 10000;
const TICK_STALE_S = 15; // the helper ticks every second
const LAUNCH_GRACE_MS = 10000; // a fresh helper needs a few seconds to import winrt and tick
const STALE_RETRIES = 2; // relaunches before a helper that is up but wedged is reported
const OFFLINE_AFTER = 2; // failed launches before the row says why it is empty
const PROTOCOL_V = 1; // the state.json shape this mod reads; mirrors store.py's PROTOCOL_V
const AUDIO_WHY = "audio: "; // marks a reason the audio thread published, so a launcher's is never mistaken for one
// The helper writes levels.json at most every 30 ms (one write per two analyses, ~21.5 Hz): the clock
// reads it, the watch only makes a write land a tick sooner, so a tick whose body is unchanged reads
// nothing and paints nothing.
// levels.json is the stream; tick, beat, cmd and helper.lock are pulses nothing here acts on.
const STATE_FILES = /^(state\.json|cover-[0-9a-f-]+\.png)$/;
const LEVELS_FILE = /^levels\.json$/;

// What launch.ps1 answers when it cannot start the helper. Anything else is a real error to quote.
const REASON = {
  "no-python": "python is not installed",
  "no-deps": "module deps missing",
  "helper not responding": "helper not responding",
};
const PIP =
  'python -m pip install --target "%USERPROFILE%\\.config\\herdr-app\\mods\\media\\vendor" winrt-runtime winrt-Windows.Media.Control winrt-Windows.Storage.Streams winrt-Windows.Foundation winrt-Windows.Storage soundcard numpy Pillow';

// herdr's layout() is an untyped tree: find this copy's own block, by the id the
// layout passes in props, so it can tell when it has been hidden.
function findNode(node, id) {
  if (!node) return null;
  if (node.id === id) return node;
  for (const child of node.children ?? []) {
    const hit = findNode(child, id);
    if (hit) return hit;
  }
  return null;
}

// The row's clock: the sample the player gave, plus what has passed since it was read, because a
// player's own position can lag or freeze. Zero means the player reports no position at all.
const elapsedPos = (base, sinceMs) => (base > 0 ? base + Math.max(0, sinceMs) / 1000 : 0);

export default class Media extends View {
  init(_props, cx) {
    this.body = null; // last state.json body, to skip identical reads
    this.state = null;
    // When the body just read was sampled: the player's own position can lag or freeze, so the row
    // counts from here between two bodies.
    this.posAt = 0;
    // The clock a track with no reported timeline falls back on.
    this.clockKey = null;
    this.clockAt = 0;
    this.levelsBody = null;
    this.levels = [];
    this.voice = 0.5; // the helper's read of whether a singer owns the mix, 0..1
    this.gain = REST_GAIN; // the art's breath: 0 at its floor, 1 fully opaque, REST_GAIN at rest
    this.gainAt = 0; // when `gain` last moved, so the attack and release are time-based
    this.base = null; // the voice level this passage has been at, for the swell to be relative to
    this.breathKey = null; // the track the breath belongs to: a new one starts from rest
    this.width = 268; // logical px, until the row reports its own size
    this.height = 268;
    this.pid = null;
    this.expected = { beat: null, cmd: null }; // last body written for each file the mod owns
    this.writing = {}; // one write in flight per file: two clicks must not race on one expectation
    this.staleRetries = 0; // launches since the helper last proved it was alive
    this.staleReported = false; // the current stale episode has been explained
    this.launchedAt = 0;
    this.launchFailures = 0;
    this.why = null; // why the helper is not answering: a launcher reason, or no answer at all
    this.parked = false;
    this.nowBody = null; // the transport body last published for the footer
    this.headW = 0; // the header row, in window px: what the label's box is cut from
    this.textW = 0; // the label unclipped, which is what says how far it has to travel
    // Every redraw this row asks for on its own goes through one gate: the host repaints the whole
    // window per notify, and a second one asked for while the first is still drawing is cancelled and
    // reported ("this view cannot be rendered … interrupted"). So a tick notifies only when the picture
    // it would draw differs from the last one asked for, and never more often than FRAME_MS. Event
    // paths that add their own notify (a state read, a hover, a resize, the footer's shared clock) are
    // outside it and can still land inside a frame.
    this.drawnSig = null;
    this.notifiedAt = 0;
    // A level read in flight: the clock asks for one every tick, and they must not queue.
    this.readingLevels = false;
    this.readingSince = 0;
    // Whether the sky has been settled for the current inactive stretch (pause, stop, folded rail).
    this.settled = false;
    // What moves above the columns — sparks, peak caps, landings — has to outlive a render, so it
    // lives here rather than in ui.js.
    this.sky = new Sky();
    if (checking()) return;
    this.parked = this.hidden();
    if (!this.parked) this.spawnHelper(cx);
    this.read(cx); // a reload starts on an empty payload; a settled track writes nothing
    cx.timer.every(5000, (cx) => this.alive(cx));
    // The sidebar footer draws the transport, and it cannot read this mod's payload: the few numbers it
    // needs are published here, once a second, and only when they change.
    cx.timer.every(1000, () => this.publishNow());
    // "prev" | "toggle" | "next", from the footer's buttons.
    cx.spawn(async (cx) => {
      for (;;) {
        const name = await nextCommand();
        if (name === "prev" || name === "toggle" || name === "next") this.send(name, cx);
      }
    });
    // One clock for the row: this tick re-reads the level stream and advances the sky. It reads the
    // file itself because the folder watch coalesces at ~155 ms: reading only on the write drew the
    // spectrum at ~6.4 Hz while the helper published at 21.5, so the bars — the largest thing on
    // screen — moved at a third of the rate of the sparks over them. The read is deduped by body, so a tick
    // with nothing new costs one file read and no repaint, and the repaint it does ask for is the one the
    // sparks were already paying for.
    cx.timer.every(LEVELS_MS, (cx) => {
      if (!this.presenting()) return;
      this.readLevels(cx);
      // Ages the caps, the flashes, the sparks and the swell. What it reports is not consulted: the
      // gate below decides from the drawn signature, which is the same question asked precisely.
      this.sky.frame();
      this.requestFrame(cx);
    });
    cx.timer.every(BEAT_MS, (cx) => this.beat(cx));
    // Parking follows the layout, and a hidden copy keeps its timers: this tick is what
    // starts the helper again once the row is shown. A playing track also needs a redraw a
    // second for the clock, which no file event provides.
    cx.timer.every(1000, (cx) => {
      this.syncParked(cx);
      // The footer's transport was the last thing this row drew on a timer; it reads `shared("media.now")`
      // now, so nothing here needs a redraw for the clock.
    });
    // state.json, the cover and a new levels.json are the reasons to re-read something: tick, beat,
    // cmd and helper.lock arrive in the same batches. Watch paths are absolute with a `\\?\` prefix,
    // so compare basenames only. The watch is a prompt, not the cadence: it coalesces at ~155 ms, so
    // the levels are re-read on the clock above and this only makes a write land a tick sooner.
    cx.spawn(async (cx) => {
      const dir = `${appHome()}/data/media`;
      const base = (p) => p.split(/[\\/]/).pop();
      for (;;) {
        const changed = await watchFolder(dir);
        if (this.parked) continue; // parked: the watch still runs, nothing is read
        const names = changed.map(base);
        if (names.some((n) => STATE_FILES.test(n))) this.read(cx);
        if (names.some((n) => LEVELS_FILE.test(n))) this.readLevels(cx);
      }
    });
  }

  hidden() {
    const id = props()?.block;
    return Boolean(id && findNode(layout(), id)?.hidden);
  }

  // A hidden block keeps its copy, and its timers, alive, so being off is not
  // free: park the helper while the row is hidden and start it again after.
  syncParked(cx) {
    const hidden = this.hidden();
    if (hidden !== this.parked) {
      this.parked = hidden;
      if (hidden) {
        const pid = this.pid;
        this.pid = null;
        cx.spawn(() => stopHelper(pid));
      } else {
        this.launchedAt = 0; // this was a deliberate stop, not a failed launch
        this.spawnHelper(cx);
        this.read(cx); // nothing changed on disk while parked, so no watch event will
      }
    }
  }

  // The two files the mod owns: a heartbeat, and the transport clicks. writeTextFile needs the body
  // it expects to find, so each file is adopted first and dropped when a write loses that race, and
  // writes to one file are serialised: two clicks inside one round-trip would otherwise both read
  // the same expectation, and the loser's click would vanish.
  writeOwned(name, body, cx) {
    const run = async () => {
      if (this.expected[name] === null) this.expected[name] = await readText(name);
      try {
        await writeFile(name, body, this.expected[name]);
        this.expected[name] = body;
      } catch {
        this.expected[name] = null;
      }
    };
    const queued = (this.writing[name] ?? Promise.resolve()).then(run);
    this.writing[name] = queued;
    cx.spawn(() => queued);
  }

  // The bars, and with them the capture, are only worth paying for while the row is wide enough to
  // draw them, so the beat carries that answer and the helper stops draining the loopback for a
  // panel nobody can see.
  // The art is drawn as a square as big as the taller of the band's width and the row's height, in
  // window px. Publishing that number is what lets the helper encode the cover at the size it is
  // actually drawn, so it is sharp at any sidebar width and zoom without shipping a full image.
  wantsArt(px, cut, shape_span, cx) {
    const want = Math.max(64, Math.min(512, Math.round(px / 8) * 8));
    // The only writer of this file, so a value that has not changed still has to go out once: a
    // deleted art.json would otherwise leave the helper on its defaults for the rest of the session.
    const share = Math.round(Math.max(0, Math.min(0.5, cut || 0)) * 1000) / 1000;
    const span = Math.round(Math.max(0.05, Math.min(1, shape_span || 1)) * 1000) / 1000;
    if (want === this.artPx && share === this.artCut && span === this.artSpan && this.artPublished) return;
    this.artPx = want;
    this.artCut = share;
    this.artSpan = span;
    this.artPublished = true;
    if (this.parked || checking()) return;
    cx.spawn(async () => {
      await writeTextFile(`${appHome()}/data/media/art.json`, JSON.stringify({ px: want, cut: share, span }));
    });
  }

  wantsBars() {
    return !this.parked && this.width >= COMPACT_PX;
  }

  beat(cx) {
    if (this.parked) return;
    this.writeOwned("beat", `${Math.floor(Date.now() / 1000)} ${this.wantsBars() ? 1 : 0}`, cx);
  }

  // A click goes to the helper, the only process that can talk to the player: it applies the click
  // and republishes state, so the row shows the player's answer rather than an assumption.
  send(action, cx) {
    if (this.parked) return;
    this.writeOwned("cmd", JSON.stringify({ n: Date.now(), do: action }), cx);
  }

  spawnHelper(cx) {
    if (Date.now() - this.launchedAt < backoffMs(this.launchFailures)) return false;
    this.launchedAt = Date.now();
    this.beat(cx); // freshen the beat first: a stale one makes the helper exit at once
    cx.spawn(async (cx) => {
      const { pid, why } = await startHelper();
      if (pid === null) {
        this.why = why; // kept for the row: "no-python", "no-deps", or a launcher's error
        this.launchFailures += 1;
        console.log("media: helper did not start:", why);
      } else {
        this.pid = pid;
        this.launchFailures = 0; // a launch that worked clears the offline row and the backoff
        // A launcher's reason is history once it starts, but a wedged helper's verdict is not:
        // this launch may have found that same wedged process still running. Neither is the audio
        // thread's: only a payload that stops carrying it clears that one.
        if (this.why !== "helper not responding" && !this.why?.startsWith(AUDIO_WHY)) this.why = null;
      }
      cx.notify(); // the row says why it is empty, so it follows either outcome
    });
    return true;
  }

  read(cx) {
    if (this.parked) return;
    cx.spawn(async (cx) => {
      const body = await readText("state.json");
      if (body === this.body) return;
      this.body = body;
      try {
        this.state = JSON.parse(body);
      } catch {
        this.state = null;
      }
      this.posAt = Date.now();
      // The audio thread reports its failure inside the same body, because it cannot write one of
      // its own without blanking the track fields. A launcher's reason is left alone: only a reason
      // this read set is cleared by its absence.
      const audio = typeof this.state?.audio === "string" && this.state.audio;
      if (audio) this.why = AUDIO_WHY + audio;
      else if (this.why?.startsWith(AUDIO_WHY)) this.why = null;
      // A player that reports no timeline (streams often do: pos 0, dur 0) still needs a clock, so
      // the row counts from the moment this track first appeared. A player that does report one
      // keeps its own position, corrected for the lag since this body was read.
      const key = `${this.state?.title ?? ""}\u0000${this.state?.artist ?? ""}`;
      if (key !== this.clockKey) {
        this.clockKey = key;
        this.clockAt = this.posAt;
      }
      cx.notify();
    });
  }

  // The tick only has to prove the helper is alive inside TICK_STALE_S, so it gets a timer of its
  // own instead of riding along with every state read. A helper that stays stale through
  // STALE_RETRIES launches is up but wedged on a player call: worth saying once, but the launches
  // continue at the backoff's pace, because missing dependencies can arrive after the panel did.
  alive(cx) {
    if (this.parked) return;
    cx.spawn(async (cx) => {
      const tick = await readText("tick");
      if (Math.floor(Date.now() / 1000) - Number(tick) <= TICK_STALE_S) {
        // It answered: the episode is over, and a verdict from it is history. A launcher's own
        // reason stays until the next launch replaces it.
        this.staleRetries = 0;
        this.staleReported = false;
        if (this.why === "helper not responding") this.why = null;
        return;
      }
      // A helper launched a moment ago is still importing winrt and has not ticked yet. Only
      // launches that actually happened count, so a suppressed launch cannot burn the retries.
      if (Date.now() - this.launchedAt < LAUNCH_GRACE_MS) return;
      if (this.staleRetries < STALE_RETRIES) {
        if (this.spawnHelper(cx)) this.staleRetries += 1;
        return;
      }
      // A process that stopped ticking while it lives is either wedged on a player call or
      // running with its heartbeat thread gone. Either way it still holds the home's lock, so a
      // replacement cannot start until it is killed: relaunching finds it and reports its pid.
      if (!this.staleReported) {
        this.staleReported = true;
        if (this.launchFailures === 0) this.why = "helper not responding";
        cx.notify();
        await stopHelper(this.pid);
        this.pid = null;
      }
      this.spawnHelper(cx);
    });
  }

  // The band the skyline draws in, in px: the same numbers ui.js lays its own box out from.
  geom() {
    return bandOf(this.width, this.height);
  }

  // Whether the app's window is on screen at all: a hidden copy keeps its timers, and a redraw of a
  // minimized window costs what a visible one does. `window()` is null where there is no window.
  presenting() {
    return window()?.visible !== false;
  }

  // Bars only move while a track plays, and only when the bars are on screen: a folded
  // sidebar (< 160 px) does not draw them at all. Called by the frame clock and by a watch event,
  // whichever comes first: the watch alone drew the bars at its ~155 ms coalescing.
  readLevels(cx) {
    if (!this.active()) {
      // Nothing is being read, so the sky is told so once: a pause, a stop or a folded rail settles
      // the bars to their baseline instead of leaving the last chorus standing with caps sinking onto
      // it. A settle is a transition, not a state — repeating it 25 times a second would re-allocate
      // the sky's arrays for a result identical to the last one.
      if (!this.settled) {
        this.settleSky();
        this.settled = true;
        // Collapsing a chorus to the baseline is a big visible change: the settled picture becomes the
        // baseline every later frame is compared against, and the gate draws it.
        this.drawnSig = null;
      }
      const was = this.gain;
      this.breathe();
      // The art's weight converges for about a second after a pause, so this branch used to repaint at
      // the clock's full rate for a change of a few 1/255 of opacity. The gate decides: no pixel, no
      // frame — and never a notify on top of a render that is still running.
      this.requestFrame(cx);
      return;
    }
    this.settled = false;
    // The clock calls this on every tick, so a read still in flight is never queued behind itself —
    // but a read that never settles must not lock the bars out for the session, so the guard expires.
    if (this.readingLevels && Date.now() - this.readingSince < READ_TIMEOUT_MS) return;
    this.readingLevels = true;
    this.readingSince = Date.now();
    cx.spawn(async (cx) => {
      try {
        const body = await readText("levels.json");
        if (body === this.levelsBody) return;
        this.levelsBody = body;
        try {
          const payload = JSON.parse(body);
          this.levels = payload.l ?? [];
          this.voice = typeof payload.v === "number" ? payload.v : 0.5;
        } catch {
          // Keep the last good reading rather than blanking the skyline: a parse that fails is this
          // reader's problem, not the absence of sound.
        }
        // Every new reading is also where a hit is heard and thrown.
        this.sky.read(this.levels, Boolean(this.state?.playing), {
          ...this.geom(),
          t: theme(),
          // The track's own identity, the one the clock uses. `session` is a boolean, so keying on it
          // made the per-track reset fire once in the app's life.
          key: this.clockKey ?? null,
        });
        this.breathe();
        // The frame itself is asked for by the clock above, through the one gate: a reading that made
        // this tick's picture different is drawn then, and a reading that changed nothing asks for
        // nothing.
      } finally {
        this.readingLevels = false;
      }
    });
  }

  // The sky with nothing playing: one dot per column, no caps, no sparks, no swell. Told rather than
  // inferred, because no reading arrives while the row is inactive. It also re-measures the columns,
  // so a resize during a pause is picked up instead of keeping the old count and offset.
  settleSky() {
    const n = Math.max(2, this.levels?.length || 28);
    this.sky.read(new Array(n).fill(0), false, {
      ...this.geom(),
      t: theme(),
      key: this.clockKey ?? null,
    });
    // The settled picture is what the next tick must compare against, so the seed is cleared rather
    // than stored: the gate recomputes it from the sky the settle just produced.
    this.drawnSig = null;
  }

  // Ask for a repaint if — and only if — it would change a pixel, and never twice inside one frame.
  // This is the frame budget of the row's own clock in one place: the bars, the caps, the flashes, the
  // sparks, the art's weight, whether the track plays and whether the helper answers. A tick that
  // changes none of them costs a string compare and nothing else.
  requestFrame(cx) {
    // Nobody is looking: a redraw of a minimized window costs what a visible one does. The watch can
    // reach this while minimized, so the check belongs here and not only at the clock.
    if (!this.presenting()) return;
    const sig = this.drawn();
    if (sig === this.drawnSig) return;
    const now = Date.now();
    if (now - this.notifiedAt < FRAME_MS) return;
    this.drawnSig = sig;
    this.notifiedAt = now;
    cx.notify();
  }

  // Everything the row draws, in the units it draws in: the geometry, the dot counts, each cap's row,
  // the flashes, every spark's rounded position and state, the art's opacity, whether the track plays,
  // and whether the helper still answers (that last one dims the whole band).
  drawn() {
    const sky = this.sky;
    const now = Date.now();
    let sparks = "";
    for (const s of sky.sparks ?? []) {
      if (!s.state || s.state === "idle" || now < (s.startAt ?? 0)) continue;
      const p = sky.pos(s, now);
      // The state as well as the position: a spark that lands stops moving, and its retirement is a
      // change of state that still has to be painted out.
      sparks += `${s.k}:${Math.round(p.x)},${Math.round(p.y)},${s.state};`;
    }
    return [
      // The geometry too: a resize moves the columns without changing any dot count, and a signature
      // that missed it would leave the skyline off-centre until the next reading.
      sky.cols ?? 0,
      Math.round(sky.offX ?? 0),
      sky.rows ?? 0,
      Math.round(this.geom().barH),
      (sky.used ?? []).join(","),
      (sky.caps ?? []).map((c) => Math.round(c)).join(","),
      // The flash and the art's opacity in 1/32 steps, not 1/255. They are the two things that move on
      // every tick while they fade, and at 1/255 the gate could never rest: a 32-step ramp is a smooth
      // fade to the eye and lets a tick that moved nothing visible cost nothing.
      (sky.flash ?? []).map((f) => Math.round(f * 32)).join(","),
      sparks,
      Math.round(this.gain * 32),
      this.state?.playing ? 1 : 0,
      this.launchFailures >= OFFLINE_AFTER || this.staleRetries >= STALE_RETRIES ? 1 : 0,
    ].join("|");
  }

  // Whether the row has sound to draw: playing, on screen, wide enough for the bars, and with a helper
  // that still answers. An offline helper with a player that still reports "playing" left the last
  // chorus on screen for ever, dimmed and breathing, under a row that said offline.
  active() {
    return (
      !this.parked &&
      this.presenting() &&
      Boolean(this.state?.playing) &&
      this.width >= COMPACT_PX &&
      this.launchFailures < OFFLINE_AFTER &&
      this.staleRetries < STALE_RETRIES
    );
  }

  // The artwork breathes with the voice: an envelope follower over the helper's voice score, fast to
  // rise and slow to fall — how a game drives a light from an audio level without it strobing with
  // every syllable. Leaves the art's weight in `this.gain`, 0 at its floor and 1 fully opaque.
  breathe() {
    const now = Date.now();
    const dt = Math.min(250, Math.max(0, now - this.gainAt));
    this.gainAt = now;
    // A new track is a new breath: keep the old passage's baseline and the first few seconds of the
    // next song would be spent chasing a level it never had.
    const key = this.clockKey ?? null;
    if (key !== this.breathKey) {
      this.breathKey = key;
      this.base = null;
    }
    // Held still: nothing playing, folded to the rail, no window. The art settles to its rest weight
    // rather than freezing wherever the last chorus left it.
    if (!this.active()) {
      this.base = null;
      this.gain += (REST_GAIN - this.gain) * Math.min(1, dt / 600);
      return;
    }
    // The helper's voice score, not the vocal band: a guitar solo in the same octaves must not breathe
    // the art as if it were singing.
    const heard = this.voice;
    // Relative to how loud the voice has been in this passage, not to an absolute number: only a swell
    // above its own baseline should move the art. A ~3 s average, so it follows a passage, not a word.
    if (this.base === null) this.base = heard;
    else this.base += (heard - this.base) * Math.min(1, dt / 3000);
    const swell = (heard - this.base) / Math.max(0.06, this.base * 0.4);
    const target = Math.max(0, Math.min(1, REST_GAIN + swell * REST_GAIN));
    // Fast to rise, slow to fall: the asymmetry is what reads as breathing rather than flicker.
    const step = Math.min(1, dt / (target > this.gain ? 90 : 700));
    this.gain += (target - this.gain) * step;
  }

  // Where the track is now: the player's own position, corrected by the time since it was sampled, or
  // the time since it appeared when the player reports no position at all (streams often send zero).
  position() {
    const reported = Number(this.state?.pos) || 0;
    if (reported > 0) return elapsedPos(reported, this.state?.playing ? Date.now() - this.posAt : 0);
    return this.state?.playing && this.clockAt ? (Date.now() - this.clockAt) / 1000 : 0;
  }

  // What the footer's transport draws, in the one place both mods can read. Buttons the helper would
  // ignore are worse than none, so an outdated payload publishes itself as idle.
  publishNow() {
    const now = {
      session: Boolean(this.state?.session),
      playing: Boolean(this.state?.playing),
      stale: Boolean(this.state) && this.state.v !== PROTOCOL_V,
      pos: Math.round(this.position()),
      dur: Math.round(Number(this.state?.dur) || 0),
    };
    const body = JSON.stringify(now);
    if (body === this.nowBody) return;
    this.nowBody = body;
    setShared("media.now", now);
  }

  // A label too long for the header scrolls itself; one that fits sits still. The travel is the
  // measured overflow of the box the header actually offers, and the pass is slow enough to read.
  marquee() {
    const zoom = settings().zoom || 1;
    const box = Math.max(40, Math.round(this.headW / zoom) - HEAD_PAD);
    const travel = Math.max(0, Math.round(this.textW / zoom) - box);
    return { travel, box, period: Math.max(4000, Math.round(travel * 70)) };
  }

  // The header measurements, in window px; a size that has not changed costs nothing.
  measured(field, width, cx) {
    const next = Math.round(width);
    if (next === this[field]) return;
    this[field] = next;
    cx.notify();
  }

  render(_cx) {
    const t = theme();
    const session = Boolean(this.state?.session);
    const playing = Boolean(this.state?.playing);
    const offline = this.launchFailures >= OFFLINE_AFTER || this.staleRetries >= STALE_RETRIES;
    // A dead audio thread leaves a running helper that never reaches OFFLINE_AFTER: the reason is
    // the only thing that tells the flat row apart from a paused track.
    const audioWhy = this.why?.startsWith(AUDIO_WHY) ? this.why.slice(AUDIO_WHY.length) : "";
    // A helper that predates this field (or a future one) keeps running until it exits: it is a
    // separate process, so the on-disk code can be newer than the payload being served.
    const stale = Boolean(this.state) && this.state.v !== PROTOCOL_V;
    const title = offline
      ? "Media helper offline"
      : session
        ? this.state.title || "Untitled"
        : "Nothing playing";
    const subtitle = audioWhy
      ? audioWhy
      : offline
        ? REASON[this.why] ?? "helper could not start"
        : stale
          ? "helper outdated — restart it"
          : session
            ? this.state.artist || ""
            : "";
    // Only the dependency case has an action worth carrying; the other two are already sentences.
    const hint = offline && this.why === "no-deps" ? PIP : "";

    return row({
      t,
      offline,
      playing,
      title,
      subtitle,
      hint,
      cover: this.state?.cover,
      artGain: this.gain,
      levels: this.levels,
      hovered: this.hovered,
      marquee: this.marquee(),
      onText: (w, cx) => this.measured("textW", w, cx),
      onHeader: (w, cx) => this.measured("headW", w, cx),
      width: this.width,
      height: this.height,
      sky: this.sky,
      onHover: (on, cx) => {
        if (on === this.hovered) return;
        this.hovered = on;
        cx.notify();
      },
      onSize: (size, cx) => {
        // `on_size_change` counts window px; this row draws in logical px.
        const zoom = settings().zoom;
        const w = Math.round(size.width / zoom);
        const h = Math.round(size.height / zoom);
        if (w === Math.round(this.width) && h === Math.round(this.height)) return;
        const before = this.wantsBars();
        const shape = artShape(w, h);
        this.wantsArt(Math.round(shape.side * zoom), shape.cut, shape.span, cx);
        this.width = w;
        this.height = h;
        // A resize re-measures the sky — its column count, its offset and its row count depend on this
        // box — so the settle that runs while the row is inactive has to run again.
        this.settled = false;
        // A width change is the only moment the answer can flip, so the beat goes out at once
        // rather than up to a beat late.
        if (this.wantsBars() !== before) this.beat(cx);
        cx.notify();
      },
    });
  }

  async close(_cx) {
    const pid = this.pid;
    this.pid = null;
    await stopHelper(pid);
  }
}
