//! The command-line contract: exit codes, the last-stdout-line JSON, and the two arguments that must
//! be refused.

use std::path::PathBuf;
use std::process::Command;

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_background-silhouette"))
}

struct Run {
    ok: bool,
    payload: serde_json::Value,
    stdout: String,
}

fn run(args: &[String]) -> Run {
    let out = Command::new(exe()).args(args).output().expect("cannot run the helper");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!stdout.trim().is_empty(), "empty stdout: {}", String::from_utf8_lossy(&out.stderr));
    let line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("no stdout line")
        .to_string();
    let payload: serde_json::Value = serde_json::from_str(&line)
        .unwrap_or_else(|e| panic!("the last stdout line is not JSON ({e}): {line}"));
    Run {
        ok: out.status.success(),
        payload,
        stdout,
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("background-silhouette-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot make the temp folder");
    dir
}

fn source_image(dir: &std::path::Path) -> PathBuf {
    let mut image = image::RgbaImage::new(8, 8);
    for (x, _y, px) in image.enumerate_pixels_mut() {
        let value = (x * 32) as u8;
        *px = image::Rgba([value, value, value, 255]);
    }
    let path = dir.join("art.png");
    image.save(&path).expect("cannot write the source");
    path
}

#[test]
fn a_good_run_prints_one_json_line_and_writes_the_png() {
    let dir = temp_dir("good");
    let source = source_image(&dir);
    let out_dir = dir.join("silhouette");
    let run = run(&[
        "--source".into(),
        source.to_string_lossy().into_owned(),
        "--out-dir".into(),
        out_dir.to_string_lossy().into_owned(),
        "--accent".into(),
        "#7aa2f7".into(),
        "--width".into(),
        "160".into(),
        "--height".into(),
        "100".into(),
    ]);
    assert!(run.ok, "the helper exited non-zero: {}", run.stdout);
    let payload = &run.payload;
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["width"], 160);
    assert_eq!(payload["height"], 100);
    assert_eq!(payload["accent"], "#7aa2f7");
    assert_eq!(payload["polarity"], "light");
    assert_eq!(payload["opacity"], 0.8);
    assert_eq!(payload["fade_bottom"], 0.4);

    let digest = payload["digest"].as_str().expect("digest is a string");
    assert_eq!(digest.len(), 12);
    let out = PathBuf::from(payload["out"].as_str().expect("out is a string"));
    assert!(out.exists(), "{} was not written", out.display());
    assert_eq!(out.file_name().unwrap().to_string_lossy(), format!("{digest}.png"));
    assert_eq!(payload["rel"], format!("silhouette/{digest}.png"));

    let mean = payload["mean_alpha"].as_f64().expect("mean_alpha is a number");
    assert!(mean > 0.0 && mean < 1.0, "mean_alpha {mean} is outside a sane range");
    let in_fade = payload["mean_alpha_in_fade"].as_f64().expect("mean_alpha_in_fade");
    assert!(in_fade > 0.0 && in_fade < 1.0);
}

#[test]
fn a_missing_source_is_an_error() {
    let dir = temp_dir("missing");
    let run = run(&[
        "--out-dir".into(),
        dir.join("silhouette").to_string_lossy().into_owned(),
        "--accent".into(),
        "#7aa2f7".into(),
        "--width".into(),
        "160".into(),
        "--height".into(),
        "100".into(),
    ]);
    assert!(!run.ok, "a missing --source must exit non-zero");
    assert_eq!(run.payload["ok"], false);
    assert!(run.payload["error"].as_str().unwrap_or("").contains("--source"));
}

#[test]
fn only_the_bottom_right_anchor_is_supported() {
    let dir = temp_dir("anchor");
    let source = source_image(&dir);
    let run = run(&[
        "--source".into(),
        source.to_string_lossy().into_owned(),
        "--out-dir".into(),
        dir.join("silhouette").to_string_lossy().into_owned(),
        "--accent".into(),
        "#7aa2f7".into(),
        "--width".into(),
        "160".into(),
        "--height".into(),
        "100".into(),
        "--anchor".into(),
        "top-left".into(),
    ]);
    assert!(!run.ok, "--anchor top-left must exit non-zero");
    assert_eq!(run.payload["ok"], false);
    assert!(run.payload["error"].as_str().unwrap_or("").contains("bottom-right"));
}
