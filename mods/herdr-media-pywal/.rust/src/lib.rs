//! Colour math, clustering, theme and wallpaper ported from `pywal.py`.
//!
//! The binary (`src/main.rs`) parses arguments and prints one JSON object;
//! everything testable lives here so unit and integration tests can import it.
//!
//! Numeric contracts inherited from the reference: `as_hex` rounds ties-to-even
//! (Python's `round()`), the WCAG ratio uses linear-light weights, and hue
//! averages are chroma vectors, never angles.

use image::RgbImage;
use palette::color_difference::Wcag21RelativeContrast;
use palette::LinSrgb;
use rand::SeedableRng;
use rand::seq::SliceRandom;
use rand_chacha::ChaCha8Rng;
use sha1::{Digest, Sha1};

pub const BASE_THEME: &str = "tokyo-night";
pub const BASE_WALLPAPER: &str = "tokyo-grid.png";
pub const THEME_NAME: &str = "pywal";
pub const PI_THEME_NAME: &str = "artwork";
const PITCH: i64 = 20;
const OFFSET: i64 = 10;
const TINT_CHROMA: f64 = 0.055;
const NO_HUE: f64 = 0.01;

// ---- colour space ---------------------------------------------------------

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (
        srgb_to_lin(rgb[0]) as f64,
        srgb_to_lin(rgb[1]) as f64,
        srgb_to_lin(rgb[2]) as f64,
    );
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s) as f32,
        (1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s) as f32,
        (0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s) as f32,
    ]
}

pub fn to_rgb(lab: [f32; 3]) -> [f32; 3] {
    let (l, a, b) = (lab[0] as f64, lab[1] as f64, lab[2] as f64);
    let l3 = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m3 = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s3 = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        lin_to_srgb((4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3) as f32),
        lin_to_srgb((-1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3) as f32),
        lin_to_srgb((-0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3) as f32),
    ]
}

pub fn hex_to_rgb(value: &str) -> [f32; 3] {
    let v = value.strip_prefix('#').unwrap_or(value);
    let mut out = [0.0f32; 3];
    for (i, k) in (0..6).step_by(2).enumerate() {
        out[i] = u8::from_str_radix(&v[k..k + 2], 16).unwrap_or(0) as f32 / 255.0;
    }
    out
}

pub fn lch(lum: f64, chroma: f64, hue: f64) -> [f32; 3] {
    let rad = hue.to_radians();
    to_rgb([
        lum as f32,
        (chroma * rad.cos()) as f32,
        (chroma * rad.sin()) as f32,
    ])
}

pub fn as_hex(rgb01: [f32; 3]) -> String {
    let mut s = String::with_capacity(7);
    s.push('#');
    for v in rgb01 {
        // Python's round() is ties-to-even over float64; match it exactly.
        let b = (v.clamp(0.0, 1.0) as f64 * 255.0).round_ties_even() as u8;
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// A `#rrggbb` colour's lightness, chroma and hue in degrees.
pub fn oklch(value: &str) -> (f64, f64, f64) {
    let lab = to_oklab(hex_to_rgb(value));
    let (a, b) = (lab[1] as f64, lab[2] as f64);
    (
        lab[0] as f64,
        a.hypot(b),
        (b.atan2(a).to_degrees() + 360.0) % 360.0,
    )
}

/// WCAG contrast ratio between two `#rrggbb` colours, via palette's trait so
/// the ratio definition stays with the colour library rather than a copy.
pub fn contrast(a: &str, b: &str) -> f64 {
    fn lin(hex: &str) -> LinSrgb<f64> {
        let c = hex_to_rgb(hex);
        LinSrgb::new(
            srgb_to_lin(c[0]) as f64,
            srgb_to_lin(c[1]) as f64,
            srgb_to_lin(c[2]) as f64,
        )
    }
    lin(a).relative_contrast(lin(b)) as f64
}

// ---- the art --------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Cluster {
    pub share: f64,
    pub l: f64,
    pub c: f64,
    pub hue: f64,
    pub hex: String,
}

fn thumbnail_size(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w <= side && h <= side {
        return (w, h);
    }
    let scale = (side as f64 / w as f64).min(side as f64 / h as f64);
    (
        (w as f64 * scale).round() as u32,
        (h as f64 * scale).round() as u32,
    )
}

/// One integer box-average step, mirroring Pillow's `reducing_gap` pre-pass:
/// each output pixel is the mean of its `fx` by `fy` input block.
fn box_reduce(img: &RgbImage, fx: u32, fy: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let rw = w.div_ceil(fx);
    let rh = h.div_ceil(fy);
    let mut out = RgbImage::new(rw, rh);
    for oy in 0..rh {
        for ox in 0..rw {
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for y in (oy * fy)..((oy + 1) * fy).min(h) {
                for x in (ox * fx)..((ox + 1) * fx).min(w) {
                    let p = img.get_pixel(x, y).0;
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                    n += 1;
                }
            }
            out.put_pixel(
                ox,
                oy,
                image::Rgb([
                    ((sum[0] as f64 / n as f64).round()) as u8,
                    ((sum[1] as f64 / n as f64).round()) as u8,
                    ((sum[2] as f64 / n as f64).round()) as u8,
                ]),
            );
        }
    }
    out
}

/// Decode a cover to RGB and shrink it to fit `side`, Pillow's two passes in
/// the same order: integer box-reduce first, then Lanczos3.
pub fn thumbnail(path: &std::path::Path, side: u32) -> Result<RgbImage, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| format!("cannot open cover: {e}"))?
        .decode()
        .map_err(|e| format!("cannot decode cover: {e}"))?
        .into_rgb8();
    let (w, h) = img.dimensions();
    let (tw, th) = thumbnail_size(w, h, side);
    if (tw, th) == (w, h) {
        return Ok(img);
    }
    // Pillow's resize pre-reduces by int(dim/target/reducing_gap), per axis.
    let fx = (w as f64 / tw as f64 / 2.0) as u32;
    let fy = (h as f64 / th as f64 / 2.0) as u32;
    let pre = if fx > 1 || fy > 1 {
        box_reduce(&img, fx.max(1), fy.max(1))
    } else {
        img
    };
    Ok(image::imageops::resize(
        &pre,
        tw,
        th,
        image::imageops::FilterType::Lanczos3,
    ))   
}

