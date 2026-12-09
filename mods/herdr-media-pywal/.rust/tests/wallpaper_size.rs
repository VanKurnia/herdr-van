//! Painting at a size other than the base's must move the grid, not smear it.
//!
//! The base wallpaper is a 1-px grid at a 20-px pitch. Before the model stored its rows as fractions
//! of the height, `--size` rescaled `pitch`, `offset` and `horizon` but left `stops_y` and `dv` as
//! absolute row indices, so any other size painted a squashed ramp; and painting at the base's own
//! size while the app's `fit: "cover"` scaled the picture by ~0.74 turned every 1-px line into a
//! 0.74-px one, which is the banding this exists to end.
//!
//! So this file asserts the picture, not the code: the requested size, the same ramp at the same
//! height fraction, integer-pitch lines that are exactly one row thick, and a horizon at one place.

mod common;

use common::{corpus, exe, temp_home};
use image::RgbImage;
use std::path::{Path, PathBuf};
use std::process::Command;

const BASE: (u32, u32) = (2560, 1440);
const SMALL: (u32, u32) = (1600, 855);

/// Run the binary the way the mod runs it, at `size`, and decode the wallpaper it wrote.
fn generate(cover: &Path, home: &Path, size: (u32, u32)) -> RgbImage {
    let size_arg = format!("{}x{}", size.0, size.1);
    let out = Command::new(exe())
        .args([
            "--cover",
            &cover.to_string_lossy(),
            "--app-home",
            &home.to_string_lossy(),
            "--data-dir",
            &home.join("data").to_string_lossy(),
            "--title",
            "size",
            "--size",
            &size_arg,
        ])
        .output()
        .expect("cannot run the pywal exe");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("no stdout line");
    let payload: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(payload["ok"], true, "generation failed: {payload}");
    let path = PathBuf::from(payload["wallpaper_path"].as_str().unwrap());
    image::ImageReader::open(&path)
        .unwrap()
        .decode()
        .unwrap()
        .into_rgb8()
}

/// The cached fit the run wrote (`model_to_json` in lib.rs): the base's own model, whatever size the
/// picture was painted at.
fn model(home: &Path) -> serde_json::Value {
    let entry = std::fs::read_dir(home.join("data"))
        .expect("data dir")
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("model2-"))
        .expect("no model cache");
    let text = std::fs::read_to_string(entry.path()).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The fit the run cached: the horizon as a fraction of the height, which is what the model says.
fn horizon_fraction(home: &Path) -> f64 {
    model(home)["horizon"]
        .as_f64()
        .expect("horizon is not a number")
}

/// A painted wallpaper and the grid its height implies: the base's 20 and 10, rounded to whole px.
struct Grid {
    rows: Vec<f64>,
    pitch: i64,
    offset: i64,
    width: u32,
    height: u32,
}

fn grid(img: &RgbImage) -> Grid {
    let (width, height) = img.dimensions();
    let scale = height as f64 / BASE.1 as f64;
    let pitch = ((20.0 * scale).round() as i64).max(2);
    let offset = ((10.0 * scale).round() as i64).clamp(1, pitch - 1);
    // Mean luma per row over the columns that are not vertical grid lines: those carry their own
    // per-row deltas and would swamp the row's value.
    let rows = (0..height)
        .map(|y| {
            let (mut sum, mut n) = (0.0, 0u32);
            for x in 0..width as i64 {
                if (x - offset).rem_euclid(pitch) == 0 {
                    continue;
                }
                let p = img.get_pixel(x as u32, y).0;
                sum += p[0] as f64 * 0.2126 + p[1] as f64 * 0.7152 + p[2] as f64 * 0.0722;
                n += 1;
            }
            sum / n as f64
        })
        .collect();
    Grid {
        rows,
        pitch,
        offset,
        width,
        height,
    }
}

impl Grid {
    fn is_line(&self, y: i64) -> bool {
        (y - self.offset).rem_euclid(self.pitch) == 0
    }

    fn line_rows(&self) -> Vec<i64> {
        let mut y = self.offset;
        let mut out = Vec::new();
        while y + 2 < self.height as i64 {
            out.push(y);
            y += self.pitch;
        }
        out
    }

    /// How far a line row stands above the taller of its neighbours.
    fn rise(&self, y: i64) -> f64 {
        self.rows[y as usize] - self.rows[y as usize - 1].max(self.rows[y as usize + 1])
    }

