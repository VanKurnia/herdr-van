//! The theme is the gate: same cover, same verdicts, same hues. Cluster
//! identity is not (numpy picks its own starting point, and with an injected
//! init the clusters are provably identical), so the checks below use the
//! payload's own `roles` rows and hues.

mod common;

use common::{base_theme_json, corpus, exe, python, repo_root, temp_home};
use std::process::Command;

fn run(args: &[String]) -> serde_json::Value {
    let out = Command::new(exe())
        .args(args)
        .output()
        .expect("cannot run the pywal exe");
    assert!(
        !out.stdout.is_empty(),
        "empty stdout — the console subsystem broke the contract: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("no stdout line");
    serde_json::from_str(line).unwrap_or_else(|e| panic!("payload is not JSON: {e}: {line}"))
}

fn generate(cover: &std::path::Path, home: &std::path::Path) -> serde_json::Value {
    let pi = home.join("pi");
    run(&[
        "--cover".into(),
        cover.to_string_lossy().into_owned(),
        "--app-home".into(),
        home.to_string_lossy().into_owned(),
        "--data-dir".into(),
        home.join("data").to_string_lossy().into_owned(),
        "--write-pi-theme".into(),
        "--pi-agent-dir".into(),
        pi.to_string_lossy().into_owned(),
        "--title".into(),
        "test".into(),
    ])
}

fn python_generate(cover: &std::path::Path, home: &std::path::Path) {
    let code = format!(
        "import sys; sys.path.insert(0, '.'); import pywal; \
         pywal.main(['--cover', r'{c}', '--app-home', r'{h}', '--data-dir', r'{h}/data', \
         '--write-pi-theme', '--pi-agent-dir', r'{h}/pi', '--title', 'test'])",
        c = cover.to_string_lossy().replace('\\', "\\\\"),
        h = home.to_string_lossy().replace('\\', "\\\\"),
    );
    python(&code).expect("python generation failed");
}

fn angle_delta(a: f64, b: f64) -> f64 {
    let d = ((a - b) % 360.0).abs();
    d.min(360.0 - d)
}

fn role_hue(payload: &serde_json::Value, role: &str) -> f64 {
    let colour = payload["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["role"] == role)
        .unwrap()["colour"]
        .as_str()
        .unwrap();
    pywal::oklch(colour).2
}

/// The cover the media mod is actually showing; the corpus is synthetic and a
/// two-colour ramp has no unambiguous accent, while a real cover does.
///
/// Snapshot, never the live file: the running helper rewrites and prunes
/// `cover-*.png` whenever the track changes, so a Rust run and the Python run
/// that follows it could otherwise analyse two different images — which is a
/// flake, not a parity failure (seen: the backdrop moved 4.0° on a track change
/// mid-test).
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
    let live = found.pop()?;
    let snapshot = std::env::temp_dir().join("pywal-real-cover.png");
    std::fs::copy(&live, &snapshot).ok()?;
    Some(snapshot)
}

#[test]
fn a_real_cover_keeps_every_role_hue_and_the_backdrop() {
    let Some(cover) = real_cover() else {
        eprintln!("no cover in data/media; skipping the real-cover hue gate");
        return;
    };
    let rust_home = temp_home("real-rust");
    let py_home = temp_home("real-py");
    let rust = generate(&cover, &rust_home);
    python_generate(&cover, &py_home);
    let py_theme: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(py_home.join("themes").join("pywal.json")).unwrap())
            .unwrap();

    for role in ["accent", "blocked", "working", "done"] {
        let mine = role_hue(&rust, role);
        let theirs = pywal::oklch(py_theme["colors"][role].as_str().unwrap()).2;
        assert!(
            angle_delta(mine, theirs) <= 6.0,
            "role {role} hue moved {:.1} degrees (rust {mine:.1}, python {theirs:.1})",
            angle_delta(mine, theirs)
        );
    }
    let backdrop = rust["hues"]["backdrop"].as_f64();
    let bg = py_theme["background"].as_str().unwrap();
    let (_, py_chroma, py_backdrop) = pywal::oklch(bg);
    // Decisive art (a real hue, not a grey cast) must match tightly. Ambiguous art must not: the
    // backdrop is a chroma-weighted mean over clusters whose ten starting points are numpy's and
    // cannot be reproduced, so two competing hues can swap a couple of degrees of weight — that is
    // the documented init difference, not a porting error. What must match for such art is the
    // *decision*: whether there is a hue at all.
    let decisive = py_chroma >= 0.05;
    match backdrop {
        Some(h) if decisive => assert!(
            angle_delta(h, py_backdrop) <= 4.0,
            "backdrop hue moved {:.1} degrees (rust {h:.1}, python {py_backdrop:.1}, python chroma {py_chroma:.3})",
            angle_delta(h, py_backdrop)
        ),
        Some(h) => {
            let moved = angle_delta(h, py_backdrop);
            assert!(
                moved <= 15.0,
                "backdrop hue moved {moved:.1} degrees on ambiguous art (rust {h:.1}, python {py_backdrop:.1}, python chroma {py_chroma:.3})"
            );
            eprintln!("ambiguous cover: backdrop moved {moved:.1} degrees, chroma {py_chroma:.3}");
        }
        None => assert!(
            !decisive,
            "rust found no backdrop hue but python did ({bg}, chroma {py_chroma:.3})"
        ),
    }
}