/// Lloyd k-means over an OKLab sample, 30 fixed iterations, seeded init.
pub fn kmeans(sample: &[[f32; 3]], k: usize, seed: u64, init: Option<&[[f64; 3]]>) -> Vec<Cluster> {
    let n = sample.len().max(1);
    let k = k.min(n).max(1);
    let mut cent: Vec<[f32; 3]> = match init {
        Some(given) => given
            .iter()
            .take(k)
            .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32])
            .collect(),
        None => {
            let mut rng = ChaCha8Rng::seed_from_u64(seed);
            let mut idx: Vec<usize> = (0..sample.len()).collect();
            idx.shuffle(&mut rng);
            idx.iter().take(k).map(|&i| sample[i]).collect()
        }
    };
    while cent.len() < k {
        cent.push(cent[0]);
    }
    let mut assign = vec![0usize; sample.len()];
    for _ in 0..30 {
        for (j, px) in sample.iter().enumerate() {
            let mut best = 0;
            let mut best_d = f32::INFINITY;
            for (i, c) in cent.iter().enumerate() {
                let d = (px[0] - c[0]).powi(2) + (px[1] - c[1]).powi(2) + (px[2] - c[2]).powi(2);
                if d < best_d {
                    best_d = d;
                    best = i;
                }
            }
            assign[j] = best;
        }
        for (i, c) in cent.iter_mut().enumerate() {
            let mut sum = [0f64; 3];
            let mut count = 0usize;
            for (j, px) in sample.iter().enumerate() {
                if assign[j] == i {
                    sum[0] += px[0] as f64;
                    sum[1] += px[1] as f64;
                    sum[2] += px[2] as f64;
                    count += 1;
                }
            }
            if count > 0 {
                *c = [
                    (sum[0] / count as f64) as f32,
                    (sum[1] / count as f64) as f32,
                    (sum[2] / count as f64) as f32,
                ];
            }
        }
    }
    let mut counts = vec![0usize; k];
    for &a in &assign {
        counts[a] += 1;
    }
    cent.iter()
        .enumerate()
        .map(|(i, c)| {
            let (l, a, b) = (c[0] as f64, c[1] as f64, c[2] as f64);
            Cluster {
                share: counts[i] as f64 / sample.len() as f64,
                l,
                c: a.hypot(b),
                hue: (b.atan2(a).to_degrees() + 360.0) % 360.0,
                hex: as_hex(to_rgb(*c)),
            }
        })
        .collect()
}

/// The cover's palette as `k` clusters in OKLab, thumbnail first.
pub fn clusters(path: &std::path::Path, k: usize, seed: u64) -> Result<Vec<Cluster>, String> {
    let thumb = thumbnail(path, 96)?;
    let sample: Vec<[f32; 3]> = thumb
        .pixels()
        .map(|p| {
            let f = p.0;
            to_oklab([
                f[0] as f32 / 255.0,
                f[1] as f32 / 255.0,
                f[2] as f32 / 255.0,
            ])
        })
        .collect();
    Ok(kmeans(&sample, k, seed, None))
}

pub fn hue_gap(a: f64, b: f64) -> f64 {
    let d = ((a - b) % 360.0).abs();
    d.min(360.0 - d)
}

fn band_hue(cl: &[Cluster], taken: &[usize], band: (f64, f64)) -> Option<f64> {
    let (lo, hi) = band;
    let mut found: Option<&Cluster> = None;
    for (i, c) in cl.iter().enumerate() {
        if taken.contains(&i) || c.c < 0.02 {
            continue;
        }
        let inside = if lo <= hi {
            lo <= c.hue && c.hue <= hi
        } else {
            c.hue >= lo || c.hue <= hi
        };
        if !inside {
            continue;
        }
        let score = c.share * c.c;
        if found.map(|f: &Cluster| score > f.share * f.c).unwrap_or(true) {
            found = Some(c);
        }
    }
    found.map(|c| c.hue)
}

pub fn separate(hue: f64, taken: &[f64], minimum: f64, prefer: f64) -> f64 {
    for direction in [prefer, -prefer] {
        let (mut candidate, mut step) = (hue, 0.0);
        while step < 360.0 && taken.iter().any(|&t| hue_gap(candidate, t) < minimum) {
            step += 10.0;
            candidate = (candidate + direction * 10.0) % 360.0;
            if candidate < 0.0 {
                candidate += 360.0;
            }
        }
        if !taken.iter().any(|&t| hue_gap(candidate, t) < minimum) {
            return candidate;
        }
    }
    hue
}

#[derive(Clone, Debug)]
pub struct Roles {
    pub hue_dark: Option<f64>,
    pub tint: f64,
    pub accent: Option<usize>,
    pub hue_accent: Option<f64>,
    pub hue_blocked: Option<f64>,
    pub hue_working: Option<f64>,
    pub hue_done: Option<f64>,
}

pub fn backdrop(cl: &[Cluster]) -> (Option<f64>, f64) {
    let dark: Vec<&Cluster> = cl.iter().filter(|c| c.l < 0.38).collect();
    let pool: Vec<&Cluster> = if dark.is_empty() {
        let mut sorted: Vec<&Cluster> = cl.iter().collect();
        sorted.sort_by(|a, b| a.l.partial_cmp(&b.l).unwrap());
        sorted.into_iter().take((cl.len() / 3).max(1)).collect()
    } else {
        dark
    };
    // Mean of chroma vectors, never of angles: angles average to colours
    // the picture never had, and a zero-length mean has no direction.
    let mut weight: f64 = pool.iter().map(|c| c.share).sum();
    if weight == 0.0 {
        weight = 1.0;
    }
    let (mut a, mut b) = (0.0, 0.0);
    for c in &pool {
        a += c.share * c.c * c.hue.to_radians().cos();
        b += c.share * c.c * c.hue.to_radians().sin();
    }
    let (a, b) = (a / weight, b / weight);
    let chroma = a.hypot(b);
    let hue = if chroma >= NO_HUE {
        Some((b.atan2(a).to_degrees() + 360.0) % 360.0)
    } else {
        None
    };
    (hue, chroma)
}

pub fn roles(cl: &[Cluster]) -> Roles {
    let (hue_dark, chroma_dark) = backdrop(cl);
    let mids: Vec<usize> = cl
        .iter()
        .enumerate()
        .filter(|(_, c)| 0.45 < c.l && c.l < 0.9 && c.c > 0.05)
        .map(|(i, _)| i)
        .collect();
    let coloured: Vec<usize> = cl
        .iter()
        .enumerate()
        .filter(|(_, c)| c.c > 0.02)
        .map(|(i, _)| i)
        .collect();
    let pool = if mids.is_empty() { coloured } else { mids };
    let accent = pool
        .iter()
        .max_by(|&&a, &&b| {
            (cl[a].share * cl[a].c)
                .partial_cmp(&(cl[b].share * cl[b].c))
                .unwrap()
        })
        .copied();
    let taken: Vec<usize> = accent.into_iter().collect();
    Roles {
        hue_dark,
        tint: (chroma_dark / TINT_CHROMA).min(1.0),
        accent,
        hue_accent: accent.map(|i| cl[i].hue),
        hue_blocked: band_hue(cl, &taken, (340.0, 40.0)),
        hue_working: band_hue(cl, &taken, (40.0, 105.0)),
        hue_done: band_hue(cl, &taken, (105.0, 180.0)),
    }
}

pub fn floors(base: Option<&serde_json::Value>) -> Vec<(&'static str, f64)> {
    const ROLES: [&str; 6] = [
        "foreground",
        "muted",
        "accent",
        "blocked",
        "working",
        "done",
    ];
    match base {
        None => ROLES
            .iter()
            .map(|&r| {
                (
                    r,
                    match r {
                        "foreground" => 7.0,
                        "muted" => 3.0,
                        _ => 4.5,
                    },
                )
            })
            .collect(),
        Some(b) => {
            let bg = b.get("background").and_then(|v| v.as_str()).unwrap_or("#000000");
            ROLES
                .iter()
                .map(|&r| {
                    let colour = b
                        .get("colors")
                        .and_then(|c| c.get(r))
                        .and_then(|v| v.as_str())
                        .or_else(|| b.get(r).and_then(|v| v.as_str()));
                    match colour {
                        Some(c) => (r, contrast(c, bg) * 1.03),
                        None => (r, 4.5),
                    }
                })
                .collect()
        }
    }
}

