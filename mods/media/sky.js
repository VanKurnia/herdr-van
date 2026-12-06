// The skyline and what moves over it, after the afterhours layout's equaliser: a dot matrix whose
// columns follow the bands (low on the left, high on the right, in this mod's own tones), a dim cap
// that marks each column's recent peak and sinks, and dots thrown off the skyline when the music
// hits.
//
// The motion is computed here, frame by frame, rather than handed to `.transition()`: in this build
// a transition does not tween — an element given a new position appears there — so every position
// below is a function of the clock, and the row is redrawn only while something is in flight.
import { div, PathBuilder, Background } from "gpui-kit";
import { h_flex } from "gpui-base";
import { palette, blend } from "./ui.js";
import { makeAxis } from "./axis.js";

const DOT = 4; // px: even, so a mark's centre lands on a whole pixel and no column is half-lit
const GUTTER = 4; // half the row's 8 px gutter: `justify_between` adds its share beside each spacer
const PITCH_X = 6; // column pitch: even with DOT, so every mark covers whole pixels
const PITCH_Y = 5; // row pitch: ten rows in this band, so a bar has ten heights to move through
const BASE = 10; // the skyline stands this far above the band's bottom edge
const POOL = 14; // sparks in flight at once
const TAIL_MS = 55; // how far a spark's trail follows behind it
const LAND_MS = 150; // how long the dot that lands lingers before it goes
const CAP_SINK = 0.5; // px a peak cap falls per 80 ms
const LIFT = 1.0; // the exponent a level is raised by: linear, so a column's height is its level.
const SWELL = 0.22; // how much the beat swells the whole skyline
const ZONES = 8; // shared paths: the tips are gathered into this many colour zones
const BODY_ZONES = 24; // the columns' own colour steps: finer than the tips, so the ramp stays smooth

// The bands each voice listens to, its floor (our levels are 0..1), how much of a rise counts as a
// hit, how many sparks a hit throws and how far they rise. Our helper smooths each band before
// publishing it, so a hit is a modest rise over the usual level (about 10 %), not the 35 %
// afterhours can look for on raw levels.
const VOICES = [
  { key: "bass", from: 1, to: 7, floor: 0.35, ratio: 1.09, jump: 0.05, quiet: 300, count: 5, reach: 2 },
  { key: "mid", from: 10, to: 17, floor: 0.3, ratio: 1.05, jump: 0.03, quiet: 380, count: 3, reach: 3 },
  { key: "treble", from: 19, to: 26, floor: 0.2, ratio: 1.07, jump: 0.03, quiet: 380, count: 2, reach: 4 },
];

// A column's pixel height for a number of dots: the gaps between rows are real space, and they are
// what make the columns a matrix rather than a bar. An empty column comes out at -1, which is what
// keeps the dash phase intact: the body segment below runs to `baseline + (PITCH_Y - DOT)`, so its
// length is `h + 1`, a whole number of dash periods only for this value. Anything drawing from an
// empty column's top has to clamp it — see `spawn`.
const heightOf = (dots) => dots * PITCH_Y - (PITCH_Y - DOT);

// A hop slows into its apex and speeds up out of it, which is what draws an arc rather than a
// triangle.
const easeOut = (p) => 1 - (1 - p) * (1 - p);
const easeIn = (p) => p * p;
const clamp01 = (v) => Math.min(1, Math.max(0, v));
const pick = (list) => list[Math.floor(Math.random() * list.length)];

