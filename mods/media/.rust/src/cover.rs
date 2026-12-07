//! Artwork: the re-encode at the size the row draws, and the two alpha ramps baked into it.
//!
//! The geometry is transcribed rather than re-derived: the ramps are placed on the band of the
//! poster that is actually visible (`cut` and `span` describe it), so the art dissolves into
//! whatever it stands on instead of ending on a colour.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::{imageops, Rgba, RgbaImage};
use sha1::{Digest, Sha1};

pub const COVER_SETTLE_S: f64 = 6.0;
pub const MAX_ART_PX: u32 = 512;
pub const MIN_ART_PX: u32 = 64;
pub const TOP_FADE_SHARE: f64 = 0.06;
pub const FADE_FROM: f64 = 0.30;
pub const SKY_FROM: f64 = 0.70;
pub const SKY_VEIL: f64 = 0.94;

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

/// The size the artwork is resized to: `px` on its longer side, aspect preserved the way
/// `thumbnail` preserves it (round to whichever whole pixel is closer to the true aspect).
fn thumbnail_size(width: u32, height: u32, px: u32) -> (u32, u32) {
    if px >= width && px >= height {
        return (width, height);
    }
    let aspect = width as f64 / height as f64;
    let side = px as f64;
    if 1.0 >= aspect {
        (round_aspect(side * aspect, |n| (aspect - n / side).abs()), px)
    } else {
        (px, round_aspect(side / aspect, |n| (aspect - side / n).abs()))
    }
}

/// `round_aspect` from `thumbnail`: the nearer whole pixel to what the aspect asks for, never zero.
fn round_aspect(number: f64, key: impl Fn(f64) -> f64) -> u32 {
    let (floor, ceil) = (number.floor(), number.ceil());
    let chosen = if key(floor) <= key(ceil) { floor } else { ceil };
    chosen.max(1.0) as u32
}

/// One integer box-average step, mirroring the reference implementation's reducing pre-pass of
/// its resize: each output pixel is the mean of its `fx` by `fy` input block.
fn box_reduce(img: &RgbaImage, fx: u32, fy: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let rw = w.div_ceil(fx);
    let rh = h.div_ceil(fy);
    let mut out = RgbaImage::new(rw, rh);
    for oy in 0..rh {
        for ox in 0..rw {
            let mut sum = [0u64; 4];
            let mut n = 0u64;
            for y in (oy * fy)..((oy + 1) * fy).min(h) {
                for x in (ox * fx)..((ox + 1) * fx).min(w) {
                    let pixel = img.get_pixel(x, y).0;
                    for (total, value) in sum.iter_mut().zip(pixel.iter()) {
                        *total += *value as u64;
                    }
                    n += 1;
                }
            }
            let mut pixel = [0u8; 4];
            for (slot, total) in pixel.iter_mut().zip(sum.iter()) {
                *slot = (*total as f64 / n as f64).round() as u8;
            }
            out.put_pixel(ox, oy, Rgba(pixel));
        }
    }
    out
}

/// Bilinear weights for resampling a `256`-tall ramp down (or up) to `rows`.
///
/// The reference implementation builds the ramp with `Image.linear_gradient`, whose value is the
/// row index, then resizes it; this is that resize for one column, so the ramp lands on the rows
/// the drawn size actually has.
fn bilinear_ramp(rows: u32) -> Vec<u8> {
    const SOURCE: u32 = 256;
    let scale = SOURCE as f64 / rows as f64;
    let filter_scale = scale.max(1.0);
    let mut out = Vec::with_capacity(rows as usize);
    for y in 0..rows {
        let centre = (y as f64 + 0.5) * scale - 0.5;
        let low = ((centre - filter_scale).ceil() as i64).max(0);
        let high = ((centre + filter_scale).floor() as i64).min(SOURCE as i64 - 1);
        let mut total = 0.0;
        let mut weighted = 0.0;
        for i in low..=high {
            let weight = 1.0 - ((i as f64 - centre) / filter_scale).abs();
            if weight > 0.0 {
                total += weight;
                weighted += weight * i as f64;
            }
        }
        let value = if total > 0.0 { weighted / total } else { 0.0 };
        out.push(value.round().clamp(0.0, 255.0) as u8);
    }
    out
}

/// Take the art's top edge to transparent over `share` of its height, starting past `cut`.
fn fade_top(picture: &mut RgbaImage, cut: f64, share: f64) {
    let (width, height) = picture.dimensions();
    let skip = round_half_even(height as f64 * cut.max(0.0)).clamp(0.0, height as f64 - 1.0) as u32;
    let rows = (round_half_even(height as f64 * share) as u32).max(1).min(height - skip);
    let ramp = bilinear_ramp(rows);
    for y in 0..rows {
        let mask = ramp[y as usize] as u32;
        for x in 0..width {
            let pixel = picture.get_pixel_mut(x, skip + y);
            pixel.0[3] = (pixel.0[3] as u32 * mask / 255) as u8;
        }
    }
}