pub fn fitted(lum: f64, chroma: f64, hue: f64, floor: f64, bg: &str) -> String {
    let (mut level, mut colour) = (lum, as_hex(lch(lum, chroma, hue)));
    while contrast(&colour, bg) < floor && level < 0.95 {
        level = (level + 0.01).min(0.95);
        colour = as_hex(lch(level, chroma, hue));
    }
    colour
}

fn fallback_hue(role: &str) -> f64 {
    match role {
        "accent" => 250.0,
        "blocked" => 25.0,
        "working" => 55.0,
        "done" => 140.0,
        "magenta" => 305.0,
        "cyan" => 215.0,
        _ => 0.0,
    }
}

pub fn own_colour(base: Option<&serde_json::Value>, role: &str) -> (f64, f64, f64) {
    let mut value: Option<String> = None;
    if let Some(b) = base {
        value = b
            .get("colors")
            .and_then(|c| c.get(role))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                b.get(role)
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });
        if value.is_none() {
            let idx = match role {
                "magenta" => Some(5),
                "cyan" => Some(6),
                _ => None,
            };
            if let Some(i) = idx {
                value = b
                    .get("ansi")
                    .and_then(|a| a.get(i))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
        }
    }
    match value {
        Some(v) => oklch(&v),
        None => (0.700, 0.130, fallback_hue(role)),
    }
}

pub fn give_way(hue: Option<f64>, borrowed: f64, taken: &[f64], prefer: f64) -> f64 {
    separate(hue.unwrap_or(borrowed), taken, 28.0, prefer)
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub background: String,
    pub foreground: String,
    pub selection: String,
    pub cursor: String,
    pub ansi: Vec<String>,
    /// Ordered, matching the reference's insertion order.
    pub colors: Vec<(String, String)>,
}

impl Theme {
    pub fn color(&self, role: &str) -> &str {
        self.colors
            .iter()
            .find(|(k, _)| k == role)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }
}

// The winning cluster's lightness/chroma travel beside the roles, since the
// caller owns the cluster list and the roles only carry the winning index.
pub fn build_theme(
    r: &Roles,
    base: Option<&serde_json::Value>,
    accent_lc: Option<(f64, f64)>,
) -> Theme {
    let need: std::collections::HashMap<&str, f64> = floors(base).into_iter().collect();
    let floor = |role: &str| *need.get(role).unwrap_or(&4.5);
    let hue = r.hue_dark.unwrap_or(0.0);
    let tint = r.tint;
    let own = |role: &str| own_colour(base, role);
    let accent_l = match accent_lc {
        Some((l, _)) => l.clamp(0.62, 0.80),
        None => own("accent").0,
    };
    let accent_c = match accent_lc {
        Some((_, c)) => c.clamp(0.10, 0.16),
        None => own("accent").1,
    };
    let hue_accent = r.hue_accent.unwrap_or_else(|| own("accent").2);
    let hue_blocked = give_way(r.hue_blocked, own("blocked").2, &[hue_accent], -1.0);
    let hue_working = give_way(
        r.hue_working,
        own("working").2,
        &[hue_accent, hue_blocked],
        1.0,
    );
    let hue_done = give_way(
        r.hue_done,
        own("done").2,
        &[hue_accent, hue_blocked, hue_working],
        1.0,
    );
    let bg = as_hex(lch(0.225, 0.025 * tint, hue));
    let mut colors: Vec<(String, String)> = vec![
        ("background".into(), bg.clone()),
        (
            "surface".into(),
            as_hex(lch(0.205, 0.020 * tint, hue)),
        ),
        (
            "popover".into(),
            as_hex(lch(0.205, 0.020 * tint, hue)),
        ),
        ("raised".into(), as_hex(lch(0.265, 0.030 * tint, hue))),
        ("hover".into(), as_hex(lch(0.265, 0.030 * tint, hue))),
        ("border".into(), as_hex(lch(0.265, 0.030 * tint, hue))),
        ("input".into(), as_hex(lch(0.320, 0.035 * tint, hue))),
        (
            "foreground".into(),
            fitted(0.850, 0.055 * tint, hue, floor("foreground"), &bg),
        ),
        (
            "muted".into(),
            fitted(0.560, 0.065 * tint, hue, floor("muted"), &bg),
        ),
        (
            "accent".into(),
            fitted(accent_l, accent_c, hue_accent, floor("accent"), &bg),
        ),
        (
            "selection".into(),
            as_hex(lch(0.320, 0.060 * tint, hue_accent)),
        ),
        (
            "working".into(),
            fitted(0.780, 0.135, hue_working, floor("working"), &bg),
        ),
        (
            "blocked".into(),
            fitted(0.660, 0.170, hue_blocked, floor("blocked"), &bg),
        ),
        (
            "done".into(),
            fitted(0.760, 0.120, hue_done, floor("done"), &bg),
        ),
    ];
    let find = |colors: &Vec<(String, String)>, k: &str| {
        colors.iter().find(|(kk, _)| kk == k).unwrap().1.clone()
    };
    let (muted_v, bg_v) = (find(&colors, "muted"), find(&colors, "background"));
    colors.push(("dim".into(), muted_v.clone()));
    colors.push(("idle".into(), muted_v.clone()));
    colors.push(("unknown".into(), muted_v));
    colors.push(("accent_foreground".into(), bg_v));
    let get = |k: &str| find(&colors, k);

    let taken = vec![hue, hue_accent, hue_blocked, hue_working, hue_done];
    let mut slots = [0.0f64; 8];
    slots[0] = hue;
    slots[1] = hue_blocked;
    slots[2] = hue_done;
    slots[3] = hue_working;
    slots[4] = hue_accent;
    slots[5] = separate(own("magenta").2, &taken, 28.0, -1.0);
    slots[6] = separate(own("cyan").2, &taken, 28.0, -1.0);
    let mut ansi = Vec::with_capacity(16);
    for slot in 0..16 {
        if slot == 0 {
            ansi.push(as_hex(lch(0.180, 0.020 * tint, hue)));
        } else if slot == 7 {
            ansi.push(as_hex(lch(0.780, 0.030 * tint, hue)));
        } else if slot == 8 {
            ansi.push(as_hex(lch(0.330, 0.050 * tint, hue)));
        } else if slot == 15 {
            ansi.push(as_hex(lch(0.900, 0.030 * tint, hue)));
        } else {
            let lowered = (9..=14).contains(&slot);
            ansi.push(as_hex(lch(
                if lowered { 0.780 } else { 0.680 },
                if lowered { 0.160 } else { 0.150 },
                slots[(slot % 8) as usize],
            )));
        }
    }
    Theme {
        background: colors[0].1.clone(),
        foreground: get("foreground"),
        selection: get("selection"),
        cursor: get("foreground"),
        ansi,
        colors,
    }
}

#[derive(Clone, Debug)]
pub struct RoleRow {
    pub role: String,
    pub colour: String,
    pub contrast: f64,
    pub floor: f64,
    pub ok: bool,
}

