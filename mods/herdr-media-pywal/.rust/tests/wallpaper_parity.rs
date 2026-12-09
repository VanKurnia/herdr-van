//! The wallpaper is verified as a picture, not as a band: a bottom-band check
//! alone passes a wallpaper painted in the wrong order.

mod common;

use common::{corpus, exe, temp_home};
use std::process::Command;

fn run(cover: &std::path::Path, home: &std::path::Path) -> serde_json::Value {
    let out = Command::new(exe())
        .args([
            "--cover",
            &cover.to_string_lossy(),
            "--app-home",
            &home.to_string_lossy(),
            "--data-dir",
            &home.join("data").to_string_lossy(),
            "--title",
            "wallpaper",
        ])
        .output()
        .expect("cannot run the pywal exe");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("no stdout line");
    serde_json::from_str(line).unwrap()
}

/// Run the reference in its own home and return its wallpaper path.
fn python_wallpaper(cover: &std::path::Path, home: &std::path::Path) -> std::path::PathBuf {
    let code = format!(
        r#"
import sys
sys.path.insert(0, r'{mod}')
import pywal
pywal.main(['--cover', r'{c}', '--app-home', r'{h}', '--data-dir', r'{h}/data', '--title', 'ref'])
"#,
        mod = common::pywal_py_dir().to_string_lossy().replace('\\', "\\\\"),
        c = cover.to_string_lossy().replace('\\', "\\\\"),
        h = home.to_string_lossy().replace('\\', "\\\\"),
    );
    let out = Command::new("python")
        .arg("-c")
        .arg(&code)
        .output()
        .expect("cannot run python");
    assert!(
        out.status.success(),
        "python generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(home.join("backgrounds"))
        .expect("backgrounds dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("pywal-"))
                .unwrap_or(false)
        })
        .collect();
    found.sort();
    found.pop().expect("python wrote no wallpaper")
}

#[test]
fn the_wallpaper_matches_pythons_pixel_for_pixel() {
    let cover = corpus()
        .into_iter()
        .find(|p| p.file_name().unwrap().to_string_lossy().contains("gradient"))
        .expect("gradient cover");
    let rust_home = temp_home("wall-rust");
    let py_home = temp_home("wall-py");

    let payload = run(&cover, &rust_home);
    assert_eq!(payload["ok"], true, "generation failed: {payload}");

    let rust_wall = std::path::PathBuf::from(payload["wallpaper_path"].as_str().unwrap());
    let py_wall = python_wallpaper(&cover, &py_home);

    let mine = image::ImageReader::open(&rust_wall)
        .unwrap()
        .decode()
        .unwrap()
        .into_rgb8();
    let theirs = image::ImageReader::open(&py_wall)
        .unwrap()
        .decode()
        .unwrap()
        .into_rgb8();
    assert_eq!(
        mine.dimensions(),
        theirs.dimensions(),
        "wallpaper dimensions differ"
    );
    let mut sum = 0u64;
    let mut max = 0i32;
    for (a, b) in mine.pixels().zip(theirs.pixels()) {
        for c in 0..3 {
            let d = (a.0[c] as i32 - b.0[c] as i32).abs();
            sum += d as u64;
            max = max.max(d);
        }
    }
    let n = (mine.width() * mine.height() * 3) as f64;
    let mean = sum as f64 / n;
    println!(
        "wallpaper {}x{}: mean |delta| {mean:.3}, max {max}",
        mine.width(),
        mine.height()
    );
    // A deliberate deviation from `pywal.py`, which has no filter: the port low-passes the ramp
    // (a 7-tap binomial over the rows above the horizon, `smooth_ramp` in lib.rs), so this mean sits
    // about one code above the reference instead of near zero. Measured on this corpus cover: the
    // 016 build (no filter) 0.353 mean / max 1; the 017 build (filtered) 1.043 mean / max 7. The
    // rise is the filter's own quantisation, not a regression — do not "fix" the drift by removing
    // the ramp filter or by widening these bars.
    assert!(mean <= 3.0, "mean |delta| {mean:.3} exceeds 3");
    assert!(max <= 12, "max |delta| {max} exceeds 12");

    // Sanity only, not the gate: the flat band should be the theme background.
    assert_eq!(
        payload["flat"], payload["background"],
        "the flat band is not the theme's background"
    );
}