/// Bake the two downward veils into the art's alpha, in the poster's own coordinates.
fn fade_bottom(picture: &mut RgbaImage, cut: f64, span: f64) {
    let (width, height) = picture.dimensions();
    let span = span.clamp(0.01, 1.0);
    let mut ramp = Vec::with_capacity(height as usize);
    for y in 0..height {
        // 0 at the poster's top, 1 at its foot.
        let poster = (y as f64 / height as f64 - cut) / span;
        let mut level = 1.0;
        if poster > FADE_FROM {
            level *= 1.0 - ((poster - FADE_FROM) / (1.0 - FADE_FROM)).min(1.0);
        }
        if poster > SKY_FROM {
            level *= 1.0 - SKY_VEIL * ((poster - SKY_FROM) / (1.0 - SKY_FROM)).min(1.0);
        }
        ramp.push(round_half_even(level * 255.0).clamp(0.0, 255.0) as u8);
    }
    for y in 0..height {
        let mask = ramp[y as usize] as u32;
        for x in 0..width {
            let pixel = picture.get_pixel_mut(x, y);
            pixel.0[3] = (pixel.0[3] as u32 * mask / 255) as u8;
        }
    }
}

/// Re-encode the artwork at `px` on its longer side: the size the row draws it at.
///
/// Art the decoder refuses is still better than none, so a failure returns the bytes unchanged.
pub fn shrink_cover(data: &[u8], px: u32, cut: f64, span: f64) -> Vec<u8> {
    if data.is_empty() || px == 0 {
        return data.to_vec();
    }
    match reencode(data, px, cut, span) {
        Ok(body) => body,
        Err(_) => data.to_vec(),
    }
}

fn reencode(data: &[u8], px: u32, cut: f64, span: f64) -> Result<Vec<u8>, String> {
    let decoded = image::load_from_memory(data)
        .map_err(|err| err.to_string())?
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    let (target_w, target_h) = thumbnail_size(width, height, px);
    let mut picture = if (target_w, target_h) == (width, height) {
        decoded
    } else {
        // The reference implementation resizes premultiplied and unmultiplies afterwards, which
        // is why a carved edge does not darken. Opaque art, the usual case, is unaffected.
        let pre = premultiply(&decoded);
        let fx = (width as f64 / target_w as f64 / 2.0) as u32;
        let fy = (height as f64 / target_h as f64 / 2.0) as u32;
        let reduced = if fx > 1 || fy > 1 {
            box_reduce(&pre, fx.max(1), fy.max(1))
        } else {
            pre
        };
        let resized = imageops::resize(
            &reduced,
            target_w,
            target_h,
            imageops::FilterType::Lanczos3,
        );
        unpremultiply(&resized)
    };
    fade_top(&mut picture, cut, TOP_FADE_SHARE);
    fade_bottom(&mut picture, cut, span);
    let mut out = Vec::new();
    picture
        .write_to(
            &mut std::io::Cursor::new(&mut out),
            image::ImageFormat::Png,
        )
        .map_err(|err| err.to_string())?;
    Ok(out)
}

fn premultiply(img: &RgbaImage) -> RgbaImage {
    let mut out = img.clone();
    if out.pixels().all(|pixel| pixel.0[3] == 255) {
        return out;
    }
    for pixel in out.pixels_mut() {
        let alpha = pixel.0[3] as f64 / 255.0;
        for value in pixel.0.iter_mut().take(3) {
            *value = (*value as f64 * alpha).round() as u8;
        }
    }
    out
}

fn unpremultiply(img: &RgbaImage) -> RgbaImage {
    let mut out = img.clone();
    if out.pixels().all(|pixel| pixel.0[3] == 255) {
        return out;
    }
    for pixel in out.pixels_mut() {
        let alpha = pixel.0[3] as f64 / 255.0;
        if alpha <= 0.0 {
            continue;
        }
        for value in pixel.0.iter_mut().take(3) {
            *value = (*value as f64 / alpha).round().min(255.0) as u8;
        }
    }
    out
}

fn digest(bytes: &[u8]) -> String {
    let hash = Sha1::digest(bytes);
    let mut hex = String::with_capacity(8);
    for byte in hash.iter() {
        hex.push_str(&format!("{byte:02x}"));
        if hex.len() >= 8 {
            break;
        }
    }
    hex
}