pub fn report(theme: &Theme, base: Option<&serde_json::Value>) -> Vec<RoleRow> {
    let need: std::collections::HashMap<&str, f64> = floors(base).into_iter().collect();
    ["foreground", "muted", "accent", "blocked", "working", "done"]
        .iter()
        .map(|&role| {
            let colour = theme.color(role).to_string();
            let ratio = contrast(&colour, &theme.background);
            let need_v = *need.get(role).unwrap_or(&4.5);
            RoleRow {
                role: role.to_string(),
                colour,
                contrast: (ratio * 100.0).round_ties_even() / 100.0,
                floor: (need_v * 100.0).round_ties_even() / 100.0,
                ok: ratio >= need_v,
            }
        })
        .collect()
}

// ---- the wallpaper --------------------------------------------------------

/// The base grid, measured once, in a form that does not depend on the base's pixel height.
///
/// Every row coordinate here is a **fraction of the height** (`0.0..=1.0`), never a row index: the
/// base is 2560 × 1440 and the window is not, so a row index would have to be rescaled by hand and
/// would be wrong the moment two sizes disagree. Only `pitch` and `offset` stay in pixels — they are
/// the grid's integer spacing, re-derived from the target height before painting.
#[derive(Clone, Debug)]
pub struct Model {
    pub width: u32,
    pub height: u32,
    /// Stop heights as fractions of `height`, ascending: the ramp's control points.
    pub stops_y: Vec<f64>,
    pub stops_c: Vec<[f32; 3]>,
    pub flat: [f32; 3],
    /// Where the grid ends, as a fraction of `height`.
    pub horizon: f64,
    pub pitch: i64,
    pub offset: i64,
    /// One additive delta per grid line above the horizon, in line order.
    pub dh: Vec<[f32; 3]>,
    /// Additive vertical-grid deltas, indexed by fraction of the measured height:
    /// entry `i` of `n` covers rows `i/n .. (i+1)/n` of whatever height is being painted.
    pub dv: Vec<[f32; 3]>,
}

pub fn load_wallpaper(path: &std::path::Path) -> Result<(Vec<f32>, u32, u32), String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| format!("cannot open wallpaper: {e}"))?
        .decode()
        .map_err(|e| format!("cannot decode wallpaper: {e}"))?
        .into_rgb8();
    let (w, h) = img.dimensions();
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for p in img.pixels() {
        px.push(p.0[0] as f32);
        px.push(p.0[1] as f32);
        px.push(p.0[2] as f32);
    }
    Ok((px, w, h))
}

fn median_int(mut v: Vec<i64>) -> i64 {
    v.sort_unstable();
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (((v[n / 2 - 1] + v[n / 2]) as f64) / 2.0) as i64
    }
}

pub fn fit_wallpaper(px: &[f32], width: u32, height: u32) -> Model {
    let (w, h) = (width as usize, height as usize);
    let mut luma = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            luma[y * w + x] =
                px[i] * 0.2126 + px[i + 1] * 0.7152 + px[i + 2] * 0.0722;
        }
    }
    let rows: Vec<i64> = (0..h)
        .filter(|&y| {
            let n = (0..w).filter(|&x| luma[y * w + x] > 13.0).count();
            n as f64 / w as f64 > 0.5
        })
        .map(|y| y as i64)
        .collect();
    let cols: Vec<i64> = (0..w)
        .filter(|&x| {
            let n = (0..h).filter(|&y| luma[y * w + x] > 13.0).count();
            n as f64 / h as f64 > 0.2
        })
        .map(|x| x as i64)
        .collect();
    let (mut pitch, mut offset) = (PITCH, OFFSET);
    if rows.len() > 1 {
        let diffs: Vec<i64> = rows.windows(2).map(|w| w[1] - w[0]).collect();
        pitch = median_int(diffs);
        offset = rows[0];
    }
    let grid_rows: Vec<i64> = {
        let mut v = Vec::new();
        let mut y = offset;
        while y < height as i64 {
            v.push(y);
            y += pitch;
        }
        v
    };
    // Grid columns from the first bright column, like the reference.
    let grid_cols: Vec<i64> = {
        let mut v = Vec::new();
        let mut x = *cols.first().unwrap_or(&0);
        while x < width as i64 {
            v.push(x);
            x += pitch;
        }
        v
    };
    let gap_rows: Vec<i64> = (0..height as i64)
        .filter(|&y| ((y - offset) % pitch + pitch) % pitch != 0)
        .collect();
    // Per gap row, the mean over x.
    let mut base: Vec<[f32; 3]> = Vec::with_capacity(gap_rows.len());
    for &y in &gap_rows {
        let (mut sr, mut sg, mut sb) = (0f64, 0f64, 0f64);
        for x in 0..w {
            let i = ((y as usize) * w + x) * 3;
            sr += px[i] as f64;
            sg += px[i + 1] as f64;
            sb += px[i + 2] as f64;
        }
        base.push([
            (sr / w as f64) as f32,
            (sg / w as f64) as f32,
            (sb / w as f64) as f32,
        ]);
    }
    let row_mean = |y: i64| -> [f64; 3] {
        let (mut sr, mut sg, mut sb) = (0f64, 0f64, 0f64);
        for x in 0..w {
            let i = ((y as usize) * w + x) * 3;
            sr += px[i] as f64;
            sg += px[i + 1] as f64;
            sb += px[i + 2] as f64;
        }
        [sr / w as f64, sg / w as f64, sb / w as f64]
    };
    let mut dh: Vec<[f32; 3]> = Vec::new();
    for &y in &grid_rows {
        if y >= 4 {
            let a = row_mean(y);
            let b = row_mean(y - 4);
            dh.push([
                (a[0] - b[0]) as f32,
                (a[1] - b[1]) as f32,
                (a[2] - b[2]) as f32,
            ]);
        }
    }
    let alive: Vec<usize> = dh
        .iter()
        .enumerate()
        .filter(|(_, d)| d[0].max(d[1]).max(d[2]) > 0.5)
        .map(|(i, _)| i)
        .collect();
    // Literal transcription of the reference indexing (grid_rows[4 + last]).
    let horizon = match alive.last() {
        Some(&last) => grid_rows.get(4 + last).map(|&g| g + pitch).unwrap_or(height as i64),
        None => height as i64,
    };
    let flat = {
        let mut sel: Vec<[f32; 3]> = Vec::new();
        for (k, &y) in gap_rows.iter().enumerate() {
            if y >= horizon {
                sel.push(base[k]);
            }
        }
        if sel.is_empty() {
            *base.last().unwrap_or(&[0.0, 0.0, 0.0])
        } else {
            let n = sel.len() as f64;
            let (mut sr, mut sg, mut sb) = (0f64, 0f64, 0f64);
            for s in &sel {
                sr += s[0] as f64;
                sg += s[1] as f64;
                sb += s[2] as f64;
            }
            [(sr / n) as f32, (sg / n) as f32, (sb / n) as f32]
        }
    };
    let x0 = *grid_cols.first().unwrap_or(&0);
    let mut dv: Vec<[f32; 3]> = Vec::with_capacity(h);
    for y in 0..h {
        let i = (y * w + x0.max(0) as usize) * 3;
        let j = (y * w + (x0 - 2).max(0) as usize) * 3;
        dv.push([px[i] - px[j], px[i + 1] - px[j + 1], px[i + 2] - px[j + 2]]);
    }
    Model {
        width,
        height,
        // Stops and the horizon are stored as fractions of the height: the same model then paints
        // the same ramp at any size, and at the base's own size the fractions divide back out.
        stops_y: gap_rows.iter().map(|&y| y as f64 / h as f64).collect(),
        stops_c: base,
        flat,
        horizon: horizon as f64 / h as f64,
        pitch,
        offset,
        dh,
        dv,
    }
}