export class Sky {
  constructor() {
    this.cols = 0;
    this.rows = 0;
    this.offX = 0; // the band's left offset: every mark is placed from it
    this.colsWidth = 0; // the band's drawing width: the axis runs across it
    this.axis = null; // the helper's band geometry as this row's axis, or null without one
    this.geometryKey = null; // the edges the axis was built from, so an unchanged geometry is reused
    this.posOf = null; // per column: its band position on the axis, or null without one
    this.paletteKey = null; // what `palette` was built for: the theme and the band count
    this.palette = null;
    this.zoneKey = null; // what the zones' colours were built for
    this.zones = null;
    this.used = []; // dots per column, the one reading the columns, the caps and the sparks share
    this.caps = []; // px height of each column's recent peak
    this.flash = []; // per column: 1 just after a spark lands there, fading
    this.sparks = Array.from({ length: POOL }, (_, k) => ({ k, state: "idle" }));
    this.usual = {}; // each voice's recent level, so a hit reads as a rise rather than loudness
    this.quietAt = {}; // the earliest time each voice may throw again
    this.track = null; // the track the baselines belong to
    this.pulse = 0; // the beat swell, 1 on a hit and fading
    this.beat = 500; // the bass's own interval, folded in over a few hits
    this.lastBass = 0;
    this.lastFrame = 0;
  }

  // The axis the row draws on. Only a geometry that matches the bands the levels carry is trusted:
  // a count that disagrees would place bands at frequencies nobody measured, and a band drawn the
  // old way is better than a spectrum drawn at the wrong places. Without one the bands span the row
  // by index, exactly as the row drew them before the axis existed.
  setGeometry(hz, count) {
    const usable =
      Array.isArray(hz) &&
      count > 1 &&
      hz.length === count + 1 &&
      // A real geometry: finite, strictly ascending, and a positive first edge — the axis is a ratio of
      // the last edge to the first, so a first edge at or below zero has no log and would blank the
      // row while handing the drawing non-finite coordinates.
      hz[0] > 0 &&
      hz.every((v, i) => Number.isFinite(v) && (i === 0 || v > hz[i - 1]));
    if (usable) {
      // Rebuilt only when an edge actually changed: the axis' identity is what the colour cache hangs
      // off, so a new object every reading would rebuild the zones every reading.
      const key = hz.join("|");
      if (key !== this.geometryKey) {
        this.geometryKey = key;
        this.axis = makeAxis(hz);
      }
      return;
    }
    if (!this.axis || this.axis.bands !== count) {
      this.axis = null;
      this.geometryKey = null;
    }
  }

  // The palette depends only on the theme and the band count, but a build is 84 colour blends and the
  // row asks for one on every reading and another on every frame: build it when the theme changes.
  paletteFor(n, t) {
    const key = `${n}|${t.accent}|${t.background}`;
    if (this.paletteKey !== key) {
      this.paletteKey = key;
      this.palette = palette(n, t);
    }
    return this.palette;
  }

  // The fractional band position at a pixel, or null where nothing was measured.
  positionAt(x) {
    if (!this.axis) return null;
    const pos = this.axis.pos(this.axis.hzAt(x, this.colsWidth));
    return pos ? pos.i + pos.t : null;
  }

  // The body and tip colours, one per zone: the palette mixed between the two bands the zone's middle
  // column falls between, so the ramp follows the axis rather than the band index. A tip is lifted
  // toward the ramp's own top colour, never toward white: white has no hue, and blending into it
  // swings the hue at the dark end — a mauve dot at the left edge that drifts as the row is resized.
  // Everything here changes only with the theme, the width or the geometry, so it is built then and
  // reused on every frame the row is drawn.
  zoneColors(n, t, cols, width) {
    const key = `${n}|${cols}|${width}|${this.geometryKey ?? 0}|${t.accent}|${t.background}`;
    if (this.zoneKey === key) return this.zones;
    this.zoneKey = key;
    const tone = this.paletteFor(n, t);
    const lift = blend(t.accent, "#ffffff", 0.42);
    const tipTone = Array.from({ length: n }, (_, i) => blend(tone(i), lift, 0.3));
    // The palette steps by whole band, so a position between two bands mixes them.
    const mix = (at) => (p) => {
      const i = Math.min(n - 2, Math.max(0, Math.floor(p)));
      return blend(at(i), at(i + 1), Math.min(1, Math.max(0, p - i)));
    };
    const toneAt = mix((i) => tone(i));
    const tipAt = mix((i) => tipTone[i]);
    const posOfZone = (z, count) => {
      const mid = Math.round(((z + 0.5) / count) * (cols - 1));
      const pos = this.posOf ? this.posOf[Math.min(cols - 1, Math.max(0, mid))] : null;
      return pos ?? ((z + 0.5) / count) * (n - 1);
    };
    this.zones = {
      body: Array.from({ length: BODY_ZONES }, (_, z) => toneAt(posOfZone(z, BODY_ZONES))),
      tips: Array.from({ length: ZONES }, (_, z) => tipAt(posOfZone(z, ZONES))),
    };
    return this.zones;
  }