/// The pixel size, top cut and visible span the row draws, written by the mod from the layout.
pub fn art_wanted(dir: &Path) -> (u32, f64, f64) {
    let body = match std::fs::read_to_string(dir.join("art.json")) {
        Ok(body) => body,
        Err(_) => return (0, 0.0, 1.0),
    };
    let parsed: serde_json::Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(_) => return (0, 0.0, 1.0),
    };
    let px = parsed.get("px").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
    let cut = parsed.get("cut").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let span = parsed.get("span").and_then(|v| v.as_f64()).unwrap_or(1.0);
    (
        px.clamp(MIN_ART_PX as i64, MAX_ART_PX as i64) as u32,
        cut.clamp(0.0, 0.5),
        span.clamp(0.05, 1.0),
    )
}

/// The track the published cover belongs to.
pub type TrackKey = (String, String, String, String);

/// The start this process may adopt from the body already on disk.
///
/// Only a body of this schema is trusted: an older one's start may have been invented by a helper
/// that came up mid-song, and a start of zero means whoever wrote it did not watch the track begin.
fn previous_start(dir: &Path) -> Option<(TrackKey, i64)> {
    let body = std::fs::read_to_string(dir.join("state.json")).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&body).ok()?;
    if parsed.get("v").and_then(serde_json::Value::as_u64) != Some(u64::from(crate::contract::PROTOCOL_V)) {
        return None;
    }
    let started = parsed.get("started").and_then(serde_json::Value::as_i64)?;
    if started <= 0 {
        return None;
    }
    let field = |name: &str| parsed.get(name).and_then(serde_json::Value::as_str).map(str::to_owned);
    Some(((field("title")?, field("artist")?, field("album")?, field("app")?), started))
}

/// Cover bookkeeping: the track it belongs to, the bytes behind it, and the size it was encoded at.
pub struct CoverState {
    dir: PathBuf,
    key: Option<TrackKey>,
    raw_digest: Option<String>,
    raw: Option<Vec<u8>>,
    fresh: bool,
    settle_at: Option<Instant>,
    art: (u32, f64, f64),
    path: Option<String>,
    started_ms: i64,
    previous_start: Option<(TrackKey, i64)>,
}

impl CoverState {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            key: None,
            raw_digest: None,
            raw: None,
            fresh: false,
            settle_at: None,
            art: (0, 0.0, 1.0),
            path: None,
            started_ms: 0,
            previous_start: previous_start(dir),
        }
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// When the current track first appeared, in epoch milliseconds, or 0 when this process did not
    /// watch it begin.
    pub fn started_ms(&self) -> i64 {
        self.started_ms
    }

    /// Adopt the track the player reports, and open its window for late art: a player publishes the
    /// picture a moment after the metadata, and the first read can still hand back the previous
    /// track's.
    pub fn note_track(&mut self, key: TrackKey) {
        if self.key.as_ref() == Some(&key) {
            return;
        }
        // A helper restart is not a restart of the song, so a start already on disk is kept. A track
        // met on the first poll was not seen to begin, and publishes no start rather than a guess.
        let first = self.key.is_none();
        self.started_ms = match &self.previous_start {
            Some((known, started)) if *known == key => *started,
            _ if first => 0,
            _ => crate::contract::now_ms(),
        };
        self.previous_start = if self.started_ms > 0 {
            Some((key.clone(), self.started_ms))
        } else {
            None
        };
        self.key = Some(key);
        self.fresh = false;
        self.settle_at = Some(Instant::now() + Duration::from_secs_f64(COVER_SETTLE_S));
    }

    /// Whether the artwork is worth reading now: none yet for this track, or it may still arrive.
    pub fn cover_due(&self) -> bool {
        !self.fresh || self.settle_at.map(|at| Instant::now() < at).unwrap_or(false)
    }

    /// Store the bytes the player just handed over; the path changes only when the bytes do.
    pub fn take(&mut self, data: Option<Vec<u8>>) -> Option<(String, Vec<u8>)> {
        let data = data?;
        let digest = digest(&data);
        let mut written = None;
        if self.raw_digest.as_deref() != Some(digest.as_str()) {
            self.raw_digest = Some(digest);
            self.raw = Some(data);
            written = self.encode();
        }
        self.fresh = true;
        written
    }

    /// Re-encode when the drawn size or the geometry changes, from the bytes already in hand.
    pub fn sync_art(&mut self) -> Option<(String, Vec<u8>)> {
        let art = art_wanted(&self.dir);
        if art.0 == 0 || self.raw.is_none() {
            return None;
        }
        if art == self.art {
            return None;
        }
        self.encode()
    }

    fn encode(&mut self) -> Option<(String, Vec<u8>)> {
        let raw = self.raw.as_ref()?;
        let (px, cut, span) = art_wanted(&self.dir);
        self.art = (px, cut, span);
        let body = shrink_cover(raw, px, cut, span);
        let digest = digest(&body);
        let name = if px > 0 {
            format!("cover-{digest}-{px}.png")
        } else {
            format!("cover-{digest}.png")
        };
        self.path = Some(format!("data/media/{name}"));
        Some((name, body))
    }
}