#[test]
fn every_ok_verdict_matches_pythons_row_for_row() {
    let covers = corpus();
    assert!(!covers.is_empty(), "the corpus must not be empty");
    for cover in covers {
        let rust_home = temp_home("verdict-rust");
        let py_home = temp_home("verdict-py");
        let rust = generate(&cover, &rust_home);
        python_generate(&cover, &py_home);

        let rows = python(&format!(
            r#"
import sys, json
sys.path.insert(0, '.')
import pywal
from pathlib import Path
theme = json.loads(Path(r'{h}/themes/pywal.json').read_text(encoding='utf-8'))
base = json.loads(Path(r'{h}/themes/tokyo-night.json').read_text(encoding='utf-8'))
print(json.dumps(pywal.report(theme, base)))
"#,
            h = py_home.to_string_lossy().replace('\\', "\\\\")
        ))
        .expect("python report failed");
        let rows: serde_json::Value = serde_json::from_str(&rows).unwrap();

        let mine = rust["roles"].as_array().unwrap();
        assert_eq!(mine.len(), 6, "report must have six rows");
        for (r, p) in mine.iter().zip(rows.as_array().unwrap().iter()) {
            assert_eq!(r["role"], p["role"], "report row order differs");
            assert_eq!(
                r["ok"], p["ok"],
                "{}: role {} verdict differs (rust {} vs python {})",
                cover.display(),
                r["role"],
                r["ok"],
                p["ok"]
            );
        }
    }
}

#[test]
fn the_emitted_theme_has_the_base_themes_shape() {
    let cover = corpus().into_iter().next().unwrap();
    let home = temp_home("shape");
    let payload = generate(&cover, &home);
    assert_eq!(payload["ok"], true, "generation failed: {payload}");
    let text = std::fs::read_to_string(home.join("themes").join("pywal.json")).unwrap();
    let theme: serde_json::Value = serde_json::from_str(&text).expect("theme is not JSON");
    for key in ["background", "foreground", "selection", "cursor", "ansi", "colors"] {
        assert!(theme.get(key).is_some(), "theme is missing {key}");
    }
    assert_eq!(theme["ansi"].as_array().unwrap().len(), 16, "ansi must be 16");
    let base = base_theme_json();
    let mut mine: Vec<&String> = theme["colors"].as_object().unwrap().keys().collect();
    let mut theirs: Vec<&String> = base["colors"].as_object().unwrap().keys().collect();
    mine.sort();
    theirs.sort();
    assert_eq!(
        mine, theirs,
        "colors key set differs from themes/tokyo-night.json"
    );
}