/// A row bound from a fraction of the height, rounded so the base's own size reproduces itself.
fn row_bound(fraction: f64, h: usize) -> usize {
    ((fraction * h as f64).round() as i64).clamp(0, h as i64) as usize
}

fn interp(ys: usize, xp: &[f64], fp: &[f32], right: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(ys);
    for y in 0..ys {
        let x = y as f64 / ys as f64;
        if x <= xp[0] {
            out.push(fp[0]);
            continue;
        }
        if x >= xp[xp.len() - 1] {
            // np.interp with right=flat past the last stop.
            out.push(right);
            continue;
        }
        let mut k = 0;
        while k + 1 < xp.len() && xp[k + 1] < x {
            k += 1;
        }
        let t = ((x - xp[k]) / (xp[k + 1] - xp[k])) as f32;
        out.push(fp[k] + t * (fp[k + 1] - fp[k]));
    }
    out
}

/// The ramp's own 3-row rhythm, removed: a 7-tap binomial (radius 3), unity DC gain.
///
/// The base's gradient oscillates by 3-4 codes every few rows. Painting at another height
/// compresses that to a ~3-row sawtooth across the full width, which the eye reads as flat
/// terraces with hard cliffs — the "visible bit depth". `(cos w/2)^6` is 1/64 at a 3-row period
/// and exactly 1 at DC, so this nulls the sawtooth and leaves the ramp's brightness alone.
/// Only rows `0..end` are filtered (clamped at both ends), so the flat field below the horizon
/// and the plateau's colour are untouched. The grid is added after this and is never blurred.
fn smooth_ramp(col: &mut [f32], end: usize) {
    const K: [f32; 7] = [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0];
    let end = end.min(col.len());
    if end < 4 {
        return; // no ramp to speak of
    }
    let src = col[..end].to_vec();
    for (y, out) in col.iter_mut().enumerate().take(end) {
        let mut acc = 0.0f32;
        for (j, w) in K.iter().enumerate() {
            let i = (y as i64 + j as i64 - 3).clamp(0, end as i64 - 1) as usize;
            acc += src[i] * w;
        }
        *out = acc / 64.0;
    }
}

pub fn paint_wallpaper(model: &Model) -> Vec<f32> {
    let (w, h) = (model.width as usize, model.height as usize);
    let mut img = vec![0f32; w * h * 3];
    let end = row_bound(model.horizon, h);
    for c in 0..3 {
        let fp: Vec<f32> = model.stops_c.iter().map(|s| s[c]).collect();
        let mut col = interp(h, &model.stops_y, &fp, model.flat[c]);
        smooth_ramp(&mut col, end); // the ramp only: the grid deltas below stay sharp
        for y in 0..h {
            for x in 0..w {
                img[(y * w + x) * 3 + c] = col[y];
            }
        }
    }
    // Additive grid deltas: one per grid line, walking the grid at this model's own integer pitch.
    // A line at `offset + k * pitch` takes delta `k`, which is what the base's absolute rows meant
    // (`floor(y / pitch)` equals `k` while `offset < pitch`) — so this is the same picture at the
    // base's size and a sane one at any other.
    if !model.dh.is_empty() {
        let last = model.dh.len() as i64 - 1;
        let stop = row_bound(model.horizon, h) as i64;
        let pitch = model.pitch.max(1);
        let mut y = model.offset;
        while y < model.height as i64 {
            if y >= stop {
                break;
            }
            let d = model.dh[((y - model.offset) / pitch).clamp(0, last) as usize];
            for x in 0..w {
                let i = ((y as usize) * w + x) * 3;
                img[i] += d[0];
                img[i + 1] += d[1];
                img[i + 2] += d[2];
            }
            y += pitch;
        }
    }
    // The vertical deltas are indexed by fraction of the measured height, so a row at `y / h` of
    // this image reads the entry that covered the same height in the base. `y * n / h` is `y` when
    // `h == n`, which keeps the base's own painting identical.
    let n = model.dv.len().max(1) as i64;
    let mut x = model.offset;
    while x < model.width as i64 {
        for y in 0..end {
            let d = model.dv[((y as i64 * n / h as i64).clamp(0, n - 1)) as usize];
            let i = (y * w + x as usize) * 3;
            img[i] += d[0];
            img[i + 1] += d[1];
            img[i + 2] += d[2];
        }
        x += model.pitch;
    }
    for v in img.iter_mut() {
        *v = v.clamp(0.0, 255.0);
    }
    img
}

pub fn recolor_model(model: &Model, hue: Option<f64>, target_hex: &str) -> Model {
    let lab: Vec<[f32; 3]> = model
        .stops_c
        .iter()
        .map(|s| to_oklab([s[0] / 255.0, s[1] / 255.0, s[2] / 255.0]))
        .collect();
    let l: Vec<f32> = lab.iter().map(|c| c[0]).collect();
    let chroma: Vec<f32> = lab
        .iter()
        .map(|c| c[1].hypot(c[2]))
        .collect();
    let tail = (l.len() * 85 / 100)..l.len();
    let flat_l = tail.clone().map(|i| l[i] as f64).sum::<f64>() / tail.len().max(1) as f64;
    let flat_c = tail
        .clone()
        .map(|i| chroma[i] as f64)
        .sum::<f64>()
        / tail.len().max(1) as f64;
    let flat_c = flat_c.max(1e-4);
    let target = to_oklab(hex_to_rgb(target_hex));
    let target_c = (target[1].hypot(target[2])) as f64;
    let scale = (2.0f64).min((0.2f64).max(target_c / flat_c));
    let rad = hue.map(|h| h.to_radians());
    let turn = |lum: f32, a: f32, b: f32| -> [f32; 3] {
        let mag = (a.hypot(b) as f64 * scale) as f32;
        let angle = match rad {
            Some(r) => r,
            None => (b as f64).atan2(a as f64),
        };
        let lnew = ((lum as f64) + (target[0] as f64 - flat_l)).clamp(0.0, 1.0) as f32;
        let rgb = to_rgb([
            lnew,
            (mag as f64 * angle.cos()) as f32,
            (mag as f64 * angle.sin()) as f32,
        ]);
        [rgb[0] * 255.0, rgb[1] * 255.0, rgb[2] * 255.0]
    };
    let mut stops_c = Vec::with_capacity(lab.len());
    for i in 0..lab.len() {
        let c = turn(l[i], lab[i][1], lab[i][2]);
        stops_c.push([c[0].clamp(0.0, 255.0), c[1].clamp(0.0, 255.0), c[2].clamp(0.0, 255.0)]);
    }
    let flat_lab = to_oklab([
        model.flat[0] / 255.0,
        model.flat[1] / 255.0,
        model.flat[2] / 255.0,
    ]);
    let fc = turn(flat_lab[0], flat_lab[1], flat_lab[2]);
    Model {
        stops_y: model.stops_y.clone(),
        stops_c,
        flat: [
            fc[0].clamp(0.0, 255.0),
            fc[1].clamp(0.0, 255.0),
            fc[2].clamp(0.0, 255.0),
        ],
        width: model.width,
        height: model.height,
        horizon: model.horizon,
        pitch: model.pitch,
        offset: model.offset,
        dh: model.dh.clone(),
        dv: model.dv.clone(),
    }
}

