//! The DSP against the reference implementation's own numbers.

mod common;

use media_helper::dsp;

#[test]
fn band_geometry_is_identical() {
    let geometry = common::vector("geometry.json");
    let edges: Vec<usize> = common::numbers(&geometry["band_edges"])
        .iter()
        .map(|value| *value as usize)
        .collect();
    assert_eq!(dsp::band_edges(), edges, "BAND_EDGES");
    let voice: Vec<usize> = common::numbers(&geometry["voice_bins"])
        .iter()
        .map(|value| *value as usize)
        .collect();
    assert_eq!(vec![dsp::voice_bins().0, dsp::voice_bins().1], voice, "VOICE_BINS");
    assert_eq!(dsp::band_ranges().len(), dsp::BANDS);
    assert_eq!(
        dsp::keep_frames(geometry["frame_hz"].as_f64().unwrap()),
        geometry["keep_frames"].as_u64().unwrap() as usize,
        "the voice history must span the same second at RATE / HOP"
    );
    for (mine, theirs) in dsp::band_centres()
        .iter()
        .zip(common::numbers(&geometry["band_centres"]).iter())
    {
        assert!((mine - theirs).abs() < 1e-9, "band centre {mine} != {theirs}");
    }
}

#[test]
fn spectrum_matches_the_reference_transform() {
    let vector = common::vector("spectrum.json");
    let input: Vec<f32> = common::numbers(&vector["input"]).iter().map(|value| *value as f32).collect();
    let expected = common::numbers(&vector["power"]);
    assert_eq!(input.len(), dsp::BLOCK);
    let mut analyzer = dsp::Analyzer::new();
    analyzer.transform(&input);
    let power = analyzer.power();
    assert_eq!(power.len(), expected.len(), "rfft output length");
    let peak = expected.iter().copied().fold(0.0, f64::max);
    assert!(peak > 1.0, "the reference buffer has energy: {peak}");
    // Relative below a thousandth of the peak (where the two transforms agree to their own
    // rounding), absolute above it: a bin in the noise floor has no meaningful relative error.
    let floor = peak * 1e-3;
    let mut worst_relative = 0.0_f64;
    let mut worst_absolute = 0.0_f64;
    for (mine, theirs) in power.iter().zip(expected.iter()) {
        let difference = (*mine as f64 - theirs).abs();
        if *theirs > floor {
            worst_relative = worst_relative.max(difference / theirs);
        } else {
            worst_absolute = worst_absolute.max(difference / peak);
        }
    }
    println!(
        "peak {peak:.1}: worst relative {worst_relative:.3e}, worst absolute over peak {worst_absolute:.3e}"
    );
    assert!(worst_relative < 1e-4, "worst relative difference {worst_relative}");
    assert!(worst_absolute < 1e-4, "worst absolute difference {worst_absolute} of the peak");
}

#[test]
fn the_curves_match() {
    let vector = common::vector("curves.json");
    for step in vector["steps"].as_array().unwrap() {
        let fresh = common::numbers(&step["fresh"]);
        let prev = common::numbers(&step["prev"]);
        let dt = step["dt"].as_f64().unwrap();
        let smoothed = dsp::smooth(&fresh, 0.25);
        let envelope = dsp::envelope(&smoothed, &prev, dt);
        for (mine, theirs) in envelope.iter().zip(common::numbers(&step["envelope"]).iter()) {
            assert!((mine - theirs).abs() < 1e-3, "envelope {mine} != {theirs} at dt {dt}");
        }
        let (levels, peak) = dsp::gain(&envelope, 0.8, dt);
        for (mine, theirs) in levels.iter().zip(common::numbers(&step["gain_levels"]).iter()) {
            assert!((mine - theirs).abs() < 1e-3, "gain {mine} != {theirs}");
        }
        let expected_peak = step["gain_peak"].as_f64().unwrap();
        assert!((peak - expected_peak).abs() < 1e-6, "peak {peak} != {expected_peak}");
    }
    let expected = common::numbers(&vector["voices"]);
    let mut history: Vec<f64> = Vec::new();
    let levels_a: Vec<f64> = (0..dsp::BANDS).map(|i| 0.05 * i as f64).collect();
    let levels_b: Vec<f64> = (0..dsp::BANDS).map(|i| 0.9 - 0.03 * i as f64).collect();
    let silence = vec![0.0; dsp::BANDS];
    for (index, fresh) in [&levels_a, &levels_b, &silence, &levels_b].iter().enumerate() {
        let score = dsp::voice_activity(fresh, &mut history, Some(0.3), dsp::RATE / dsp::HOP as f64);
        assert!(
            (score - expected[index]).abs() < 1e-3,
            "voice {} != {}",
            score,
            expected[index]
        );
    }
    for (index, flatness) in [None, Some(0.1), Some(0.45), Some(0.9)].iter().enumerate() {
        let mut history = Vec::new();
        let score = dsp::voice_activity(&levels_b, &mut history, *flatness, dsp::RATE / dsp::HOP as f64);
        let theirs = common::numbers(&vector["flatness"])[index];
        assert!((score - theirs).abs() < 1e-3, "flatness case {index}: {score} != {theirs}");
    }
}

#[test]
fn the_window_is_symmetric() {
    // A periodic Hann puts its peak one bin over and still passes every unit vector, so the shape
    // is pinned here: both ends are zero and the two halves mirror each other.
    let window = dsp::hann(dsp::BLOCK);
    assert!(window[0].abs() < 1e-7, "start: {}", window[0]);
    assert!(window[dsp::BLOCK - 1].abs() < 1e-7, "end: {}", window[dsp::BLOCK - 1]);
    for i in 0..dsp::BLOCK / 2 {
        assert!(
            (window[i] - window[dsp::BLOCK - 1 - i]).abs() < 1e-7,
            "sample {i} and its mirror differ"
        );
    }
    // A symmetric Hann peaks at 1 at the centre; the periodic variant peaks below it there.
    assert!((window[dsp::BLOCK / 2] - 1.0).abs() < 1e-3, "centre: {}", window[dsp::BLOCK / 2]);
}
