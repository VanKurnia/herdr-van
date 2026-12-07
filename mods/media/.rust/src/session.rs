//! The Windows media session: title, artist, clock, playback state and artwork.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as SessionManager;
use windows::Storage::Streams::{DataReader, InputStreamOptions, IRandomAccessStreamReference};

use crate::contract::{Action, Commands, Msg};
use crate::cover::{CoverState, TrackKey};

/// A track change is only as precise as the poll, and this poll is the anchor when the player
/// publishes no clock of its own.
pub const POLL_S: f64 = 0.5;
/// How soon a transport click reaches the player.
pub const CMD_POLL_S: f64 = 0.15;
/// A player call that has not answered by now is abandoned, so a wedged player cannot freeze the
/// state the mod reads while the heartbeat keeps the process alive.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

struct Sampled {
    key: TrackKey,
    title: String,
    artist: String,
    album: String,
    app: String,
    status: &'static str,
    pos: f64,
    dur: f64,
    pos_at: i64,
    anchored: bool,
    rate: f64,
    thumb: Option<Vec<u8>>,
}

pub struct SessionCtx {
    pub tx: SyncSender<Msg>,
    pub playing: Arc<AtomicBool>,
    pub quit: Arc<AtomicBool>,
    pub log: PathBuf,
}

impl SessionCtx {
    fn log(&self, line: &str) {
        crate::contract::append_line(&self.log, line);
    }
}

