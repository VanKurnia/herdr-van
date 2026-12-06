// The row's frequency axis, built from the helper's measured band edges: it runs from the first edge
// at the band's left pixel to the last at its right, so every column stands for a frequency one of
// its bands covers, and the spectrum fills the row.
//
// The axis is logarithmic, like a headphone measurement graph's ticks (20, 30, 40 … 1k … 10k, 20k):
// equal pixel steps are equal frequency ratios. The band edges are *not* such a series, because
// `MIN_BAND_BINS` pins the first twelve to four FFT bins each, so a column's height and colour come
// from where its frequency falls among the band centres, not from its index in the row.
//
// Pure arithmetic and no imports: `sky.js` and `ui.js` both import `gpui-kit`, which `node` cannot
// load, so this is the one piece a probe can test as shipped.
const clampIndex = (i, last) => Math.min(last, Math.max(0, i));

// A band's centre in Hz: the geometric mean of its two edges.
const centreOf = (edges, i) => Math.sqrt(edges[i] * edges[i + 1]);

// Which band fraction a frequency falls at, as `{ i, t }`: `i + t` is the position the levels and the
// palette are sampled at. `null` outside the measured span, so a column there draws nothing.
const bandPos = (edges, hz) => {
  const last = edges.length - 2;
  if (!(hz >= edges[0] && hz <= edges[edges.length - 1])) return null;
  if (hz <= centreOf(edges, 0)) return { i: 0, t: 0 };
  if (hz >= centreOf(edges, last)) return { i: last, t: 0 };
  let i = 0;
  while (i < last && centreOf(edges, i + 1) <= hz) i += 1;
  const lo = centreOf(edges, i);
  const hi = centreOf(edges, i + 1);
  return { i, t: Math.log(hz / lo) / Math.log(hi / lo) };
};

// The inverse: the frequency of a fractional band position.
const centreAt = (edges, p) => {
  const last = edges.length - 2;
  const i = clampIndex(Math.floor(p), last - 1);
  const lo = centreOf(edges, i);
  const hi = centreOf(edges, i + 1);
  return lo * (hi / lo) ** (p - i);
};

// The axis for one geometry: `edges` is the helper's 29 band edges in Hz (28 bands).
export function makeAxis(edges) {
  const lo = edges[0];
  const hi = edges[edges.length - 1];
  const decades = Math.log10(hi / lo);
  return {
    lo,
    hi,
    bands: edges.length - 1,
    // A frequency's x, in the band's own pixels. No clamps: a frequency off the axis lands outside
    // the band, which is the caller's business.
    x: (hz, width) => (width * Math.log10(hz / lo)) / decades,
    // The frequency at an x, the inverse of `x`.
    hzAt: (x, width) => lo * (hi / lo) ** (x / width),
    pos: (hz) => bandPos(edges, hz),
    centre: (p) => centreAt(edges, p),
  };
}
