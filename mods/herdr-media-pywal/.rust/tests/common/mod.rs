//! Shared harness: paths, the synthesised corpus, and the Python reference.
//!
//! Every test that compares against `pywal.py` shells out to `python` rather
//! than hard-coding numbers, so the reference stays the reference.
//!
//! Each test binary uses a different subset of these helpers.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn repo_root() -> PathBuf {
    // .../mods/herdr-media-pywal/.rust  ->  .../herdr-app
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("crate lives under <home>/mods/herdr-media-pywal/.rust")
        .to_path_buf()
}

pub fn pywal_py_dir() -> PathBuf {
    repo_root().join("mods").join("herdr-media-pywal")
}

/// The crate's own `tests/` folder, for the Python parity helpers.
pub fn tests_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// Run `python -c <code>` with the mod folder importable; returns stdout.
///
/// The home's `vendor/` goes first on the import path: an interpreter's own site-packages can hold
/// a PIL whose compiled part does not match it, and that import wins the race otherwise.
pub fn python(code: &str) -> Result<String, String> {
    let vendor = repo_root().join("vendor");
    let path = match std::env::var("PYTHONPATH") {
        Ok(existing) if !existing.is_empty() => format!("{};{existing}", vendor.display()),
        _ => vendor.display().to_string(),
    };
    let out = Command::new("python")
        .arg("-c")
        .arg(code)
        .env("PYTHONPATH", path)
        .current_dir(pywal_py_dir())
        .output()
        .map_err(|e| format!("cannot run python: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "python failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn corpus_dir() -> PathBuf {
    std::env::temp_dir().join("pywal-corpus")
}

/// Solid, gradient, monochrome and noisy images, kept across runs.
///
/// `data/media` holds exactly one cover and prunes the rest, so the corpus is
/// synthesised rather than borrowed.
pub fn corpus() -> Vec<PathBuf> {
    let dir = corpus_dir();
    let _ = std::fs::create_dir_all(&dir);
    let manifest = dir.join(".complete");
    if !manifest.exists() {
        let code = format!(
            r#"
import os
from PIL import Image
import numpy as np
d = r'{dir}'
os.makedirs(d, exist_ok=True)
def save(name, arr):
    Image.fromarray(arr.astype(np.uint8)).save(os.path.join(d, name))
save('solid_red.png', np.tile(np.array([[[210, 40, 40]]], dtype=np.float32), (300, 300, 1)))
save('solid_grey.png', np.tile(np.array([[[128, 128, 128]]], dtype=np.float32), (240, 160, 1)))
g = np.zeros((300, 300, 3), dtype=np.float32)
for y in range(300):
    g[y, :, 0] = 20 + y * 0.6
    g[y, :, 2] = 200 - y * 0.5
save('gradient.png', g)
m = np.zeros((200, 200, 3), dtype=np.float32)
for y in range(200):
    v = 30 + y
    m[y, :, :] = v
save('monochrome.png', m)
rng = np.random.default_rng(3)
save('noise.png', rng.integers(0, 256, (180, 220, 3), dtype=np.uint8))
save('wide.png', np.tile(np.array([[[40, 90, 160]]], dtype=np.float32), (120, 640, 1)))
"#,
            dir = dir.to_string_lossy().replace('\\', "\\\\")
        );
        python(&code).expect("cannot synthesise the corpus");
        std::fs::write(&manifest, "ok").unwrap();
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("corpus dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "png").unwrap_or(false))
        .collect();
    found.sort();
    found
}

/// A throwaway app home holding the two base assets a run reads.
pub fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pywal-test-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("themes")).unwrap();
    std::fs::create_dir_all(dir.join("backgrounds")).unwrap();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::copy(
        repo_root().join("themes").join("tokyo-night.json"),
        dir.join("themes").join("tokyo-night.json"),
    )
    .expect("copy base theme");
    std::fs::copy(
        repo_root().join("backgrounds").join("tokyo-grid.png"),
        dir.join("backgrounds").join("tokyo-grid.png"),
    )
    .expect("copy base wallpaper");
    dir
}

pub fn base_theme_json() -> serde_json::Value {
    let text = std::fs::read_to_string(repo_root().join("themes").join("tokyo-night.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The binary under test: the release exe beside the crate's target dir.
pub fn exe() -> PathBuf {
    if let Ok(p) = std::env::var("PYWAL_EXE") {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("data")
        .join("herdr-van")
        .join("herdr-media-pywal")
        .join("bin")
        .join("pywal.exe")
}
