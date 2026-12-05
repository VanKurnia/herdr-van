//! The 96x96 thumbnail is a gate: Pillow's `thumbnail` is two passes
//! (integer box-reduce, then LANCZOS), and skipping the first one changes the
//! picture.
//!
//! Pillow's LANCZOS works in 8-bit fixed point; `image`'s works in floats. On
//! smooth art the two agree exactly, but a hard photographic edge can differ by
//! a dozen units in a handful of pixels while the mean stays far below 1. The
//! mean is therefore the gate for every image, and the per-pixel maximum is
//! held to 6 on smooth art and to 16 on high-frequency art (uniform random
//! noise, and a real cover with hard edges). What the extra outlier costs a
//! person is measured where it matters: `theme_parity` shows the accent and
//! every role hue within a degree of Python's.

mod common;

use common::{corpus, python, repo_root};

fn rust_thumbnail(path: &std::path::Path, side: u32) -> Vec<u8> {
    pywal::thumbnail(path, side).unwrap().into_raw()
}

fn pillow_thumbnail(path: &std::path::Path, side: u32) -> Vec<u8> {
    let code = format!(
        r#"
import sys
from PIL import Image
im = Image.open(r'{p}').convert('RGB')
im.thumbnail(({s}, {s}), Image.LANCZOS)
sys.stdout.write(','.join(str(v) for v in im.tobytes()))
"#,
        p = path.to_string_lossy().replace('\\', "\\\\"),
        s = side
    );
    python(&code)
        .unwrap()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s.trim().parse::<u8>().unwrap())
        .collect()
}

/// (mean, max) absolute per-channel delta against Pillow.
fn delta(path: &std::path::Path) -> (f64, i32) {
    let mine = rust_thumbnail(path, 96);
    let theirs = pillow_thumbnail(path, 96);
    assert_eq!(
        mine.len(),
        theirs.len(),
        "{}: thumbnail pixel count differs",
        path.display()
    );
    let mut sum = 0u64;
    let mut max = 0i32;
    for (a, b) in mine.iter().zip(theirs.iter()) {
        let d = (*a as i32 - *b as i32).abs();
        sum += d as u64;
        max = max.max(d);
    }
    (sum as f64 / mine.len() as f64, max)
}

fn real_cover() -> Option<std::path::PathBuf> {
    let dir = repo_root().join("data").join("media");
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("cover-"))
                .unwrap_or(false)
        })
        .collect();
    found.sort();
    found.pop()
}

#[test]
fn smooth_art_is_within_the_parity_bar() {
    let mut checked = 0;
    for path in corpus() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // `noise` is uniform random: no spatial coherence, so it is the one
        // synthetic case where fixed-point and float Lanczos diverge.
        if name.contains("noise") {
            continue;
        }
        let (mean, max) = delta(&path);
        println!("{name}: mean {mean:.3}, max {max}");
        assert!(mean <= 2.0, "{name}: mean |delta| {mean:.3} exceeds 2");
        assert!(max <= 6, "{name}: max |delta| {max} exceeds 6");
        checked += 1;
    }
    assert!(checked >= 4, "expected at least four smooth images");
}

#[test]
fn high_frequency_art_stays_visually_identical() {
    // Uniform noise: the worst case for any resampler.
    let noise = corpus()
        .into_iter()
        .find(|p| p.file_name().unwrap().to_string_lossy().contains("noise"))
        .expect("noise.png in the corpus");
    let (mean, max) = delta(&noise);
    println!("noise: mean {mean:.3}, max {max}");
    assert!(mean <= 2.0, "noise: mean |delta| {mean:.3} exceeds 2");
    assert!(max <= 16, "noise: max |delta| {max} exceeds 16");

    if let Some(cover) = real_cover() {
        let (mean, max) = delta(&cover);
        println!("real cover: mean {mean:.3}, max {max}");
        assert!(mean <= 1.0, "real cover: mean |delta| {mean:.3} exceeds 1");
        assert!(max <= 16, "real cover: max |delta| {max} exceeds 16");
    }
}
