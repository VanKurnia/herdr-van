//! The session loop on its own, ignored by default: it polls the machine's real media session.
//!
//!     cargo test --release --test session_live -- --ignored --nocapture
//!
//! It exists to attribute cost: the parked helper's CPU is this loop plus the heartbeat, so a
//! number for it here is what tells the two apart.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use media_helper::contract::Msg;
use media_helper::session::{self, SessionCtx};

#[test]
#[ignore]
fn the_session_poll_costs_what_it_costs() {
    let seconds: u64 = std::env::var("SESSION_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20);
    let dir = std::env::temp_dir().join(format!("media-session-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cmd"), br#"{"n": 1, "do": "toggle"}"#).unwrap();
    let (tx, rx) = sync_channel(8);
    let quit = Arc::new(AtomicBool::new(false));
    let playing = Arc::new(AtomicBool::new(false));
    let ctx = SessionCtx {
        tx,
        playing: playing.clone(),
        quit: quit.clone(),
        log: dir.join("helper.log"),
    };
    let cmd = dir.join("cmd");
    let log = dir.join("helper.log");
    let handle = std::thread::spawn(move || session::run(ctx, dir, cmd));
    let start = Instant::now();
    let mut states = 0usize;
    while start.elapsed().as_secs_f64() < seconds as f64 {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Msg::State(_)) => states += 1,
            Ok(_) => {}
            Err(_) => {}
        }
    }
    quit.store(true, Ordering::Relaxed);
    let _ = handle.join();
    println!("{states} state bodies in {seconds} s ({} per second)", states as f64 / seconds as f64);
    let log_body = std::fs::read_to_string(&log).unwrap_or_default();
    println!("log: {log_body}");
    assert!(states >= seconds as usize - 2, "the poll ran at 1 Hz");
}
