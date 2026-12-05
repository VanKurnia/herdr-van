//! Live track and spectrum for mods/media.
//!
//! One long-lived process with two jobs: a session loop reads the Windows media session (title,
//! artist, clock, playback state, cover art) and applies the mod's transport clicks, and a thread
//! reads WASAPI loopback audio for the spectrum bars. It owns `state.json`, `levels.json`, `tick`
//! and the cover files; the mod owns `beat` and the clicks in `cmd`, and only reads the rest. A
//! beat older than the staleness window means the window is gone, so this exits.
//!
//!     media-helper.exe --home "<appHome>"
//!
//! The id is written to `helper.lock` with the handle held open for the life of the process, so a
//! second helper for the same home cannot take it.

use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use media_helper::capture::{self, AudioCtx, Counters};
use media_helper::contract::{self, Beat, Flow, Lock, LockError, Msg, Writer};
use media_helper::session::{self, SessionCtx};

/// A lock older than this with no living owner may be taken over.
const LOCK_STALE_S: f64 = 15.0;
/// A stale beat stops the process; the writer flushes and exits, this is only the backstop.
const QUIT_GRACE: Duration = Duration::from_millis(500);

fn main() {
    let home = match parse_args() {
        Some(home) => home,
        None => {
            eprintln!("usage: media-helper --home <path>");
            std::process::exit(2);
        }
    };
    let dir = session::media_dir(&home);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!("cannot use {}: {err}", dir.display());
        std::process::exit(1);
    }
    let log = dir.join("helper.log");
    install_panic_hook(log.clone());
    let _lock = match Lock::acquire(&dir.join("helper.lock"), std::process::id(), LOCK_STALE_S) {
        Ok(lock) => lock,
        Err(LockError::Held(pid)) => {
            contract::append_line(&log, &format!("already running ({pid})"));
            std::process::exit(3);
        }
        Err(LockError::Io(err)) => {
            contract::append_line(&log, &format!("cannot take the lock: {err}"));
            std::process::exit(1);
        }
    };

    let (tx, rx) = sync_channel::<Msg>(8);
    let playing = Arc::new(AtomicBool::new(false));
    let wanted = Arc::new(AtomicBool::new(true));
    let quit = Arc::new(AtomicBool::new(false));
    let counters = Arc::new(Counters::new());

    spawn("writer", {
        let dir = dir.clone();
        let quit = quit.clone();
        let tx = tx.clone();
        move || {
            let mut writer = Writer::new(&dir);
            for msg in rx {
                if let Flow::Quit = writer.apply(msg) {
                    break;
                }
            }
            quit.store(true, Ordering::Relaxed);
            // The writer owns the only handle on the files, and a quit must not wait for the
            // audio thread to notice anything.
            let _ = tx;
            std::process::exit(0);
        }
    });

    spawn("session", {
        let dir = dir.clone();
        let cmd = dir.join("cmd");
        let ctx = SessionCtx {
            tx: tx.clone(),
            playing: playing.clone(),
            quit: quit.clone(),
            log: log.clone(),
        };
        move || session::run(ctx, dir, cmd)
    });

    spawn("audio", {
        let ctx = AudioCtx {
            tx: tx.clone(),
            playing: playing.clone(),
            wanted: wanted.clone(),
            quit: quit.clone(),
            counters: counters.clone(),
        };
        move || capture::run(ctx)
    });

    heartbeat(&dir, &tx, &wanted, &quit, &counters, &log);
}

/// The process's own heartbeat, and the door out when the window stops beating.
///
/// `tick` is written here, not beside the media sample, so it proves the *process* is alive: a
/// player call that never returns would otherwise stop the tick while the audio thread kept the
/// process up, freezing the row and making the mod relaunch a helper that was still running.
fn heartbeat(
    dir: &Path,
    tx: &SyncSender<Msg>,
    wanted: &Arc<AtomicBool>,
    quit: &Arc<AtomicBool>,
    counters: &Arc<Counters>,
    log: &Path,
) {
    let beat = Beat::new(dir);
    loop {
        beat.tick();
        // The audio thread must never read `beat` from disk: the mod's answer arrives here once a
        // second and is handed over as a flag.
        wanted.store(beat.wanted(), Ordering::Relaxed);
        let (frames, analyses) = counters.take();
        if frames > 0 || analyses > 0 {
            contract::append_line(log, &format!("audio: {frames} frames/s, {analyses} analyses/s"));
        }
        if beat.stopping() {
            contract::append_line(log, "beat stale: exiting");
            // A blocking send: the audio thread drops a reading when the channel is full, so this
            // can never be the message that is lost.
            let _ = tx.send(Msg::Quit);
            quit.store(true, Ordering::Relaxed);
            thread::sleep(QUIT_GRACE);
            std::process::exit(0);
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(name.to_string()).spawn(body);
}

fn install_panic_hook(log: PathBuf) {
    panic::set_hook(Box::new(move |info| {
        // A panic on a capture path is published into `state.json` for the row; this line is what
        // survives the process if the panic is the fatal kind.
        contract::append_line(&log, &format!("panic: {info}"));
    }));
}

fn parse_args() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--home" => return args.next().map(PathBuf::from),
            other => {
                if let Some(value) = other.strip_prefix("--home=") {
                    return Some(PathBuf::from(value));
                }
            }
        }
    }
    None
}