pub fn run(ctx: SessionCtx, dir: PathBuf, cmd_path: PathBuf) {
    // WinRT needs an apartment, and no COM object crosses a thread: the manager and the session
    // both live here.
    if let Err(err) = windows_core::init_mta() {
        ctx.log(&format!("session: no apartment: {err}"));
        return;
    }
    let manager = match SessionManager::RequestAsync().and_then(|op| op.join()) {
        Ok(manager) => manager,
        Err(err) => {
            ctx.log(&format!("session: manager unavailable: {err}"));
            return;
        }
    };
    let mut commands = Commands::new(&cmd_path);
    let mut cover = CoverState::new(&dir);
    let mut next_poll = Instant::now();
    let mut next_command = Instant::now();
    loop {
        if ctx.quit.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        if now >= next_poll {
            next_poll = now + Duration::from_secs_f64(POLL_S);
            sample(&ctx, &manager, &mut cover);
        }
        if now >= next_command {
            next_command = now + Duration::from_secs_f64(CMD_POLL_S);
            if let Some(action) = commands.take() {
                apply(&ctx, &manager, action);
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// One player call on a short-lived thread, so a hung player costs a bounded wait and one
/// abandoned thread rather than a frozen process.
fn timed<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });
    match rx.recv_timeout(CALL_TIMEOUT) {
        Ok(result) => result,
        Err(_) => Err("Session: timeout".to_string()),
    }
}

fn sample(ctx: &SessionCtx, manager: &SessionManager, cover: &mut CoverState) {
    let due = cover.cover_due();
    let manager = manager.clone();
    let result = timed(move || read(&manager, due));
    let info = match result {
        Ok(info) => info,
        Err(note) => {
            ctx.log(&format!("sample failed: {note}"));
            return;
        }
    };
    let mut record = Map::new();
    match info {
        None => {
            ctx.playing.store(false, Ordering::Relaxed);
            record.insert("session".into(), Value::Bool(false));
        }
        Some(info) => {
            ctx.playing.store(info.status == "playing", Ordering::Relaxed);
            cover.note_track(info.key.clone());
            if cover.cover_due() {
                if let Some((name, body)) = cover.take(info.thumb) {
                    let _ = ctx.tx.send(Msg::Cover { name, body });
                }
            }
            // The row publishes the size it draws the art at; a change re-encodes from the bytes
            // already in hand rather than shipping one fixed size for every sidebar width.
            if let Some((name, body)) = cover.sync_art() {
                let _ = ctx.tx.send(Msg::Cover { name, body });
            }
            record.insert("session".into(), Value::Bool(true));
            record.insert("title".into(), Value::String(info.title));
            record.insert("artist".into(), Value::String(info.artist));
            record.insert("album".into(), Value::String(info.album));
            record.insert("status".into(), Value::String(info.status.to_string()));
            record.insert("playing".into(), Value::Bool(info.status == "playing"));
            record.insert("app".into(), Value::String(info.app));
            record.insert(
                "cover".into(),
                match cover.path() {
                    Some(path) => Value::String(path.to_string()),
                    None => Value::Null,
                },
            );
            record.insert("pos".into(), Value::from(info.pos));
            record.insert("dur".into(), Value::from(info.dur));
            record.insert("rate".into(), Value::from(info.rate));
            record.insert("anchored".into(), Value::Bool(info.anchored));
            record.insert("posAt".into(), Value::from(info.pos_at));
            record.insert("started".into(), Value::from(cover.started_ms()));
            record.insert("stamp".into(), Value::from(crate::contract::now_ms()));
        }
    }
    let _ = ctx.tx.send(Msg::State(record));
}

/// One transport click, in the session's own vocabulary.
fn apply(ctx: &SessionCtx, manager: &SessionManager, action: Action) {
    let manager = manager.clone();
    let result = timed(move || {
        let session = manager.GetCurrentSession().map_err(|err| err.to_string())?;
        let operation = match action {
            Action::Toggle => session.TryTogglePlayPauseAsync(),
            Action::Next => session.TrySkipNextAsync(),
            Action::Prev => session.TrySkipPreviousAsync(),
        };
        operation
            .map_err(|err| err.to_string())?
            .join()
            .map_err(|err| err.to_string())?;
        Ok(())
    });
    match result {
        Ok(()) => ctx.log(&format!("command {action:?} applied")),
        Err(note) => ctx.log(&format!("command {action:?} failed: {note}")),
    }
}

fn read(manager: &SessionManager, thumb_due: bool) -> Result<Option<Sampled>, String> {
    let session = match manager.GetCurrentSession() {
        Ok(session) => session,
        // No session is a normal state, not a failure: nobody is playing anything.
        Err(_) => return Ok(None),
    };
    let props = session
        .TryGetMediaPropertiesAsync()
        .map_err(|err| err.to_string())?
        .join()
        .map_err(|err| err.to_string())?;
    let playback = session.GetPlaybackInfo().map_err(|err| err.to_string())?;
    let status = match playback.PlaybackStatus() {
        Ok(status) => playback_status(status.0),
        Err(err) => return Err(err.to_string()),
    };
    // A player that reports no rate is playing at 1x.
    let rate = playback
        .PlaybackRate()
        .ok()
        .and_then(|reference| reference.Value().ok())
        .filter(|rate| *rate != 0.0)
        .unwrap_or(1.0);
    let timeline = session.GetTimelineProperties().map_err(|err| err.to_string())?;
    let (pos, dur, pos_at, anchored) = clock(
        timeline.Position().map(|span| span.duration).unwrap_or(0),
        timeline.EndTime().map(|span| span.duration).unwrap_or(0),
        timeline.LastUpdatedTime().map(|when| when.universal_time).unwrap_or(0),
    );
    let title = props.Title().map(|text| text.to_string_lossy().trim().to_string()).unwrap_or_default();
    let artist = props.Artist().map(|text| text.to_string_lossy().trim().to_string()).unwrap_or_default();
    let album = props.AlbumTitle().map(|text| text.to_string_lossy().trim().to_string()).unwrap_or_default();
    let app = session
        .SourceAppUserModelId()
        .map(|id| id.to_string_lossy().to_string())
        .unwrap_or_default();
    // Reading and hashing the art on every poll costs a stream read and a sha1 per second, and
    // identical bytes write nothing, so it is only opened while it can still be worth reading.
    let thumb = if thumb_due {
        props.Thumbnail().ok().and_then(|reference| read_thumbnail(&reference))
    } else {
        None
    };
    let key = (title.clone(), artist.clone(), album.clone(), app.clone());
    Ok(Some(Sampled { key, title, artist, album, app, status, pos, dur, pos_at, anchored, rate, thumb }))
}

/// The row's place on the player's timeline: seconds with decimals, the player's own timestamp for
/// `pos` as Unix epoch milliseconds, and whether the player publishes a clock at all.
///
/// A player reports 100-ns ticks since 1601. One that reports metadata but no position — some
/// browser players — hands back an all-zero timeline, which is not the same as a track parked at
/// 0:00, so `anchored` says which of the two this is.
pub fn clock(pos_ticks: i64, end_ticks: i64, updated_ticks: i64) -> (f64, f64, i64, bool) {
    let pos = round2(pos_ticks as f64 / TICKS_PER_S);
    let dur = round2(end_ticks as f64 / TICKS_PER_S);
    let pos_at = if updated_ticks > 0 {
        (updated_ticks - EPOCH_OFFSET_TICKS) / 10_000
    } else {
        0
    };
    let anchored = dur > 0.0 && !(pos == 0.0 && pos_at <= 0);
    (pos, dur, pos_at, anchored)
}

const TICKS_PER_S: f64 = 10_000_000.0;
/// 100-ns ticks between 1601-01-01, the tick count's own epoch, and 1970-01-01.
const EPOCH_OFFSET_TICKS: i64 = 116_444_736_000_000_000;

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn playback_status(code: i32) -> &'static str {
    match code {
        0 => "closed",
        1 => "opened",
        2 => "changing",
        3 => "stopped",
        4 => "playing",
        5 => "paused",
        _ => "unknown",
    }
}

/// The player's artwork bytes.
///
/// The stream is read by the length it reports, not the length the buffer was made at: a reader
/// padded to the full size would hash a truncated PNG as a cover.
fn read_thumbnail(reference: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = reference.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    reader.SetInputStreamOptions(InputStreamOptions::None).ok()?;
    reader.LoadAsync(u32::try_from(size).ok()?).ok()?.join().ok()?;
    let length = reader.UnconsumedBufferLength().ok()? as usize;
    let mut buffer = vec![0u8; length];
    reader.ReadBytes(&mut buffer).ok()?;
    Some(buffer)
}

/// Where the helper keeps its files.
pub fn media_dir(home: &Path) -> PathBuf {
    home.join("data").join("media")
}