#[test]
fn the_base_theme_reports_exactly_what_python_reports() {
    // `floors()` multiplies the base theme's own contrast by 1.03, so the base
    // theme does *not* clear its own floors — Python reports ok=false for all
    // six rows. Parity, not "all true", is the invariant.
    let base = base_theme_json();
    let mine = pywal::report(&theme_from_json(&base), Some(&base));
    assert_eq!(mine.len(), 6, "report must return six rows");

    let rows = python(&format!(
        r#"
import sys, json
sys.path.insert(0, '.')
import pywal
base = json.load(open(r'{p}/themes/tokyo-night.json', encoding='utf-8'))
print(json.dumps(pywal.report(base, base)))
"#,
        p = repo_root().to_string_lossy().replace('\\', "\\\\")
    ))
    .expect("python report failed");
    let theirs: serde_json::Value = serde_json::from_str(&rows).unwrap();
    for (m, t) in mine.iter().zip(theirs.as_array().unwrap().iter()) {
        assert_eq!(m.role, t["role"].as_str().unwrap(), "row order differs");
        assert_eq!(
            m.ok,
            t["ok"].as_bool().unwrap(),
            "base theme verdict differs on {}",
            m.role
        );
        assert!(
            (m.contrast - t["contrast"].as_f64().unwrap()).abs() < 0.02,
            "base theme contrast differs on {}: {} vs {}",
            m.role,
            m.contrast,
            t["contrast"]
        );
    }
}

fn theme_from_json(v: &serde_json::Value) -> pywal::Theme {
    let colors = v["colors"].as_object().unwrap();
    pywal::Theme {
        background: v["background"].as_str().unwrap().to_string(),
        foreground: v["foreground"].as_str().unwrap().to_string(),
        selection: v["selection"].as_str().unwrap().to_string(),
        cursor: v["foreground"].as_str().unwrap().to_string(),
        ansi: v["ansi"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect(),
        colors: colors
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect(),
    }
}

#[test]
fn two_runs_are_byte_identical() {
    let cover = corpus()
        .into_iter()
        .find(|p| p.file_name().unwrap().to_string_lossy().contains("gradient"))
        .unwrap();
    let home = temp_home("determinism");
    let pi = home.join("pi");

    let first = generate(&cover, &home);
    let theme_a = std::fs::read(home.join("themes").join("pywal.json")).unwrap();
    let art_a = std::fs::read(pi.join("themes").join("artwork.json")).unwrap();
    let wall_a = first["wallpaper"].as_str().unwrap().to_string();

    let second = generate(&cover, &home);
    let theme_b = std::fs::read(home.join("themes").join("pywal.json")).unwrap();
    let art_b = std::fs::read(pi.join("themes").join("artwork.json")).unwrap();

    assert_eq!(theme_a, theme_b, "themes/pywal.json is not byte-identical");
    assert_eq!(art_a, art_b, "the pi theme is not byte-identical");
    assert_eq!(
        wall_a,
        second["wallpaper"].as_str().unwrap(),
        "the wallpaper name is not stable"
    );
}

#[test]
fn the_pi_theme_has_the_reference_key_set() {
    let cover = corpus().into_iter().next().unwrap();
    let rust_home = temp_home("pi-rust");
    let py_home = temp_home("pi-py");
    generate(&cover, &rust_home);
    python_generate(&cover, &py_home);

    let mine: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(rust_home.join("pi").join("themes").join("artwork.json")).unwrap(),
    )
    .unwrap();
    let theirs: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(py_home.join("pi").join("themes").join("artwork.json")).unwrap(),
    )
    .unwrap();

    let mut a: Vec<&String> = mine["colors"].as_object().unwrap().keys().collect();
    let mut b: Vec<&String> = theirs["colors"].as_object().unwrap().keys().collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "pi theme colour key set differs from the reference");
    for key in ["$schema", "name", "appearance", "colors", "export"] {
        assert!(mine.get(key).is_some(), "pi theme is missing {key}");
    }
    assert_eq!(mine["appearance"], "dark");
}