  // How many dots each column stands for. One reading feeds everything: the columns draw from it,
  // the caps sink to it and the sparks leave from its top.
  measure(levels, { width, barH }, live) {
    const n = levels.length;
    const cols = Math.max(8, Math.floor(width / PITCH_X));
    const rows = Math.max(2, Math.min(12, Math.floor((barH - BASE - PITCH_Y - 4) / PITCH_Y)));
    this.cols = cols;
    this.colsWidth = width;
    this.rows = rows;
    // A vertical resize lowers `rows`: caps measured at the old height would hang above the band for
    // the seconds they take to sink into it. Clamp them to the new top row.
    for (let c = 0; c < this.caps.length; c += 1) {
      this.caps[c] = Math.min(this.caps[c], heightOf(rows));
    }
    // The columns stand on a PITCH_X grid and the band is rarely a whole number of pitches wide: the
    // remainder is split between the two sides, so the skyline is centred. The columns and the sparks
    // read this one offset, so a spark still lands on its column.
    this.offX = Math.max(0, Math.floor((width - ((cols - 1) * PITCH_X + DOT)) / 2));
    // Where each band's centre sits on the axis, once per reading, and which column it belongs to. A
    // band can be narrower than the column pitch — several of the low-mid ones are, around 300-650 Hz —
    // so a column takes the band it falls in, raised by any louder band that belongs to it.
    const centreX = this.axis
      ? Array.from({ length: n }, (_, i) => this.axis.x(this.axis.centre(i), width))
      : null;
    // Every column's position, filled whether or not this reading is live: the zone colours read it on
    // paused frames too, and a hole there would leave them on the band index.
    this.posOf = this.axis
      ? Array.from({ length: cols }, (_, c) => this.positionAt(this.offX + c * PITCH_X + DOT / 2))
      : null;
    // Every band belongs to the column nearest its centre, so a band can never fall between columns:
    // at the grid's ends a centre sits just outside the drawn pitch, and a distance test would lose
    // that band entirely.
    const bandCol = this.axis
      ? Array.from({ length: n }, (_, i) =>
          Math.min(
            cols - 1,
            Math.max(0, Math.round((centreX[i] - this.offX - DOT / 2) / PITCH_X)),
          ),
        )
      : null;
    this.used = Array.from({ length: cols }, (_, c) => {
      if (!live) return 1;
      const x = this.offX + c * PITCH_X + DOT / 2;
      let level;
      if (!this.axis) {
        // No geometry: the bands span the row by index, as the row drew them before the axis.
        const p = (c / (cols - 1)) * (n - 1);
        const i = Math.floor(p);
        const a = levels[i] ?? 0;
        const b = levels[Math.min(n - 1, i + 1)] ?? a;
        level = a + (b - a) * (p - i);
      } else {
        const pos = this.posOf[c];
        if (pos === null) return 0; // nothing was measured at this frequency
        // The column stands for the band its own frequency falls in, raised by every louder band that
        // belongs to it (see `bandCol`), so a band narrower than the pitch still reaches its level.
        let peak = levels[Math.min(n - 1, Math.floor(pos))] ?? 0;
        for (let i = 0; i < n; i += 1) {
          const value = levels[i] ?? 0;
          if (value > peak && bandCol[i] === c) peak = value;
        }
        level = peak;
      }
      const swell = clamp01(level) ** LIFT * (1 + SWELL * this.pulse);
      // No floor of one dot: a column with nothing in it is a gap, and gaps are what make a skyline
      // read as a spectrum instead of a row of equal bars.
      return Math.round(clamp01(swell) * rows);
    });
  }

