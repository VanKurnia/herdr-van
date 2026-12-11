//! The arguments `main.js` passes must be arguments the binary accepts.
//!
//! This is the contract that broke once: the mod asked for a flag the parser did
//! not know, the binary answered `{"ok":false,"error":"unknown argument: …"}`
//! with exit 1, `generate()` threw and the window stopped following covers —
//! silently, because nothing in the pipeline compares the two sides.
//!
//! So the sets below are copied from `main.js`: `generate()`'s arguments and
//! `restorePiTheme()`'s. A new flag in the mod without a parser arm, or an arm
//! without a flag, fails here instead of on someone's screen.

mod common;

use common::{exe, temp_home};
use std::process::Command;

fn run(args: &[String]) -> (bool, String) {
    let out = Command::new(exe())
        .args(args)
        .output()
        .expect("cannot run the pywal exe");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .to_string();
    let payload: serde_json::Value =
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("payload is not JSON: {e}: {line}"));
    let ok = out.status.success() && payload["ok"] == true;
    (ok, line)
}

/// `main.js: generate()` — the paint path, with a cover and both theme targets.
#[test]
fn the_paint_arguments_are_accepted() {
    let home = temp_home("cli-paint");
    let cover = common::corpus()
        .into_iter()
        .next()
        .expect("the corpus has a cover");
    let (ok, line) = run(&[
        "--cover".into(),
        cover.to_string_lossy().into_owned(),
        "--app-home".into(),
        home.to_string_lossy().into_owned(),
        "--data-dir".into(),
        home.join("data").to_string_lossy().into_owned(),
        "--write-pi-theme".into(),
        "--write-pig-theme".into(),
        "--title".into(),
        "contract".into(),
    ]);
    assert!(ok, "the mod's paint arguments were rejected: {line}");
    let payload: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert!(
        payload["pi_theme"].is_string() && payload["pig_theme"].is_string(),
        "both theme targets must be reported: {line}"
    );
    // Both files are real: the payload names them, so a silent skip fails here.
    for key in ["pi_theme", "pig_theme"] {
        let path = std::path::PathBuf::from(payload[key].as_str().unwrap());
        assert!(path.exists(), "{key} was reported but not written: {path:?}");
        assert!(path.ends_with("themes/artwork.json"), "unexpected path: {path:?}");
    }
}

/// `main.js: restorePiTheme()` — the way back, which has no cover at all.
#[test]
fn the_restore_arguments_are_accepted() {
    let home = temp_home("cli-restore");
    let (ok, line) = run(&[
        "--base".into(),
        "--app-home".into(),
        home.to_string_lossy().into_owned(),
        "--write-pi-theme".into(),
        "--write-pig-theme".into(),
    ]);
    assert!(ok, "the mod's restore arguments were rejected: {line}");
    let payload: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(payload["base"], true, "restore must say it restored: {line}");
}

/// A flag the parser does not know still fails loudly, with the exit code and
/// JSON the mod reports. This is the behaviour that made the break visible once
/// the mod had been asked to check its answer.
#[test]
fn an_unknown_flag_fails_loudly() {
    let home = temp_home("cli-unknown");
    let (ok, line) = run(&[
        "--base".into(),
        "--app-home".into(),
        home.to_string_lossy().into_owned(),
        "--write-neither-theme".into(),
    ]);
    assert!(!ok, "an unknown flag must not succeed: {line}");
    assert!(
        line.contains("unknown argument"),
        "the failure must name the argument: {line}"
    );
}
