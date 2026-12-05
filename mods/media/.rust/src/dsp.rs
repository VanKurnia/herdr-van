//! The spectrum's shape: log-spaced bands and the level curve.
//!
//! These constants and functions are the ones the picture was tuned against, so they are
//! transcribed from `levels.py` rather than re-derived: a "better" band edge or a different
//! release time changes what the person sees.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex, OnceLock};

pub const BANDS: usize = 28;
pub const RATE: f64 = 44100.0;
/// The analysis window: 46.4 ms, which is what sets the frequency resolution.
pub const BLOCK: usize = 2048;
/// Samples consumed per analysis, and therefore the age of a reading.
pub const CHUNK: usize = 1024;
pub const HOP: usize = 1024;
/// The transform is zero-padded to this, so the lowest bands are a dozen bins wide.
pub const FFT_SIZE: usize = 4096;
pub const LOW_HZ: f64 = 40.0;
pub const HIGH_HZ: f64 = 16000.0;
pub const FLOOR_DB: f64 = -55.0;
pub const TAU_ATTACK: f64 = 0.045;
pub const TAU_RELEASE: f64 = 0.15;
pub const TAU_GAIN: f64 = 3.0;
pub const HEADROOM: f64 = 1.12;
/// A full-scale sine's peak bin through a Hann window.
pub const LOUDNESS: f64 = BLOCK as f64 * 0.25;
pub const MIN_BAND_BINS: usize = 4;
pub const VOICE_LOW_HZ: f64 = 250.0;
pub const VOICE_HIGH_HZ: f64 = 2000.0;
pub const VOICE_FRAMES: usize = 24;
/// The voice history is a duration, not a count: at any frame rate it must span the same second.
pub const VOICE_HISTORY_S: f64 = VOICE_FRAMES as f64 * BLOCK as f64 / RATE;
pub const FLUCT_LOW_HZ: f64 = 2.0;
pub const FLUCT_HIGH_HZ: f64 = 8.0;

/// Half-to-even, as the reference implementation's `round` does: a band edge that lands exactly
/// on .5 must fall on the same side or `BAND_EDGES` stops matching.
fn round_half_even(value: f64) -> f64 {
    let floor = value.floor();
    if (value - floor - 0.5).abs() < 1e-12 {
        if (floor * 0.5).fract() == 0.0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        value.round()
    }
}

/// Log-spaced FFT bin ranges, one per band, over the zero-padded transform.
///
/// Log spacing, then a floor on the width: a band narrower than the window's main lobe is not a
/// measurement, so the edges are pushed out until every band can resolve what it claims.
pub fn band_ranges() -> Vec<(usize, usize)> {
    static RANGES: OnceLock<Vec<(usize, usize)>> = OnceLock::new();
    RANGES.get_or_init(compute_band_ranges).clone()
}

fn compute_band_ranges() -> Vec<(usize, usize)> {
    let bin_hz = RATE / FFT_SIZE as f64;
    let step = (HIGH_HZ / LOW_HZ).ln() / BANDS as f64;
    let half = FFT_SIZE / 2;
    let mut edges: Vec<usize> = (0..=BANDS)
        .map(|i| {
            let bin = LOW_HZ * (step * i as f64).exp() / bin_hz;
            round_half_even(bin).clamp(1.0, half as f64) as usize
        })
        .collect();
    for i in 1..edges.len() {
        edges[i] = edges[i].max(edges[i - 1] + MIN_BAND_BINS);
    }
    // The width floor pushes the top out; clamp it back inside the spectrum and thin the last
    // bands rather than reporting a band that is not there.
    for edge in edges.iter_mut() {
        *edge = (*edge).min(half);
    }
    edges
        .windows(2)
        .map(|pair| (pair[0], (pair[0] + 1).max(pair[1])))
        .collect()
}

/// The edges as one flat list, so the spectrum is reduced band by band without a second lookup.
pub fn band_edges() -> Vec<usize> {
    static EDGES: OnceLock<Vec<usize>> = OnceLock::new();
    EDGES
        .get_or_init(|| {
            let ranges = band_ranges();
            let mut edges: Vec<usize> = ranges.iter().map(|range| range.0).collect();
            edges.push(ranges[ranges.len() - 1].1);
            edges
        })
        .clone()
}

/// The geometric centre of each band, Hz.
pub fn band_centres() -> Vec<f64> {
    band_ranges()
        .iter()
        .map(|(low, high)| ((*low as f64) * (*high as f64)).sqrt() * RATE / FFT_SIZE as f64)
        .collect()
}

/// The band indices whose nominal centre lands inside the voice's range.
pub fn voice_range() -> (usize, usize) {
    static RANGE: OnceLock<(usize, usize)> = OnceLock::new();
    *RANGE.get_or_init(|| {
        let inside: Vec<usize> = (0..BANDS)
            .filter(|i| {
                let hz = LOW_HZ * (HIGH_HZ / LOW_HZ).powf((*i as f64 + 0.5) / BANDS as f64);
                (VOICE_LOW_HZ..=VOICE_HIGH_HZ).contains(&hz)
            })
            .collect();
        (inside[0], inside[inside.len() - 1])
    })
}