// ---- hashing --------------------------------------------------------------

/// Lowercase hex SHA-1 of bytes, first 12 chars — the wallpaper/cover digest.
pub fn sha1_hex12(bytes: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(bytes);
    hex::encode(h.finalize())[..12].to_string()
}

// ---- the pi theme ---------------------------------------------------------

pub fn rgb_of(value: &str) -> Option<(u8, u8, u8)> {
    let mut v = value.strip_prefix('#').unwrap_or(value).to_string();
    if v.len() == 3 {
        v = v.chars().flat_map(|c| [c, c]).collect();
    }
    if v.len() != 6 {
        return None;
    }
    Some((
        u8::from_str_radix(&v[0..2], 16).ok()?,
        u8::from_str_radix(&v[2..4], 16).ok()?,
        u8::from_str_radix(&v[4..6], 16).ok()?,
    ))
}

pub fn hex_of(rgb: (f64, f64, f64)) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (rgb.0.round_ties_even() as i64).clamp(0, 255),
        (rgb.1.round_ties_even() as i64).clamp(0, 255),
        (rgb.2.round_ties_even() as i64).clamp(0, 255),
    )
}

pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (start, end) = match (rgb_of(a), rgb_of(b)) {
        (Some(s), Some(e)) => (s, e),
        _ => return a.to_string(),
    };
    hex_of((
        start.0 as f64 + (end.0 as f64 - start.0 as f64) * t,
        start.1 as f64 + (end.1 as f64 - start.1 as f64) * t,
        start.2 as f64 + (end.2 as f64 - start.2 as f64) * t,
    ))
}

pub fn pi_theme(palette: &Theme) -> serde_json::Value {
    let c = |k: &str| palette.color(k).to_string();
    let ansi = |i: usize, fallback: &str| {
        palette
            .ansi
            .get(i)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    };
    let bg = or_nonempty(&c("background"), &palette.background);
    let foreground = or_nonempty(&c("foreground"), &palette.foreground);
    let accent = or_nonempty(&c("accent"), "#7aa2f7");
    let surface = or_nonempty(&c("surface"), &mix(&bg, &foreground, 0.04));
    let muted = or_nonempty(&c("muted"), &mix(&foreground, &bg, 0.45));
    let dim = or_nonempty(&c("dim"), &mix(&foreground, &bg, 0.65));
    let border = or_nonempty(&c("border"), &mix(&bg, &foreground, 0.18));
    let success = or_nonempty(&c("done"), "#9ece6a");
    let error = or_nonempty(&c("blocked"), "#f7768e");
    let warning = or_nonempty(&c("working"), "#e0af68");
    let selection = or_nonempty(&c("selection"), &palette.selection);
    let selection = or_nonempty(
        &selection,
        &mix(&bg, &accent, 0.28),
    );

    let darker = mix(&bg, "#000000", 0.45);
    let bright = mix(&foreground, "#ffffff", 0.35);
    let accent_deep = mix(&accent, &bg, 0.42);
    let cyan = ansi(14, &ansi(6, &accent));
    let teal = ansi(6, &cyan);
    let purple = ansi(5, &accent);
    let orange = ansi(9, &ansi(3, &warning));
    let blue = ansi(12, &ansi(4, &cyan));
    let input_bg = mix(&bg, &foreground, 0.06);

    let mut colors = serde_json::Map::new();
    let mut put = |k: &str, v: String| {
        colors.insert(k.to_string(), serde_json::Value::String(v));
    };
    put("accent", accent.clone());
    put("border", border.clone());
    put("borderAccent", accent.clone());
    put("borderMuted", darker.clone());
    put("success", success.clone());
    put("error", error.clone());
    put("warning", warning.clone());
    put("muted", muted.clone());
    put("dim", dim.clone());
    put("text", foreground.clone());
    put("thinkingText", muted.clone());
    put("selectedBg", selection.clone());
    put("scrollbarTrack", darker.clone());
    put("scrollbarThumb", border.clone());
    put("searchMatchBg", accent_deep.clone());
    put("searchMatchText", bright.clone());
    put("userMessageBg", surface.clone());
    put("userMessageText", foreground.clone());
    put("customMessageBg", input_bg.clone());
    put("customMessageText", foreground.clone());
    put("customMessageLabel", accent.clone());
    put("toolPendingBg", input_bg.clone());
    put("toolSuccessBg", mix(&surface, &success, 0.14));
    put("toolErrorBg", mix(&surface, &error, 0.16));
    put("toolTitle", bright.clone());
    put("toolOutput", muted.clone());
    put("mdHeading", accent.clone());
    put("mdLink", cyan.clone());
    put("mdLinkUrl", dim.clone());
    put("mdCode", teal.clone());
    put("mdCodeBlock", foreground.clone());
    put("mdCodeBlockBorder", border.clone());
    put("mdQuote", muted.clone());
    put("mdQuoteBorder", accent_deep.clone());
    put("mdHr", border.clone());
    put("mdListBullet", cyan.clone());
    put("toolDiffAdded", success.clone());
    put("toolDiffRemoved", error.clone());
    put("toolDiffContext", dim.clone());
    put("syntaxComment", dim.clone());
    put("syntaxKeyword", purple.clone());
    put("syntaxFunction", accent.clone());
    put("syntaxVariable", bright.clone());
    put("syntaxString", success.clone());
    put("syntaxNumber", orange.clone());
    put("syntaxType", cyan.clone());
    put("syntaxOperator", blue.clone());
    put("syntaxPunctuation", muted.clone());
    put("thinkingOff", darker.clone());
    put("thinkingMinimal", dim.clone());
    put("thinkingLow", accent_deep.clone());
    put("thinkingMedium", accent.clone());
    put("thinkingHigh", cyan.clone());
    put("thinkingXhigh", purple.clone());
    put("thinkingMax", warning.clone());
    put("bashMode", success.clone());

    let mut export = serde_json::Map::new();
    export.insert("pageBg".into(), serde_json::Value::String(darker));
    export.insert("cardBg".into(), serde_json::Value::String(bg));
    export.insert("infoBg".into(), serde_json::Value::String(selection));

    let mut doc = serde_json::Map::new();
    doc.insert(
        "$schema".into(),
        serde_json::Value::String("https://pi.dev/schemas/theme.schema.json".into()),
    );
    doc.insert(
        "name".into(),
        serde_json::Value::String(PI_THEME_NAME.into()),
    );
    doc.insert("appearance".into(), serde_json::Value::String("dark".into()));
    doc.insert("colors".into(), serde_json::Value::Object(colors));
    doc.insert("export".into(), serde_json::Value::Object(export));
    serde_json::Value::Object(doc)
}

fn or_nonempty(v: &str, fallback: &str) -> String {
    if v.is_empty() {
        fallback.to_string()
    } else {
        v.to_string()
    }
}