    /// The nearest row at or above `from` that is not a grid line.
    fn gap_row(&self, from: i64) -> i64 {
        let mut y = from;
        while self.is_line(y) {
            y -= 1;
        }
        y
    }
}

/// Mean colour over nine gap rows ending at `start`, over the columns that are not grid lines.
///
/// Nine rows, not one: the ramp carries the base's own per-row texture, so a single row compares one
/// phase of it against another. A band this wide averages that out and still follows the ramp.
fn band(img: &RgbImage, g: &Grid, start: i64) -> [f64; 3] {
    let mut acc = [0.0f64; 3];
    let mut rows = 0.0;
    let mut y = g.gap_row(start);
    while rows < 9.0 && y > 1 {
        if !g.is_line(y) {
            let mut px = [0.0f64; 3];
            let mut n = 0.0;
            for x in 0..g.width as i64 {
                if (x - g.offset).rem_euclid(g.pitch) == 0 {
                    continue;
                }
                let p = img.get_pixel(x as u32, y as u32).0;
                px[0] += p[0] as f64;
                px[1] += p[1] as f64;
                px[2] += p[2] as f64;
                n += 1.0;
            }
            for c in 0..3 {
                acc[c] += px[c] / n;
            }
            rows += 1.0;
        }
        y -= 1;
    }
    [acc[0] / rows, acc[1] / rows, acc[2] / rows]
}

