//! The file contract against a directory of its own: what the mod reads while the helper writes.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use media_helper::contract::{Action, Beat, Commands, Flow, Lock, LockError, Msg, Writer};
use media_helper::dsp;
use serde_json::json;

#[test]
fn levels_are_never_read_empty() {
    let dir = common::temp_dir("levels");
    let levels: Vec<f64> = (0..28).map(|i| i as f64 / 28.0).collect();
    let stop = Arc::new(AtomicBool::new(false));
    let writing = {
        let dir = dir.clone();
        let levels = levels.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut writer = Writer::new(&dir);
            for step in 0..400 {
                let body = levels
                    .iter()
                    .map(|value| (value + step as f64 / 400.0).clamp(0.0, 1.0))
                    .collect::<Vec<f64>>();
                writer.apply(Msg::Levels(body, 0.5));
                // The real cadence: one body per analysis, ~43/s. It used to be gated to 30 ms
                // upstream, so a 1 ms loop here never collided; with the gate gone the reader was
                // starved of opens and the test measured its own hammering instead of the property.
                std::thread::sleep(Duration::from_millis(20));
            }
            stop.store(true, Ordering::Relaxed);
        })
    };
    let mut reads = 0;
    let mut failures = 0;
    while !stop.load(Ordering::Relaxed) {
        // The first write is the one that truncates; every read after it must parse.
        if let Ok(body) = std::fs::read_to_string(dir.join("levels.json")) {
            reads += 1;
            if serde_json::from_str::<serde_json::Value>(&body).is_err() {
                failures += 1;
            }
        }
    }
    writing.join().unwrap();
    assert!(reads > 20, "only {reads} reads were taken");
    assert_eq!(failures, 0, "{failures} of {reads} reads did not parse");
    let body = std::fs::read_to_string(dir.join("levels.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["l"].as_array().unwrap().len(), 28);
    assert!(body.len() > 100, "a fixed width body: {body}");
    assert!(body.ends_with('}'));
}

#[test]
fn levels_bodies_are_a_fixed_width() {
    let dir = common::temp_dir("width");
    let mut writer = Writer::new(&dir);
    writer.apply(Msg::Levels(vec![0.0; 28], 0.0));
    let first = std::fs::read_to_string(dir.join("levels.json")).unwrap();
    std::thread::sleep(Duration::from_millis(40));
    writer.apply(Msg::Levels(vec![1.0; 28], 1.0));
    let second = std::fs::read_to_string(dir.join("levels.json")).unwrap();
    assert_eq!(first.len(), second.len(), "every body is the same length");
    assert_ne!(first, second, "a different body is written");
}

#[test]
fn state_is_deduped_and_carries_the_audio_note() {
    let dir = common::temp_dir("state");
    let mut writer = Writer::new(&dir);
    let record = json!({"session": true, "title": "a track", "playing": true});
    writer.apply(Msg::State(record.as_object().unwrap().clone()));
    let first = std::fs::read_to_string(dir.join("state.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(parsed["v"], 2);
    assert!(parsed["audio"].is_null());
    assert_eq!(parsed["title"], "a track");

    let stamp = std::fs::metadata(dir.join("state.json")).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(40));
    writer.apply(Msg::State(record.as_object().unwrap().clone()));
    let again = std::fs::metadata(dir.join("state.json")).unwrap().modified().unwrap();
    assert_eq!(stamp, again, "an identical body writes nothing");

    // The audio note rides along with the next body rather than being written on its own.
    writer.apply(Msg::AudioError(Some("Capture: quiet".into())));
    let after_note = std::fs::metadata(dir.join("state.json")).unwrap().modified().unwrap();
    assert_eq!(stamp, after_note, "the note alone writes nothing");
    writer.apply(Msg::State(record.as_object().unwrap().clone()));
    let body = std::fs::read_to_string(dir.join("state.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["audio"], "Capture: quiet");
}

#[test]
fn the_state_carries_the_band_edges() {
    let dir = common::temp_dir("band_hz");
    let mut writer = Writer::new(&dir);
    let record = json!({"session": true, "title": "a track", "playing": true});
    writer.apply(Msg::State(record.as_object().unwrap().clone()));
    let body = std::fs::read_to_string(dir.join("state.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    let hz = parsed["band_hz"].as_array().expect("band_hz is an array");
    assert_eq!(hz.len(), dsp::band_edges().len(), "one entry per edge");
    assert_eq!(hz.len(), 29);
    let first = hz[0].as_f64().unwrap();
    let last = hz[hz.len() - 1].as_f64().unwrap();
    assert!(first > 0.0, "a log axis needs a positive first edge, not {first}");
    assert!((first - 43.1).abs() < 0.05, "first edge is 43.1, not {first}");
    assert!((last - 15999.2).abs() < 0.05, "last edge is 15999.2, not {last}");

    // The whole array is the committed bin geometry in Hz, to one decimal.
    let bin = dsp::RATE / dsp::FFT_SIZE as f64;
    for (i, edge) in dsp::band_edges().iter().enumerate() {
        let want = ((*edge as f64) * bin * 10.0).round() / 10.0;
        let got = hz[i].as_f64().unwrap();
        assert!((got - want).abs() < 0.05, "edge {i}: {got} is not {want}");
    }

    // Constant, so the whole-body dedupe still holds: the same record writes nothing.
    let stamp = std::fs::metadata(dir.join("state.json")).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(40));
    writer.apply(Msg::State(record.as_object().unwrap().clone()));
    let again = std::fs::metadata(dir.join("state.json")).unwrap().modified().unwrap();
    assert_eq!(stamp, again, "an identical body writes nothing");
}

#[test]
fn a_command_made_before_start_is_never_replayed() {
    let dir = common::temp_dir("cmd");
    let path = dir.join("cmd");
    std::fs::write(&path, br#"{"n": 1796256804251, "do": "toggle"}"#).unwrap();
    let mut commands = Commands::new(&path);
    assert_eq!(commands.take(), None, "adopted as seen");

    std::fs::write(&path, br#"{"n": 1796256804252, "do": "next"}"#).unwrap();
    assert_eq!(commands.take(), Some(Action::Next));
    assert_eq!(commands.take(), None, "the same stamp is taken once");

    std::fs::write(&path, br#"{"n": 1796256804251, "do": "prev"}"#).unwrap();
    assert_eq!(commands.take(), None, "an older stamp is history");

    std::fs::write(&path, br#"{"n": 1796256804253, "do": "loudness"}"#).unwrap();
    assert_eq!(commands.take(), None, "an unknown action is ignored");

    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(commands.take(), None);
}

#[test]
fn beat_says_wanted_and_when_to_stop() {
    let dir = common::temp_dir("beat");
    let beat = Beat::new(&dir);
    assert!(!beat.stopping(), "no beat yet is not a stop");
    assert!(beat.wanted(), "no beat yet is 'the bars are wanted'");
    std::fs::write(dir.join("beat"), "1796393295 0").unwrap();
    assert!(!beat.wanted());
    std::fs::write(dir.join("beat"), "1796393295 1").unwrap();
    assert!(beat.wanted());
    assert!(!beat.stopping(), "a fresh beat is alive");
    std::fs::write(dir.join("beat"), "1796393295").unwrap();
    assert!(beat.wanted(), "a beat with no second field means yes");
    beat.tick();
    let tick = std::fs::read_to_string(dir.join("tick")).unwrap();
    assert!(tick.trim().parse::<u64>().is_ok(), "tick holds a stamp: {tick}");
}

#[test]
fn the_lock_is_exclusive_and_goes_with_the_handle() {
    let dir = common::temp_dir("lock");
    let path = dir.join("helper.lock");
    let first = Lock::acquire(&path, 4242, 15.0).expect("the first lock");
    assert_eq!(first.pid, 4242);
    match Lock::acquire(&path, 4243, 15.0) {
        Err(LockError::Held(pid)) => assert_eq!(pid, 4242),
        _ => panic!("the second lock must be refused while the first is held"),
    }
    assert!(path.exists(), "the holder's file stays");
    first.release();
    assert!(!path.exists(), "the file goes with the handle");
    let again = Lock::acquire(&path, 4244, 15.0).expect("the lock is free again");
    again.release();
}

#[test]
fn the_writer_quits_on_quit() {
    let dir = common::temp_dir("quit");
    let mut writer = Writer::new(&dir);
    assert!(matches!(writer.apply(Msg::Quit), Flow::Quit));
    assert!(matches!(writer.apply(Msg::AudioError(None)), Flow::Continue));
}