  // Called on every new level reading (about 21 Hz, on the row's clock): how tall the columns are,
  // where the caps are, and what to throw.
  read(levels, playing, { width, barH, t, key = null, hz = null }) {
    const live = playing && levels.length > 1;
    // The helper's band geometry becomes the row's axis, when it matches the bands in this reading.
    this.setGeometry(hz, levels.length);
    // A new track is measured from scratch: the voices' baselines are that song's, not the last one's.
    if (key !== this.track) {
      this.track = key;
      this.usual = {};
      this.quietAt = {};
    }
    this.measure(levels, { width, barH }, live);
    if (!live) {
      for (const s of this.sparks) s.state = "idle";
      this.caps = new Array(this.cols).fill(0);
      this.flash = new Array(this.cols).fill(0);
      // The voices' own baselines go too: kept across a pause, the first reading after it is measured
      // against a level from another song and throws a burst nothing played.
      this.usual = {};
      this.quietAt = {};
      return;
    }

    const now = Date.now();
    if (this.caps.length !== this.cols) {
      this.caps = new Array(this.cols).fill(0);
      this.flash = new Array(this.cols).fill(0);
    }
    for (let c = 0; c < this.cols; c++) {
      this.caps[c] = Math.max(heightOf(this.used[c]), this.caps[c]);
    }

    const n = levels.length;
    for (const voice of VOICES) {
      let sum = 0;
      for (let b = voice.from; b <= voice.to; b++) sum += levels[b] ?? 0;
      const value = sum / (voice.to - voice.from + 1);
      const usual = this.usual[voice.key] ?? value;
      this.usual[voice.key] = usual + (value - usual) * 0.12;
      if (this.quietAt[voice.key] > now) continue;
      // A hit is a rise over what this voice has been doing, by ratio or by a small absolute step:
      // loud steady passages throw nothing, and the ratio alone misses quiet voices in a dense mix.
      const risen = value >= usual * voice.ratio || value - usual >= voice.jump;
      if (value < voice.floor || !risen) continue;
      this.quietAt[voice.key] = now + voice.quiet;
      if (voice.key === "bass") {
        this.pulse = 1;
        if (this.lastBass && now - this.lastBass > 240 && now - this.lastBass < 1400) {
          this.beat = this.beat * 0.7 + (now - this.lastBass) * 0.3;
        }
        this.lastBass = now;
      }
      // The burst leaves together, spread over a few milliseconds so it reads as a splash rather
      // than one dot at a time.
      for (let k = 0; k < voice.count; k++) {
        this.spawn(voice, levels, { barH }, now + k * 18, t);
      }
    }
  }

  // Called on every clock tick: ages the caps, the flashes, the sparks and the swell.
  frame() {
    const now = Date.now();
    // The decays were tuned per 80 ms, so they are scaled by the time that actually passed.
    const elapsed = Math.min(200, now - (this.lastFrame || now));
    this.lastFrame = now;
    const k = elapsed / 80;
    if (this.pulse > 0) {
      // Decays without asking for a repaint: the swell is applied in measure(), i.e. on the next reading.
      this.pulse = Math.max(0, this.pulse - 0.055 * k);
    }
    for (let c = 0; c < this.caps.length; c++) {
      const floor = heightOf(this.used[c] ?? 1);
      if (this.caps[c] > floor) this.caps[c] = Math.max(floor, this.caps[c] - CAP_SINK * k);
      if (this.flash[c] > 0) this.flash[c] = Math.max(0, this.flash[c] - 0.09 * k);
    }
    for (const s of this.sparks) {
      if (s.state === "idle") continue;
      const age = now - s.startAt;
      if (age > 2 * s.hop + LAND_MS) s.state = "idle";
      else if (s.state !== "lit" && age > 2 * s.hop) {
        s.state = "lit";
        this.flash[s.landCol] = 1;
      }
    }
  }