/// The FFT bins those bands cover, so flatness does not re-derive the geometry.
pub fn voice_bins() -> (usize, usize) {
    static BINS: OnceLock<(usize, usize)> = OnceLock::new();
    *BINS.get_or_init(|| {
        let (low, high) = voice_range();
        let ranges = band_ranges();
        (ranges[low].0, ranges[high].1)
    })
}

/// The symmetric Hann window the analysis uses. The periodic variant shifts every band slightly
/// and still passes every unit vector, so the shape is spelled out here.
pub fn hann(n: usize) -> Vec<f32> {
    let denom = (n - 1) as f64;
    (0..n)
        .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / denom).cos()) as f32)
        .collect()
}

/// How many history frames span `VOICE_HISTORY_S` at this frame rate.
pub fn keep_frames(frame_hz: f64) -> usize {
    (round_half_even(VOICE_HISTORY_S * frame_hz) as usize).max(8)
}

type Tables = Vec<(Vec<f64>, Vec<f64>)>;
type TableCache = Mutex<HashMap<(usize, u64), Arc<Tables>>>;

fn band_tables(n: usize, frame_hz: f64) -> Arc<Tables> {
    static CACHE: OnceLock<TableCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (n, frame_hz.to_bits());
    if let Ok(map) = cache.lock() {
        if let Some(tables) = map.get(&key) {
            return tables.clone();
        }
    }
    let mut tables: Tables = Vec::new();
    for k in 1..=n / 2 {
        let hz = k as f64 * frame_hz / n as f64;
        if (FLUCT_LOW_HZ..=FLUCT_HIGH_HZ).contains(&hz) {
            let weight = 2.0 * PI * k as f64 / n as f64;
            let cosines = (0..n).map(|i| (weight * i as f64).cos()).collect();
            let sines = (0..n).map(|i| (weight * i as f64).sin()).collect();
            tables.push((cosines, sines));
        }
    }
    let tables = Arc::new(tables);
    if let Ok(mut map) = cache.lock() {
        map.insert(key, tables.clone());
    }
    tables
}

/// How much of the vocal envelope's motion sits in the syllable band, 0..1.
pub fn fluctuation(history: &[f64], frame_hz: f64) -> f64 {
    let n = history.len();
    if n < 8 {
        return 0.0;
    }
    let mean = history.iter().sum::<f64>() / n as f64;
    let centred: Vec<f64> = history.iter().map(|value| value - mean).collect();
    let mut in_band = 0.0;
    for (cosines, sines) in band_tables(n, frame_hz).iter() {
        let mut real = 0.0;
        let mut imaginary = 0.0;
        for (i, value) in centred.iter().enumerate() {
            real += value * cosines[i];
            imaginary -= value * sines[i];
        }
        in_band += real * real + imaginary * imaginary;
    }
    // Parseval, instead of transforming the bins nobody looks at.
    let mut total = n as f64 * centred.iter().map(|value| value * value).sum::<f64>() / 2.0;
    if n.is_multiple_of(2) {
        let nyquist: f64 = centred
            .iter()
            .enumerate()
            .map(|(i, value)| if i % 2 == 0 { *value } else { -*value })
            .sum();
        total += nyquist * nyquist / 2.0;
    }
    if total > 0.0 {
        in_band / total
    } else {
        0.0
    }
}

/// 0..1 for "a voice is carrying this", from three cheap cues: the vocal band's share against
/// the bands a voice is not in, the syllable wobble of its envelope, and spectral flatness.
///
/// `history` is appended to and trimmed here; pass the same one every block.
pub fn voice_activity(
    levels: &[f64],
    history: &mut Vec<f64>,
    flatness: Option<f64>,
    frame_hz: f64,
) -> f64 {
    let (low, high) = voice_range();
    let span = (high - low + 1).max(1) as f64;
    let vocal = levels[low..=high].iter().sum::<f64>() / span;
    let keep = keep_frames(frame_hz);
    if levels.iter().all(|value| *value == 0.0) {
        // Silence is not a quiet voice: no cues, no score.
        history.push(0.0);
        trim(history, keep);
        return 0.0;
    }
    let rest: Vec<f64> = levels
        .iter()
        .enumerate()
        .filter(|(i, _)| !(*i >= low && *i <= high))
        .map(|(_, value)| *value)
        .collect();
    let other = rest.iter().sum::<f64>() / rest.len().max(1) as f64;
    let ratio = vocal / other.max(1e-6);
    let share = ((ratio - 0.98) / 0.30).clamp(0.0, 1.0);
    history.push(vocal);
    trim(history, keep);
    let wobble = fluctuation(history, frame_hz);
    let syllables = ((wobble - 0.30) / 0.40).clamp(0.0, 1.0);
    let tone = match flatness {
        Some(flatness) => ((0.45 - flatness) / 0.35).clamp(0.0, 1.0),
        None => 0.5,
    };
    let scale = if history.len() >= 8 { 1.0 } else { 0.6 };
    ((0.35 * share + 0.35 * syllables + 0.30 * tone) * scale).clamp(0.0, 1.0)
}