pub fn write_pi_theme(
    palette: &Theme,
    explicit_dir: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let raw = explicit_dir.map(|s| s.to_string()).or_else(|| {
        std::env::var("PI_CODING_AGENT_DIR")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let base = match raw {
        Some(r) => std::path::PathBuf::from(r),
        None => dirs_home().join(".pi").join("agent"),
    };
    let target = base.join("themes").join(format!("{PI_THEME_NAME}.json"));
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot make pi themes dir: {e}"))?;
    }
    let text = serde_json::to_string_pretty(&pi_theme(palette)).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&target, text).map_err(|e| format!("cannot write pi theme: {e}"))?;
    Ok(target)
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

// ---- JSON outputs ---------------------------------------------------------

pub fn theme_json(theme: &Theme) -> serde_json::Value {
    let mut top = serde_json::Map::new();
    top.insert(
        "background".into(),
        serde_json::Value::String(theme.background.clone()),
    );
    top.insert(
        "foreground".into(),
        serde_json::Value::String(theme.foreground.clone()),
    );
    top.insert(
        "selection".into(),
        serde_json::Value::String(theme.selection.clone()),
    );
    top.insert(
        "cursor".into(),
        serde_json::Value::String(theme.cursor.clone()),
    );
    top.insert(
        "ansi".into(),
        serde_json::Value::Array(
            theme
                .ansi
                .iter()
                .map(|c| serde_json::Value::String(c.clone()))
                .collect(),
        ),
    );
    let mut colors = serde_json::Map::new();
    for (k, v) in &theme.colors {
        colors.insert(k.clone(), serde_json::Value::String(v.clone()));
    }
    top.insert("colors".into(), serde_json::Value::Object(colors));
    serde_json::Value::Object(top)
}

pub fn write_theme_file(theme: &Theme, path: &std::path::Path) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&theme_json(theme)).map_err(|e| e.to_string())? + "\n";
    std::fs::write(path, text).map_err(|e| format!("cannot write theme: {e}"))?;
    Ok(())
}