  // The marks this sky draws, in the units it draws them: the geometry, the dot counts, each cap's
  // row, the flashes, and every spark's rounded position and state. Ticks compare it to ask whether a
  // repaint would change a pixel.
  signature(barH) {
    const now = Date.now();
    const sparks = [];
    for (const s of this.sparks) {
      if (s.state === "idle" || now < s.startAt) continue;
      const p = this.pos(s, now);
      sparks.push(`${s.k}:${Math.round(p.x)},${Math.round(p.y)},${s.state}`);
    }
    return [
      this.cols,
      this.rows,
      Math.round(this.offX),
      Math.round(barH),
      this.used.join(","),
      this.caps.map((c) => Math.round(c)).join(","),
      this.flash.map((f) => Math.round(f * 32)).join(","),
      sparks.join(";"),
    ].join("|");
  }

  // Where a spark is now: up the arc, down the other side, or resting where it landed.
  pos(s, now) {
    const up = clamp01((now - s.startAt) / s.hop);
    if (up < 1) {
      return { x: s.x0 + (s.mx - s.x0) * up, y: s.y0 + (s.my - s.y0) * easeOut(up), rising: true };
    }
    const down = clamp01((now - s.startAt - s.hop) / s.hop);
    return { x: s.mx + (s.x1 - s.mx) * down, y: s.my + (s.y1 - s.my) * easeIn(down), rising: false };
  }

  // A spark leaves the top of a column in the voice's range, arcs up and across, and comes down on
  // another column, so the tops of the arcs trace the shape of the skyline.
  spawn(voice, levels, { barH }, at, t) {
    const s = this.sparks.find((p) => p.state === "idle");
    if (!s) return;
    const n = levels.length;
    // Always fractional: a spark leaves from inside a band, not from a register.
    const band = voice.from + Math.random() * (voice.to - voice.from);
    // The same map the columns use, backwards: a band position becomes the column it stands in.
    const columnOf = this.axis
      ? (pos) => {
          const x = this.axis.x(this.axis.centre(pos), this.colsWidth);
          return Math.min(
            this.cols - 1,
            Math.max(0, Math.round((x - this.offX - DOT / 2) / PITCH_X)),
          );
        }
      : (pos) =>
          Math.min(this.cols - 1, Math.max(0, Math.round((pos / (n - 1)) * (this.cols - 1))));
    const from = columnOf(band);
    const to = Math.min(this.cols - 1, Math.max(0, from + pick([-3, -2, -1, 1, 2, 3])));
    const offX = this.offX ?? 0; // the same shift the columns are drawn at
    s.state = "up";
    s.startAt = at;
    s.hop = Math.max(150, Math.min(320, this.beat / 2)); // half a beat, once the bass has told us
    s.landCol = to;
    s.x0 = offX + from * PITCH_X;
    // A column with no dots has no top: clamp it, or the spark launches from a pixel below the band.
    s.y0 = barH - BASE - Math.max(0, heightOf(this.used[from]));
    // The apex sits between the two columns, one to `reach` rows above the taller of them, and never
    // at the very top of the band: the burst would just smear along that edge.
    s.mx = Math.round(offX + ((from + to) / 2) * PITCH_X);
    s.my = Math.max(
      PITCH_Y,
      Math.min(s.y0, barH - BASE - Math.max(0, heightOf(this.used[to]))) -
        (1 + Math.round(Math.random() * voice.reach)) * PITCH_Y,
    );
    s.x1 = offX + to * PITCH_X;
    s.y1 = barH - BASE - Math.max(0, heightOf(this.used[to]));
    s.color = this.paletteFor(n, t)(band);
    s.bright = blend(s.color, "#ffffff", 0.35); // the newest event is the brightest thing on screen
  }