fn trim(history: &mut Vec<f64>, keep: usize) {
    if history.len() > keep {
        history.drain(..history.len() - keep);
    }
}

/// A band's summed energy as 0..1.
pub fn band_level(energy: f64) -> f64 {
    let scaled = energy / (LOUDNESS * LOUDNESS);
    let db = if scaled > 1e-12 { 10.0 * scaled.log10() } else { -120.0 };
    ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

/// Blend each band with its neighbours (1-2-1), so one bin's spike cannot flicker a bar alone.
pub fn smooth(bands: &[f64], share: f64) -> Vec<f64> {
    let n = bands.len();
    if n < 3 {
        return bands.to_vec();
    }
    let mut blended = Vec::with_capacity(n);
    blended.push(bands[0]);
    for i in 1..n - 1 {
        blended.push((bands[i - 1] + 2.0 * bands[i] + bands[i + 1]) / 4.0);
    }
    blended.push(bands[n - 1]);
    bands
        .iter()
        .zip(blended.iter())
        .map(|(value, blend)| value + (blend - value) * share)
        .collect()
}

/// Rise toward `fresh` quickly and fall slowly, over `dt` seconds of real time.
pub fn envelope(fresh: &[f64], prev: &[f64], dt: f64) -> Vec<f64> {
    if dt <= 0.0 {
        return prev.to_vec();
    }
    let rise = 1.0 - (-dt / TAU_ATTACK).exp();
    let fall = 1.0 - (-dt / TAU_RELEASE).exp();
    fresh
        .iter()
        .zip(prev.iter())
        .map(|(f, p)| p + (f - p) * if f > p { rise } else { fall })
        .collect()
}

/// Scale the whole spectrum by one recent-peak normaliser, so a quiet master still fills the row.
pub fn gain(bands: &[f64], peak: f64, dt: f64) -> (Vec<f64>, f64) {
    let loudest = bands.iter().copied().fold(0.0, f64::max);
    let peak = loudest.max(peak * (-dt / TAU_GAIN).exp());
    if peak <= 1e-6 {
        return (bands.to_vec(), peak);
    }
    let scaled = bands.iter().map(|value| (value / (peak * HEADROOM)).min(1.0)).collect();
    (scaled, peak)
}

/// A 4096-point transform over the newest 2048 samples, reduced to the 28 bands and flatness.
pub struct Analyzer {
    planner: Arc<dyn realfft::RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    output: Vec<realfft::num_complex::Complex32>,
    power: Vec<f32>,
    edges: Vec<usize>,
    voice_bins: (usize, usize),
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let mut planner = realfft::RealFftPlanner::<f32>::new();
        let planner = planner.plan_fft_forward(FFT_SIZE);
        let input = planner.make_input_vec();
        let output = planner.make_output_vec();
        Self {
            planner,
            window: hann(BLOCK),
            input,
            output,
            power: vec![0.0; FFT_SIZE / 2 + 1],
            edges: band_edges(),
            voice_bins: voice_bins(),
        }
    }

    /// The 28 fresh band levels and the spectral flatness of the voice's own bins.
    pub fn analyse(&mut self, history: &[f32]) -> (Vec<f64>, f64) {
        self.transform(history);
        // The band sums are energy over the zero-padded transform, not the loudest bin: a maximum
        // is one bin's noise and depends on how wide the band is.
        let mut fresh = Vec::with_capacity(BANDS);
        for i in 0..BANDS {
            let low = self.edges[i];
            // The last band runs to the end of the transform, as a single reduceat call does.
            let high = if i + 1 < BANDS { self.edges[i + 1] } else { self.power.len() };
            let energy: f32 = self.power[low..high].iter().sum();
            fresh.push(band_level(energy as f64));
        }
        let (low, high) = self.voice_bins;
        let slice = &self.power[low..high];
        let n = slice.len() as f64;
        let mean = slice.iter().map(|value| *value as f64).sum::<f64>() / n;
        let log_mean = slice.iter().map(|value| (*value as f64 + 1e-12).ln()).sum::<f64>() / n;
        let flatness = log_mean.exp() / mean;
        (fresh, flatness)
    }

    /// The windowed, zero-padded transform of `history`, left in the power spectrum.
    pub fn transform(&mut self, history: &[f32]) {
        for i in 0..BLOCK {
            self.input[i] = history[i] * self.window[i];
        }
        self.input[BLOCK..].fill(0.0);
        // The planner's buffers are the sizes it made; a failure here is unrecoverable and the
        // caller turns it into an audio note.
        self.planner.process(&mut self.input, &mut self.output).expect("fft");
        for (slot, value) in self.power.iter_mut().zip(self.output.iter()) {
            *slot = value.re * value.re + value.im * value.im;
        }
    }

    /// The power spectrum the last transform produced.
    pub fn power(&self) -> &[f32] {
        &self.power
    }
}
