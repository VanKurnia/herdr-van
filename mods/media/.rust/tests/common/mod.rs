#![allow(dead_code)]
//! Shared helpers for the parity tests: the golden vectors, and a temporary home.

use std::path::{Path, PathBuf};

pub fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("vectors")
}

pub fn vector(name: &str) -> serde_json::Value {
    let path = vectors().join(name);
    let body = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
    serde_json::from_str(&body).unwrap_or_else(|err| panic!("cannot parse {}: {err}", path.display()))
}

pub fn numbers(value: &serde_json::Value) -> Vec<f64> {
    value
        .as_array()
        .expect("an array of numbers")
        .iter()
        .map(|item| item.as_f64().expect("a number"))
        .collect()
}

/// A directory of its own for one test, removed first if a previous run left it behind.
pub fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("media-helper-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the test directory");
    dir
}
