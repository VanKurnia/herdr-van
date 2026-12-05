//! Two gates that separate "different starting point" from "different
//! algorithm":
//!
//! 1. with Python's ten initial centroids injected, the Lloyd loop must land on
//!    the same centres and shares;
//! 2. with no injected init, the same cover must still cluster identically
//!    twice (the seed is fixed, so `clusters()` is a pure function).
//!
//! The cluster list without `--init` is diagnostic only: numpy's
//! `default_rng(7).choice()` is PCG64 + SeedSequence, which no `rand` chain
//! reproduces, and different centroids pick different local minima.

mod common;

use common::{corpus, python};

fn sample_of(path: &std::path::Path) -> Vec<[f32; 3]> {
    pywal::thumbnail(path, 96)
        .unwrap()
        .pixels()
        .map(|p| {
            let f = p.0;
            pywal::to_oklab([
                f[0] as f32 / 255.0,
                f[1] as f32 / 255.0,
                f[2] as f32 / 255.0,
            ])
        })
        .collect()
}

#[test]
fn lloyd_loop_matches_python_from_pythons_own_init() {
    let cover = corpus().into_iter().next().expect("corpus");
    let cover_s = cover.to_string_lossy().replace('\\', "\\\\");

    let init_json = python(&format!(
        "import sys; sys.path.insert(0, r'{t}'); import parity_init, json; \
         print(json.dumps({{'centroids': parity_init.centroids(r'{cover_s}')}}))",
        t = common::tests_dir().to_string_lossy().replace('\\', "\\\\"),
    ))
    .expect("cannot run parity_init.py");
    let init_doc: serde_json::Value = serde_json::from_str(&init_json).unwrap();
    let init: Vec<[f64; 3]> = init_doc["centroids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let a = c.as_array().unwrap();
            [
                a[0].as_f64().unwrap(),
                a[1].as_f64().unwrap(),
                a[2].as_f64().unwrap(),
            ]
        })
        .collect();

    let sample = sample_of(&cover);
    let mine = pywal::kmeans(&sample, init.len(), 7, Some(&init));

    let theirs_json = python(&format!(
        r#"
import sys, json
sys.path.insert(0, r'{t}')
import parity_init, pywal, math
import numpy as np
cent = np.array(parity_init.centroids(r'{cover_s}'), dtype=np.float32)
img = pywal.Image.open(r'{cover_s}').convert('RGB')
img.thumbnail((96, 96), pywal.Image.LANCZOS)
px = np.asarray(img).astype(np.float32) / 255.0
sample = pywal.to_oklab(px).reshape(-1, 3)
k = len(cent)
for _ in range(30):
    idx = ((sample[:, None, :] - cent[None, :, :]) ** 2).sum(axis=2).argmin(axis=1)
    for i in range(k):
        hit = idx == i
        if hit.any():
            cent[i] = sample[hit].mean(axis=0)
share = np.bincount(idx, minlength=k) / len(idx)
out = []
for i in range(k):
    L, a, b = (float(v) for v in cent[i])
    out.append({{"share": float(share[i]), "L": L, "C": math.hypot(a, b)}})
print(json.dumps(out))
"#,
        t = common::tests_dir().to_string_lossy().replace('\\', "\\\\"),
    ))
    .expect("python reference failed");
    let theirs: serde_json::Value = serde_json::from_str(&theirs_json).unwrap();
    let theirs = theirs.as_array().unwrap();

    assert_eq!(mine.len(), theirs.len(), "cluster count differs");
    for (i, (m, t)) in mine.iter().zip(theirs.iter()).enumerate() {
        let pairs = [
            ("share", m.share, t["share"].as_f64().unwrap()),
            ("L", m.l, t["L"].as_f64().unwrap()),
            ("C", m.c, t["C"].as_f64().unwrap()),
        ];
        for (key, a, b) in pairs {
            assert!(
                (a - b).abs() <= 1e-3,
                "cluster {i} {key}: {a} vs {b} (delta {})",
                (a - b).abs()
            );
        }
    }
}

#[test]
fn the_same_cover_clusters_identically_twice() {
    for cover in corpus().into_iter().take(3) {
        let a = pywal::clusters(&cover, 10, 7).unwrap();
        let b = pywal::clusters(&cover, 10, 7).unwrap();
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            assert_eq!(
                (x.share, x.l, x.c, x.hue, &x.hex),
                (y.share, y.l, y.c, y.hue, &y.hex),
                "{}: clustering is not deterministic",
                cover.display()
            );
        }
    }
}
