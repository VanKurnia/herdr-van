//! A live loopback run, ignored by default because it needs audio rendering on the machine.
//!
//!     CAPTURE_SECS=30 cargo test --release --test capture_live -- --ignored --nocapture
//!
//! Play something first: loopback yields no packets while nothing renders, which is the whole
//! reason the paused path publishes its own zeros.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use media_helper::capture::{self, AudioCtx, Counters};
use media_helper::contract::Msg;

#[test]
#[ignore]
fn live_capture_produces_readings() {
    let seconds: u64 = std::env::var("CAPTURE_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(30);
    let (tx, rx) = sync_channel(8);
    let playing = Arc::new(AtomicBool::new(true));
    let wanted = Arc::new(AtomicBool::new(true));
    let quit = Arc::new(AtomicBool::new(false));
    let counters = Arc::new(Counters::new());
    let ctx = AudioCtx {
        tx,
        playing: playing.clone(),
        wanted: wanted.clone(),
        quit: quit.clone(),
        counters: counters.clone(),
    };
    let audio = std::thread::spawn(move || capture::run(ctx));

    let start = Instant::now();
    let mut readings = 0usize;
    let mut loud = 0usize;
    let mut notes = Vec::new();
    while start.elapsed().as_secs_f64() < seconds as f64 {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Msg::Levels(levels, voice)) => {
                readings += 1;
                if levels.iter().any(|value| *value > 0.02) {
                    loud += 1;
                }
                let _ = voice;
            }
            Ok(Msg::AudioError(note)) => notes.push(format!("{note:?}")),
            Ok(_) => {}
            Err(_) => {}
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let (frames, analyses) = counters.take();
    quit.store(true, Ordering::Relaxed);
    let _ = audio.join();

    let per_second = analyses as f64 / elapsed;
    println!(
        "frames={frames} ({:.0}/s) analyses={analyses} ({per_second:.1}/s) readings={readings} loud={loud} notes={notes:?}",
        frames as f64 / elapsed
    );
    assert!(notes.is_empty(), "the audio path published a note: {notes:?}");
    assert!(per_second >= 40.0, "analysis rate {per_second}/s is below the 40/s gate");
    assert!(
        frames as f64 / elapsed > 40.0 * 1024.0,
        "only {} frames/s were captured",
        frames as f64 / elapsed
    );
    assert!(loud > 0, "every reading was silent: nothing was rendering");
}