mod hex {
    pub fn encode(bytes: impl AsRef<[u8]>) -> String {
        bytes
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

// ---- entry (mirrors `pywal.py:main`) --------------------------------------

pub struct GenerateOutput {
    pub payload: serde_json::Value,
    pub theme_path: std::path::PathBuf,
    pub wallpaper_path: std::path::PathBuf,
    pub pi_theme: Option<std::path::PathBuf>,
}

pub fn load_base_theme(app_home: &std::path::Path) -> Option<serde_json::Value> {
    let path = app_home.join("themes").join(format!("{BASE_THEME}.json"));
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

pub fn restore_base(
    app_home: &std::path::Path,
    write_pi: bool,
    pi_dir: Option<&str>,
) -> Result<serde_json::Value, String> {
    let base_path = app_home.join("themes").join(format!("{BASE_THEME}.json"));
    let text =
        std::fs::read_to_string(&base_path).map_err(|_| format!("no base theme at {}", base_path.display()))?;
    let base: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("cannot parse base theme: {e}"))?;
    let theme = value_to_theme(&base);
    let pi_target = if write_pi {
        Some(write_pi_theme(&theme, pi_dir)?)
    } else {
        None
    };
    let mut out = serde_json::Map::new();
    out.insert("ok".into(), serde_json::Value::Bool(true));
    out.insert("base".into(), serde_json::Value::Bool(true));
    out.insert(
        "pi_theme".into(),
        pi_target
            .map(|p| serde_json::Value::String(p.to_string_lossy().into_owned()))
            .unwrap_or(serde_json::Value::Null),
    );
    Ok(serde_json::Value::Object(out))
}

fn value_to_theme(v: &serde_json::Value) -> Theme {
    let get = |keys: &[&str], fallback: &str| {
        keys.iter()
            .find_map(|k| v.get(*k).and_then(|x| x.as_str()))
            .unwrap_or(fallback)
            .to_string()
    };
    let colors_v = v.get("colors");
    let cget = |k: &str, fallback: &str| {
        colors_v
            .and_then(|c| c.get(k))
            .and_then(|x| x.as_str())
            .or_else(|| v.get(k).and_then(|x| x.as_str()))
            .unwrap_or(fallback)
            .to_string()
    };
    let ansi = v
        .get("ansi")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_else(|| vec!["#000000".to_string(); 16]);
    let order = [
        "background", "surface", "popover", "raised", "hover", "border", "input", "foreground",
        "muted", "accent", "selection", "working", "blocked", "done", "dim", "idle",
        "unknown", "accent_foreground",
    ];
    let colors = order
        .iter()
        .map(|k| ((*k).to_string(), cget(k, "#000000")))
        .collect();
    Theme {
        background: get(&["background"], "#000000"),
        foreground: get(&["foreground"], "#ffffff"),
        selection: get(&["selection"], "#000000"),
        cursor: v
            .get("cursor")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| get(&["foreground"], "#ffffff")),
        ansi,
        colors,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn generate(
    cover: &std::path::Path,
    app_home: &std::path::Path,
    data_dir: &std::path::Path,
    size: (u32, u32),
    title: &str,
    write_pi: bool,
    pi_dir: Option<&str>,
) -> Result<GenerateOutput, String> {
    if !cover.exists() {
        return Err(format!("no cover at {}", cover.display()));
    }
    let ref_path = app_home.join("backgrounds").join(BASE_WALLPAPER);
    if !ref_path.exists() {
        return Err(format!("no base wallpaper at {}", ref_path.display()));
    }
    let base = load_base_theme(app_home);

    let cl = clusters(cover, 10, 7)?;
    let r = roles(&cl);
    let accent_lc = r.accent.map(|i| (cl[i].l, cl[i].c));
    let theme = build_theme(&r, base.as_ref(), accent_lc);
    let pi_target = if write_pi {
        Some(write_pi_theme(&theme, pi_dir)?)
    } else {
        None
    };

    let (px, rw, rh) = load_wallpaper(&ref_path)?;

    // The fit depends only on the base wallpaper, and painting cannot start
    // without it. Keying on its size and mtime is the whole invalidation rule.
    // The `model2-` prefix is part of the key: a cached model written before the row
    // coordinates became fractions would be read back as fractions and paint nonsense.
    let stat = std::fs::metadata(&ref_path).map_err(|e| format!("cannot stat wallpaper: {e}"))?;
    let mtime = stat
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cache_path = data_dir.join(format!("model2-{}-{mtime}.json", stat.len()));
    let cached = std::fs::read_to_string(&cache_path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| model_from_json(&v));
    let fitted = match cached {
        Some(m) => m,
        None => {
            let m = fit_wallpaper(&px, rw, rh);
            if std::fs::create_dir_all(data_dir).is_ok() {
                let _ = std::fs::write(&cache_path, model_to_json(&m).to_string());
                if let Ok(dir) = std::fs::read_dir(data_dir) {
                    for entry in dir.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if name.starts_with("model")
                            && name.ends_with(".json")
                            && entry.path() != cache_path
                        {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
            }
            m
        }
    };
    let mut model = fitted;
    let (width, height) = size;
    // Paint at the size that will be shown. The base is only a picture to measure: every row in the
    // model is a fraction of its height, so nothing but the grid's integer pitch and offset has to
    // follow the height. An integer pitch is the whole point — a fractional one resamples 1-px lines
    // into the visible bands this exists to kill.
    let scale = height as f64 / model.height as f64;
    // `model.height` is still the base's here — the fit cache stores the measured base, never a
    // painted size — so the pitch is always re-derived from the base's 20 px and 1440 rows, not from
    // whatever the last run asked for. Two is the floor: an integer pitch of 1 would leave no gap row
    // for an offset to sit in.
    model.pitch = ((model.pitch as f64 * scale).round() as i64).max(2);
    model.offset = ((model.offset as f64 * scale).round() as i64).clamp(1, model.pitch - 1);
    model.width = width;
    model.height = height;
    let art = paint_wallpaper(&recolor_model(&model, r.hue_dark, &theme.background));
    let (w, h) = (model.width as usize, model.height as usize);
    let mut tail = [0f64; 3];
    for y in h.saturating_sub(40)..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            tail[0] += art[i] as f64;
            tail[1] += art[i + 1] as f64;
            tail[2] += art[i + 2] as f64;
        }
    }
    let n = (w * 40.min(h)) as f64;
    let flat_hex = as_hex([
        (tail[0] / n / 255.0) as f32,
        (tail[1] / n / 255.0) as f32,
        (tail[2] / n / 255.0) as f32,
    ]);

    let digest = sha1_hex12(
        &std::fs::read(cover).map_err(|e| format!("cannot read cover: {e}"))?,
    );
    let raw: Vec<u8> = art
        .iter()
        .map(|v| (v.round_ties_even() as f64).clamp(0.0, 255.0) as u8)
        .collect();
    let pixels = sha1_hex12(&raw);
    let wall_name = format!("pywal-{pixels}.png");
    let wall_path = app_home.join("backgrounds").join(&wall_name);
    write_png(&wall_path, &raw, model.width, model.height)?;

    let theme_path = app_home.join("themes").join(format!("{THEME_NAME}.json"));
    write_theme_file(&theme, &theme_path)?;

    if let Ok(dir) = std::fs::read_dir(app_home.join("backgrounds")) {
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("pywal-")
                && name.ends_with(".png")
                && entry.path() != wall_path
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    let mut hues = serde_json::Map::new();
    hues.insert(
        "backdrop".into(),
        r.hue_dark
            .map(|v| serde_json::Value::from(v.round_ties_even() as i64))
            .unwrap_or(serde_json::Value::Null),
    );
    for role in ["accent", "blocked", "working", "done"] {
        let hue = oklch(theme.color(role)).2;
        hues.insert(role.into(), serde_json::Value::from(hue.round_ties_even() as i64));
    }
    let rows = report(&theme, base.as_ref());
    let mut out = serde_json::Map::new();
    out.insert("ok".into(), serde_json::Value::Bool(true));
    out.insert("theme".into(), serde_json::Value::from(THEME_NAME));
    out.insert(
        "theme_path".into(),
        serde_json::Value::String(theme_path.to_string_lossy().into_owned()),
    );
    out.insert(
        "wallpaper".into(),
        serde_json::Value::from(format!("backgrounds/{wall_name}")),
    );
    out.insert(
        "wallpaper_path".into(),
        serde_json::Value::String(wall_path.to_string_lossy().into_owned()),
    );
    out.insert("digest".into(), serde_json::Value::from(digest));
    out.insert("title".into(), serde_json::Value::from(title));
    out.insert("hues".into(), serde_json::Value::Object(hues));
    out.insert(
        "roles".into(),
        serde_json::Value::Array(
            rows.iter()
                .map(|row| {
                    serde_json::json!({
                        "role": row.role,
                        "colour": row.colour,
                        "contrast": row.contrast,
                        "floor": row.floor,
                        "ok": row.ok,
                    })
                })
                .collect(),
        ),
    );
    out.insert("flat".into(), serde_json::Value::from(flat_hex));
    out.insert(
        "background".into(),
        serde_json::Value::String(theme.background.clone()),
    );
    out.insert(
        "pi_theme".into(),
        pi_target
            .clone()
            .map(|p| serde_json::Value::String(p.to_string_lossy().into_owned()))
            .unwrap_or(serde_json::Value::Null),
    );
    Ok(GenerateOutput {
        payload: serde_json::Value::Object(out),
        theme_path,
        wallpaper_path: wall_path,
        pi_theme: pi_target,
    })
}

// ---- the fit cache --------------------------------------------------------

fn stops_to_json(v: &[[f32; 3]]) -> serde_json::Value {
    serde_json::Value::Array(
        v.iter()
            .map(|p| {
                serde_json::Value::Array(
                    p.iter()
                        .map(|x| serde_json::Value::from(*x as f64))
                        .collect(),
                )
            })
            .collect(),
    )
}

fn stops_from_json(v: Option<&serde_json::Value>) -> Vec<[f32; 3]> {
    v.and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .map(|p| {
                    let s = p.as_array();
                    let g = |i: usize| {
                        s.and_then(|s| s.get(i))
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0) as f32
                    };
                    [g(0), g(1), g(2)]
                })
                .collect()
        })
        .unwrap_or_default()
}

fn tri(v: [f32; 3]) -> serde_json::Value {
    serde_json::Value::Array(v.iter().map(|x| serde_json::Value::from(*x as f64)).collect())
}

fn model_to_json(m: &Model) -> serde_json::Value {
    serde_json::json!({
        "width": m.width,
        "height": m.height,
        "stops_y": m.stops_y.iter().map(|x| serde_json::Value::from(*x)).collect::<Vec<_>>(),
        "stops_c": stops_to_json(&m.stops_c),
        "flat": tri(m.flat),
        "horizon": m.horizon,
        "pitch": m.pitch,
        "offset": m.offset,
        "dh": stops_to_json(&m.dh),
        "dv": stops_to_json(&m.dv),
    })
}

fn model_from_json(v: &serde_json::Value) -> Option<Model> {
    let num = |k: &str| v.get(k).and_then(|x| x.as_f64());
    let tri_of = |k: &str| {
        let a = v.get(k)?.as_array()?;
        Some([
            a.first()?.as_f64()? as f32,
            a.get(1)?.as_f64()? as f32,
            a.get(2)?.as_f64()? as f32,
        ])
    };
    Some(Model {
        width: num("width")? as u32,
        height: num("height")? as u32,
        stops_y: v
            .get("stops_y")?
            .as_array()?
            .iter()
            .map(|x| x.as_f64().unwrap_or(0.0))
            .collect(),
        stops_c: stops_from_json(v.get("stops_c")),
        flat: tri_of("flat")?,
        horizon: num("horizon")?,
        pitch: num("pitch")? as i64,
        offset: num("offset")? as i64,
        dh: stops_from_json(v.get("dh")),
        dv: stops_from_json(v.get("dv")),
    })
}

fn write_png(path: &std::path::Path, raw: &[u8], w: u32, h: u32) -> Result<(), String> {
    use image::ImageEncoder;
    let file = std::fs::File::create(path).map_err(|e| format!("cannot write png: {e}"))?;
    let enc = image::codecs::png::PngEncoder::new_with_quality(
        file,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    enc.write_image(raw, w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("cannot encode png: {e}"))?;
    Ok(())
}
