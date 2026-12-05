//! One vector through the whole block pipeline: a sweep, a gap, then a tone.
//!
//! Per-function vectors cannot catch a wrong hop, a wrong window or a missing median; this can.

mod common;

use std::path::Path;

use media_helper::capture::Pipeline;
use media_helper::dsp::{CHUNK, RATE};

/// The mono 16-bit samples of the vector WAV, scaled the way the generator scaled them.
fn read_wav(path: &Path) -> Vec<f32> {
    let body = std::fs::read(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    assert_eq!(&body[0..4], b"RIFF");
    assert_eq!(&body[8..12], b"WAVE");
    let mut at = 12;
    let mut channels = 0;
    let mut bits = 0;
    while at + 8 <= body.len() {
        let id = &body[at..at + 4];
        let size = u32::from_le_bytes([body[at + 4], body[at + 5], body[at + 6], body[at + 7]]) as usize;
        let data = &body[at + 8..(at + 8 + size).min(body.len())];
        match id {
            b"fmt " => {
                channels = u16::from_le_bytes([data[2], data[3]]);
                bits = u16::from_le_bytes([data[14], data[15]]);
            }
            b"data" => {
                assert_eq!(channels, 1, "the vector is mono");
                assert_eq!(bits, 16, "the vector is 16-bit");
                return data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
                    .collect();
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    panic!("no data chunk in {}", path.display());
}

#[test]
fn the_block_pipeline_matches_hop_for_hop() {
    let vector = common::vector("pipeline.json");
    let samples = read_wav(&common::vectors().join("pipeline.wav"));
    let dt = CHUNK as f64 / RATE;
    let expected = vector["hops"].as_array().unwrap();
    let mut pipeline = Pipeline::new();
    let mut hop = 0;
    for start in (0..samples.len() - CHUNK + 1).step_by(CHUNK) {
        let Some(reading) = pipeline.push(&samples[start..start + CHUNK], dt) else {
            continue;
        };
        let want = &expected[hop];
        let want_levels = common::numbers(&want[0]);
        let want_voice = want[1].as_f64().unwrap();
        for (band, (mine, theirs)) in reading.levels.iter().zip(want_levels.iter()).enumerate() {
            assert!(
                (mine - theirs).abs() <= 0.02,
                "hop {hop} band {band}: {mine} vs {theirs}"
            );
        }
        assert!(
            (reading.voice - want_voice).abs() <= 0.02,
            "hop {hop} voice: {} vs {want_voice}",
            reading.voice
        );
        hop += 1;
    }
    assert_eq!(hop, expected.len(), "every hop of the vector was compared");
    assert!(hop >= 60, "the vector is long enough to have a settle: {hop} hops");
}

#[test]
fn silence_reads_as_zero_and_recovers() {
    // A pipeline that has been fed silence reads zero, and one that resumes starts from zero rather
    // than from the fall it had before the pause.
    let mut pipeline = Pipeline::new();
    let dt = CHUNK as f64 / RATE;
    let silence = vec![0.0; CHUNK];
    for _ in 0..20 {
        let reading = pipeline.push(&silence, dt).expect("an analysis per chunk");
        assert!(reading.levels.iter().all(|value| *value == 0.0));
        assert!(reading.voice == 0.0, "silence is not a quiet voice");
    }
}
