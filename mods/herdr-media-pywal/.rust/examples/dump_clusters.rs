//! Print a cover's clusters as JSON, the same five keys `pywal.clusters()`
//! returns: `share`, `L`, `C`, `hue`, `hex`.
//!
//! `--init <path>` injects Python's ten initial centroids
//! (`{"centroids": [[l, a, b], ...]}`) so the Lloyd loop can be compared
//! against numpy's with the starting point held fixed.

fn main() {
    let mut args = std::env::args().skip(1);
    let mut cover: Option<String> = None;
    let mut init: Option<String> = None;
    let mut k: usize = 10;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--init" => init = args.next(),
            "--k" => k = args.next().and_then(|v| v.parse().ok()).unwrap_or(10),
            other => cover = Some(other.to_string()),
        }
    }
    let Some(cover) = cover else {
        eprintln!("usage: dump_clusters <cover.png> [--init centroids.json] [--k N]");
        std::process::exit(2);
    };
    let path = std::path::Path::new(&cover);

    let centroids: Option<Vec<[f64; 3]>> = init.and_then(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let arr = v.get("centroids")?.as_array()?;
        Some(
            arr.iter()
                .map(|c| {
                    let a = c.as_array().unwrap();
                    [
                        a[0].as_f64().unwrap(),
                        a[1].as_f64().unwrap(),
                        a[2].as_f64().unwrap(),
                    ]
                })
                .collect(),
        )
    });

    let clusters = match centroids {
        Some(init) => {
            let thumb = pywal::thumbnail(path, 96).unwrap();
            let sample: Vec<[f32; 3]> = thumb
                .pixels()
                .map(|p| {
                    let f = p.0;
                    pywal::to_oklab([
                        f[0] as f32 / 255.0,
                        f[1] as f32 / 255.0,
                        f[2] as f32 / 255.0,
                    ])
                })
                .collect();
            pywal::kmeans(&sample, k, 7, Some(&init))
        }
        None => pywal::clusters(path, k, 7).unwrap(),
    };

    let out: Vec<serde_json::Value> = clusters
        .iter()
        .map(|c| {
            serde_json::json!({
                "share": c.share,
                "L": c.l,
                "C": c.c,
                "hue": c.hue,
                "hex": c.hex,
            })
        })
        .collect();
    println!("{}", serde_json::Value::Array(out));
}