  // The whole skyline: the columns, their lit tips, the caps, the landing flashes and the sparks.
  el(t, { width, barH, levels, playing, offline }) {
    const n = levels.length;
    // Before any reading the bands are unknown: a dim dotted baseline, which is what a check renders.
    // The gutters are flex spacers, not insets: `right()` and the right half of a padding are dropped
    // on an absolutely positioned layer.
    if (n < 2) {
      return h_flex()
        .id("spectrum")
        .size_full()
        .items_end()
        .justify_between()
        .pb(BASE)
        .children([
          div().flex_none().w(GUTTER).h(DOT),
          ...Array.from({ length: 48 }, (_, c) =>
            div().id(`base-${c}`).flex_none().w(DOT).h(DOT).bg(t.border).opacity(0.5),
          ),
          div().flex_none().w(GUTTER).h(DOT),
        ]);
    }

    const live = playing && !offline;
    const cols = this.cols;
    const offX = this.offX;
    const paint = globalThis.window; // the only draw surface the kit exposes for paths
    // A zone's colour is the palette mixed between the two bands its middle column falls between, so
    // the ramp follows the axis rather than the band index.
    const zones = this.zoneColors(n, t, cols, width);
    const out = [];
    // The columns, the caps and the flashes are drawn as a few shared paths — one per colour zone for
    // the columns, one each for the caps and the flashes — rather than one element per dot.
    const bodies = []; // one dashed path per colour zone: the columns of that shade in one path
    const tips = [];
    let caps = null;
    let flashes = null;
    let topFlash = 0;
    const baseline = barH - BASE;
    for (let c = 0; c < cols; c++) {
      const dots = this.used[c] ?? 1;
      const h = heightOf(dots) || 0; // never a non-finite coordinate: that is a failed render
      const x = offX + c * PITCH_X + DOT / 2;
      const zone = Math.min(ZONES - 1, Math.floor((c / Math.max(1, cols - 1)) * ZONES));
      const body = Math.min(BODY_ZONES - 1, Math.floor((c / Math.max(1, cols - 1)) * BODY_ZONES));
      // One dashed line instead of one quad per dot: the dashes are the dots. Drawn from the column's
      // own top, and one pixel past the baseline so its length is a whole number of dash periods. The
      // dasher carries its phase from one subpath to the next, so unequal lengths would walk the dot
      // rows out of line column by column.
      bodies[body] ??= PathBuilder.stroke(DOT).dash_array([DOT, PITCH_Y - DOT]);
      bodies[body].add_polygon([[x, baseline - h], [x, baseline + (PITCH_Y - DOT)]], false);
      // A lighter pixel caps a column with more than one, so the outline reads as a lit edge.
      if (live && dots > 1) {
        const tipY = baseline - h;
        tips[zone] ??= PathBuilder.fill();
        tips[zone].add_polygon(
          [[x - DOT / 2, tipY], [x + DOT / 2, tipY], [x + DOT / 2, tipY + DOT], [x - DOT / 2, tipY + DOT]],
          true,
        );
      }
      if (!live) continue;
      const cap = this.caps[c] ?? 0;
      // A cap sinks continuously, so it is snapped to the row it is nearest: every mark on this grid
      // is a whole row, and a fractional offset would go soft as it moved.
      const capRow = Math.round((cap + (PITCH_Y - DOT)) / PITCH_Y);
      if (capRow > dots) {
        const capY = baseline - (capRow * PITCH_Y - (PITCH_Y - DOT));
        caps ??= PathBuilder.fill();
        caps.add_polygon(
          [[x - DOT / 2, capY], [x + DOT / 2, capY], [x + DOT / 2, capY + DOT], [x - DOT / 2, capY + DOT]],
          true,
        );
      }
      const flash = this.flash[c] ?? 0;
      if (flash > 0.05) {
        const flashY = baseline - h;
        flashes ??= PathBuilder.fill();
        flashes.add_polygon(
          [[x - DOT / 2, flashY], [x + DOT / 2, flashY], [x + DOT / 2, flashY + DOT], [x - DOT / 2, flashY + DOT]],
          true,
        );
        topFlash = Math.max(topFlash, flash);
      }
    }

    // One element per colour zone, not one per column: 24 body paths and 8 tip paths stand in for the
    // whole matrix. The fade runs over the band rather than each column's own box, so brightness
    // follows absolute height — a tip is what keeps a short column lit at its top.
    for (let z = 0; z < BODY_ZONES; z += 1) {
      const path = bodies[z];
      if (!path) continue;
      const away = Math.abs((z + 0.5) / BODY_ZONES - 0.5) * 2;
      const edge = (live ? 1 : 0.3) * (1 - 0.45 * away * away);
      const color = zones.body[z];
      const shade = /^#[0-9a-fA-F]{6}$/.test(color) ? color : "#ffffff";
      out.push(
        paint
          .paint_path(path.build(), Background.linear_gradient(180, shade, `${shade}00`).opacity(edge))
          .id(`cols-${z}`)
          .absolute()
          .left(0)
          .top(0)
          .w(width)
          .h(barH),
      );
    }

    for (let z = 0; z < ZONES; z += 1) {
      const path = tips[z];
      if (!path) continue;
      const color = zones.tips[z];
      out.push(
        paint
          .paint_path(path.build(), color)
          .id(`tips-${z}`)
          .absolute()
          .left(0)
          .top(0)
          .w(width)
          .h(barH)
          .opacity(0.95),
      );
    }
    if (caps) {
      out.push(
        paint
          .paint_path(caps.build(), t.border)
          .id("caps")
          .absolute()
          .left(0)
          .top(0)
          .w(width)
          .h(barH)
          .opacity(0.55),
      );
    }
    if (flashes) {
      out.push(
        paint
          .paint_path(flashes.build(), t.foreground)
          .id("flashes")
          .absolute()
          .left(0)
          .top(0)
          .w(width)
          .h(barH)
          .opacity(0.8 * topFlash),
      );
    }

    const now = Date.now();
    for (const s of this.sparks) {
      if (!live || s.state === "idle" || now < s.startAt) continue;
      const p = this.pos(s, now);
      // `lit` is the landing marker the frame sets, so the flash fires once however often we draw.
      const landed = s.state === "lit";
      const fade = landed ? Math.max(0, 1 - (now - s.startAt - 2 * s.hop) / LAND_MS) : 1;
      const alpha = (p.rising ? 0.95 : 0.6) * fade;
      // A trail: the same path a moment behind, only while the spark is still climbing.
      if (p.rising && now - s.startAt > TAIL_MS) {
        const q = this.pos(s, now - TAIL_MS);
        out.push(
          div()
            .id(`trail-${s.k}`)
            .absolute()
            .left(Math.round(q.x))
            .top(Math.round(q.y))
            .w(DOT)
            .h(DOT)
            .bg(s.bright)
            .opacity(alpha * 0.35),
        );
      }
      out.push(
        div()
          .id(`spark-${s.k}`)
          .absolute()
          .left(Math.round(p.x))
          .top(Math.round(p.y))
          .w(DOT)
          .h(DOT)
          .bg(p.rising ? s.bright : s.color)
          .opacity(alpha),
      );
    }

    const band = div().id("spectrum").relative().size_full().children(out);
    // A paused skyline is static and dim: a host animation repaints the window every frame just as a
    // render does, so an idle row would pay for frames nothing changed.
    return live ? band : band.opacity(0.6);
  }
}