#[test]
fn a_repaint_at_another_size_keeps_the_grid_on_device_rows() {
    let cover = corpus()
        .into_iter()
        .find(|p| p.file_name().unwrap().to_string_lossy().contains("gradient"))
        .expect("gradient cover");
    let big_home = temp_home("size-big");
    let small_home = temp_home("size-small");
    let big_img = generate(&cover, &big_home, BASE);
    let small_img = generate(&cover, &small_home, SMALL);

    // (a) the file is the size that was asked for, not the base's.
    assert_eq!(big_img.dimensions(), BASE, "the base size is not the base size");
    assert_eq!(
        small_img.dimensions(),
        SMALL,
        "--size painted another size's picture"
    );

    let big = grid(&big_img);
    let small = grid(&small_img);
    println!(
        "big {}x{} pitch {} offset {}; small {}x{} pitch {} offset {}",
        big.width, big.height, big.pitch, big.offset, small.width, small.height, small.pitch, small.offset
    );

    // (b) the ramp is the same function of height in both: sample the same fraction of each.
    for frac in [0.05, 0.25, 0.5, 0.75] {
        let b = band(&big_img, &big, (frac * big.height as f64).round() as i64);
        let s = band(&small_img, &small, (frac * small.height as f64).round() as i64);
        let mean = (0..3).map(|c| (b[c] - s[c]).abs()).sum::<f64>() / 3.0;
        println!("  {:.0}%: big {b:?} small {s:?} -> mean |delta| {mean:.2}", frac * 100.0);
        assert!(
            mean <= 3.0,
            "at {:.0}% of the height the ramps differ by {mean:.2} (bar: 3)",
            frac * 100.0
        );
    }

    // (c) the lines: exactly `pitch` apart, exactly one row thick, standing above *both* neighbours,
    // and nothing below the horizon.
    for (img, home) in [(&big, &big_home), (&small, &small_home)] {
        let horizon = (horizon_fraction(home) * img.height as f64).round() as i64;
        let mut drawn = 0;
        let mut rises: Vec<f64> = Vec::new();
        for y in img.line_rows() {
            let (up, down) = (img.rows[y as usize - 1], img.rows[y as usize + 1]);
            let (left, right) = (img.rows[y as usize] - up, img.rows[y as usize] - down);
            if y >= horizon {
                // Below the horizon the grid is gone: one flat plateau.
                assert!(
                    left.abs() < 0.5 && right.abs() < 0.5,
                    "a line at {y} is below the horizon {horizon}"
                );
                continue;
            }
            if left.min(right) <= 0.5 {
                // A line the cover leaves unpainted: the reference's own deltas are zero here, and a
                // zero is painted as nothing. What must never happen is a *half* line — one side
                // lifted and the other not, which is what a smeared line looks like.
                assert!(
                    left.max(right) <= 0.5,
                    "the line at {y} is half painted ({left:.2} / {right:.2})"
                );
                continue;
            }
            // A local maximum, and the tallest of its three rows: a line that smeared over two rows
            // would leave one of them level with it, and two adjacent bright rows cannot exist.
            assert!(
                img.rows[y as usize] > up && img.rows[y as usize] > down,
                "the line at {y} is level with its neighbour ({left:.2} / {right:.2})"
            );
            // Both sides see the same step. The ramp's own texture differs either side of a line, so
            // the bar is half the lift, not a fraction of a pixel.
            assert!(
                (left - right).abs() < left.max(right).max(0.6) * 0.5,
                "the line at {y} is lopsided: {left:.2} above, {right:.2} below"
            );
            rises.push(left.min(right));
            drawn += 1;
        }
        rises.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = rises[rises.len() / 2];
        assert!(drawn > 20, "only {drawn} lines were painted");
        assert!(
            median > 3.0,
            "the lines are too faint to read as a grid (median rise {median:.2})"
        );
        println!(
            "  {}x{}: {drawn} lines, median rise {median:.2} (min {:.2}, max {:.2}), horizon row {horizon}, pitch {}",
            img.width,
            img.height,
            rises[0],
            rises[rises.len() - 1],
            img.pitch,
        );
    }

    // (d) the horizon is at the same fraction of the height in both. The horizon *is* one fraction
    // (the cache says so); the last painted line can sit up to one pitch above it, because the
    // integer pitch cannot land on the same fraction at two heights.
    assert!(
        (horizon_fraction(&big_home) - horizon_fraction(&small_home)).abs() < 1e-9,
        "the model's horizon is not one fraction of the height"
    );
    // Where the last line sits comes from the model, not from a contrast threshold. `dh` is one entry
    // per grid line (`k = (y - offset) / pitch`) and its tail below the horizon is all zeros, so the
    // last entry that is not all zeros is the last line the picture draws. Screening lines by
    // `rise(y) > 1.0` instead was a proxy that broke once the ramp was smoothed: the faintest tail
    // lines now stand ~1.0 code above their neighbours (the old number was inflated by the
    // neighbouring row's ramp rhythm), so the real last line fell below the bar.
    let last_line = |g: &Grid, home: &Path| -> (i64, usize) {
        let m = model(home);
        let dh = m["dh"].as_array().expect("dh is not an array");
        let nonzero = |d: &serde_json::Value| {
            d.as_array()
                .expect("a dh entry is not an array")
                .iter()
                .any(|c| c.as_f64().unwrap_or(0.0) != 0.0)
        };
        let k_last = dh
            .iter()
            .rposition(nonzero)
            .expect("the model draws no line at all");
        // The cache holds the base's fit, so its pitch and offset scale with the painted height
        // exactly as `generate` scales them; `Grid` derives the same two numbers from `BASE`.
        let cache_h = m["height"].as_f64().expect("height is not a number");
        let scale = g.height as f64 / cache_h;
        let pitch = ((m["pitch"].as_f64().expect("pitch") * scale).round() as i64).max(2);
        let offset = ((m["offset"].as_f64().expect("offset") * scale).round() as i64)
            .clamp(1, pitch - 1);
        (offset + k_last as i64 * pitch, k_last)
    };
    let (big_row, big_k) = last_line(&big, &big_home);
    let (small_row, small_k) = last_line(&small, &small_home);
    for (g, home, row, k) in [
        (&big, &big_home, big_row, big_k),
        (&small, &small_home, small_row, small_k),
    ] {
        let horizon = (horizon_fraction(home) * g.height as f64).round() as i64;
        println!(
            "  {}x{}: k_last {k} -> last line row {row}, horizon row {horizon} (pitch {})",
            g.width, g.height, g.pitch
        );
        assert!(
            row < horizon,
            "the last drawn line (row {row}) is not above the horizon ({horizon})"
        );
        assert!(
            g.rise(row) > 0.5,
            "the model draws a line at row {row} but the picture does not (rise {:.2})",
            g.rise(row)
        );
        let next = row + g.pitch;
        assert!(
            g.rise(next) < 0.5,
            "the grid draws a line below the last drawn one: row {next} rises {:.2}",
            g.rise(next)
        );
    }
    let (big_frac, small_frac) = (
        big_row as f64 / big.height as f64,
        small_row as f64 / small.height as f64,
    );
    let slack = small.pitch as f64 / small.height as f64;
    println!("  last line fraction: big {big_frac:.4}, small {small_frac:.4}, slack {slack:.4}");
    assert!(
        (big_frac - small_frac).abs() <= slack,
        "the grid ends at {big_frac:.4} of the height in one picture and {small_frac:.4} in the other"
    );
}
