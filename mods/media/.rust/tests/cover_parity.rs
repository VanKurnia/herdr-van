//! The cover re-encode against the reference implementation's own PNG.

mod common;

use media_helper::cover::shrink_cover;

fn pixels(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory(bytes).expect("a decodable PNG").to_rgba8()
}

#[test]
fn the_reencode_matches_the_reference_encoder() {
    let vector = common::vector("cover.json");
    let source = std::fs::read(common::vectors().join(vector["source"].as_str().unwrap())).unwrap();
    for case in vector["cases"].as_array().unwrap() {
        let px = case["px"].as_u64().unwrap() as u32;
        let cut = case["cut"].as_f64().unwrap();
        let span = case["span"].as_f64().unwrap();
        let mine = pixels(&shrink_cover(&source, px, cut, span));
        let theirs = pixels(
            &std::fs::read(common::vectors().join(case["expected"].as_str().unwrap())).unwrap(),
        );
        assert_eq!(mine.dimensions(), theirs.dimensions(), "px {px}");
        let (width, height) = mine.dimensions();
        let mut sums = [0.0_f64; 4];
        let mut worst = [0u32; 4];
        let mut worst_at = [(0u32, 0u32); 4];
        let mut fade_worst = [0u32; 4];
        // The rows the top ramp writes alpha into: where a rounding rule would show up as a
        // visible edge rather than as one resampled pixel against a fixed-point reference.
        let band = ((height as f64 * cut.max(0.0)).round() as u32).min(height - 1);
        let rows = ((height as f64 * 0.06).round() as u32).max(1).min(height - band);
        for y in 0..height {
            for x in 0..width {
                let a = mine.get_pixel(x, y).0;
                let b = theirs.get_pixel(x, y).0;
                for channel in 0..4 {
                    let difference = (a[channel] as i32 - b[channel] as i32).unsigned_abs();
                    sums[channel] += difference as f64;
                    if difference > worst[channel] {
                        worst[channel] = difference;
                        worst_at[channel] = (y, x);
                    }
                    if y >= band && y < band + rows {
                        fade_worst[channel] = fade_worst[channel].max(difference);
                    }
                }
            }
        }
        let count = (width * height) as f64;
        let means: Vec<f64> = sums.iter().map(|sum| sum / count).collect();
        println!(
            "px {px}: means {means:?} worst {worst:?} at {worst_at:?} fade worst {fade_worst:?} ({width}x{height})"
        );
        for (channel, mean) in means.iter().enumerate() {
            assert!(*mean <= 2.0, "px {px} channel {channel}: mean difference {mean}");
        }
        for (channel, difference) in fade_worst.iter().enumerate() {
            assert!(*difference <= 4, "px {px} channel {channel}: fade difference {difference}");
        }
        // The veils end on nothing, so a row the reference made fully transparent stays that way.
        for y in 0..height {
            let theirs_clear = (0..width).all(|x| theirs.get_pixel(x, y).0[3] == 0);
            if theirs_clear {
                assert!(
                    (0..width).all(|x| mine.get_pixel(x, y).0[3] <= 2),
                    "px {px} row {y}: the reference cleared it and this did not"
                );
            }
        }
    }
}

#[test]
fn art_json_is_clamped_the_way_the_reference_clamps_it() {
    let dir = common::temp_dir("art");
    assert_eq!(media_helper::cover::art_wanted(&dir), (0, 0.0, 1.0), "missing file");
    std::fs::write(dir.join("art.json"), b"{\"px\": 4000, \"cut\": 9.0, \"span\": 0.0}").unwrap();
    assert_eq!(media_helper::cover::art_wanted(&dir), (512, 0.5, 0.05));
    std::fs::write(dir.join("art.json"), b"{\"px\": 12, \"cut\": -3, \"span\": 4}").unwrap();
    assert_eq!(media_helper::cover::art_wanted(&dir), (64, 0.0, 1.0));
    std::fs::write(dir.join("art.json"), b"not json").unwrap();
    assert_eq!(media_helper::cover::art_wanted(&dir), (0, 0.0, 1.0), "invalid file");
}
