//! The files this helper publishes, and the one command it takes back.
//!
//! Every path here is also written or read by `main.js`, so the shapes are a contract:
//! `state.json` and `tick` are replaced atomically, `levels.json` is overwritten in place so
//! a reader never catches it empty, and `beat`/`cmd` belong to the mod and are only read.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use crate::dsp;

pub const BEAT_STALE_S: f64 = 90.0;
/// The `state.json` body's shape. The row refuses any other version rather than drawing a payload
/// whose fields it does not know.
pub const PROTOCOL_V: u32 = 2;
// One write per analysis, not on a timer: the analysis lands every 23 ms (RATE / CHUNK) and the mod
// draws at 30 fps, so a time gate only made the two clocks beat against each other — measured 27
// writes/s from a 23 ms gate, against 43/s when each analysis publishes itself.
pub const LEVELS_EVERY_S: f64 = 0.0;
pub const REPLACE_TRIES: u32 = 5;

/// Deny none, like the interpreter's default: the mod reads these files while they are held.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;

/// The measured band edges in Hz, so the row can place each bar at its own frequency. Constant
/// for the helper's whole life (44.1 kHz, fixed transform) and identical in every body, so the
/// whole-body dedupe in `Writer::publish` still holds.
fn band_hz() -> Value {
    let bin = dsp::RATE / dsp::FFT_SIZE as f64;
    Value::Array(
        dsp::band_edges()
            .iter()
            .map(|edge| Value::from(((*edge as f64) * bin * 10.0).round() / 10.0))
            .collect(),
    )
}

/// Now in Unix epoch milliseconds: the body's `stamp`, and the start of a track, share this unit.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The exclusive lock's file is read by the launcher, so it cannot be opened deny-read.
const SHARE_READ: u32 = 0x1;

pub type StateBody = Map<String, Value>;

/// A fast stream file written in place: one `write` call at offset 0, truncating only when the
/// size differs.
///
/// The temp-and-rename path costs a file creation and a rename per write, and this file is
/// written twenty times a second. The trade is safe because the body always ends in `}`: a body
/// read mid-write is a mix of old and new digits, never invalid JSON, and the mod treats a body
/// it cannot parse as "keep the last reading".
///
/// The handle is kept open between writes: measured on this machine, a create/write/close of a
/// 156-byte body costs 1.23 ms against 0.03 ms for a seek-and-write on a held handle, which at
/// twenty-one writes a second is the difference between 3 % of a core and nothing.
fn stream_write(
    path: &Path,
    handle: &mut Option<(File, u64)>,
    body: &str,
) -> io::Result<()> {
    let data = body.as_bytes();
    let length = data.len() as u64;
    let held = matches!(handle, Some((_, open_len)) if *open_len == length);
    if !held {
        // The handle is replaced only when the body's length changes, which for this stream is
        // the first write: every body after it is written straight over the old one.
        *handle = None;
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).share_mode(SHARE_ALL);
        if fs::metadata(path).map(|m| m.len()).unwrap_or(0) != length {
            opts.truncate(true);
        }
        for attempt in 0..REPLACE_TRIES {
            match opts.open(path) {
                Ok(file) => {
                    *handle = Some((file, length));
                    break;
                }
                // A reader holding the file: retry, then fall back to the rename path.
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    if attempt == REPLACE_TRIES - 1 {
                        return atomic_write(path, body);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) => return Err(err),
            }
        }
    }
    let Some((file, _)) = handle.as_mut() else {
        return atomic_write(path, body);
    };
    let written = file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(data));
    if written.is_err() {
        // A failed write leaves the handle's position and the file's contents unknown: the next
        // publish starts from a fresh open.
        *handle = None;
    }
    written
}

/// Replace `path` through a temp file in the same directory.
///
/// The rename can lose a race with a reader, which Windows reports as a sharing violation; a few
/// retries ride that out, because a failure here would stop the only writer this file has.
pub fn atomic_write(path: &Path, body: &str) -> io::Result<()> {
    let tmp = with_suffix(path, ".tmp");
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(SHARE_ALL)
            .open(&tmp)?;
        file.write_all(body.as_bytes())?;
    }
    for attempt in 0..REPLACE_TRIES {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(err) if attempt < REPLACE_TRIES - 1 && err.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Append one line to a log beside the published files. Never returns a failure: a log write is
/// not worth losing a thread over, and the callers include the panic hook.
pub fn append_line(path: &Path, line: &str) {
    if let Ok(mut file) = OpenOptions::new()
        .append(true)
        .create(true)
        .share_mode(SHARE_ALL)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Read `beat`, which the mod owns.
pub struct Beat {
    path: PathBuf,
    cmd_path: PathBuf,
    dir: PathBuf,
}

impl Beat {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("beat"), cmd_path: dir.join("cmd"), dir: dir.to_path_buf() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A beat older than the staleness window (or absent, which means the mod has not written one
    /// yet) says the window is gone.
    pub fn stopping(&self) -> bool {
        match fs::metadata(&self.path).and_then(|m| m.modified()) {
            Ok(modified) => match SystemTime::now().duration_since(modified) {
                Ok(age) => age.as_secs_f64() > BEAT_STALE_S,
                Err(_) => false,
            },
            Err(_) => false,
        }
    }

    /// Whether the mod is drawing the bars, from the beat's second field.
    ///
    /// A beat with no second field means yes, as does one that is not there yet: the mod writes its
    /// width on a timer, and an old mod cannot say otherwise.
    pub fn wanted(&self) -> bool {
        match fs::read_to_string(&self.path) {
            Ok(body) => {
                let mut fields = body.split_whitespace();
                match (fields.next(), fields.next()) {
                    (_, None) => true,
                    (_, Some(flag)) => flag != "0",
                }
            }
            Err(_) => true,
        }
    }

    /// Proof of life for the mod, and the door out when the beat goes stale.
    pub fn tick(&self) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = atomic_write(&self.dir.join("tick"), &now.to_string());
    }

    pub fn cmd_path(&self) -> &Path {
        &self.cmd_path
    }
}

/// A transport click, once per stamp.
///
/// A click is identified by the stamp the mod wrote (`n`, epoch milliseconds) rather than a
/// counter, so a number is never reused across a restart of either side. The stamp in `cmd` when
/// this process starts is adopted as seen: a click made before it started is history, not a
/// request, and a restart must not replay the last one.
pub struct Commands {
    path: PathBuf,
    seen: i64,
}

impl Commands {
    pub fn new(path: &Path) -> Self {
        let seen = read_command(path).0;
        Self { path: path.to_path_buf(), seen }
    }

    pub fn take(&mut self) -> Option<Action> {
        let (stamp, action) = read_command(&self.path);
        let action = action?;
        if stamp <= self.seen {
            return None;
        }
        self.seen = stamp;
        Some(action)
    }
}

fn read_command(path: &Path) -> (i64, Option<Action>) {
    let body = match fs::read_to_string(path) {
        Ok(body) => body,
        Err(_) => return (0, None),
    };
    let parsed: Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(_) => return (0, None),
    };
    let stamp = parsed.get("n").and_then(|n| n.as_i64()).unwrap_or(0);
    let action = parsed.get("do").and_then(|d| d.as_str()).and_then(Action::parse);
    (stamp, action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Prev,
    Toggle,
    Next,
}

impl Action {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "prev" => Some(Self::Prev),
            "toggle" => Some(Self::Toggle),
            "next" => Some(Self::Next),
            _ => None,
        }
    }
}

/// Everything the owner thread is asked to publish.
pub enum Msg {
    Levels(Vec<f64>, f64),
    State(StateBody),
    AudioError(Option<String>),
    Cover { name: String, body: Vec<u8> },
    Quit,
}

/// The one code path that writes `state.json`, `levels.json` and the cover files.
pub struct Writer {
    dir: PathBuf,
    state: Option<String>,
    levels: Option<String>,
    levels_at: Option<Instant>,
    levels_file: Option<(File, u64)>,
    audio_note: Option<String>,
}

impl Writer {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            state: None,
            levels: None,
            levels_at: None,
            levels_file: None,
            audio_note: None,
        }
    }

    pub fn apply(&mut self, msg: Msg) -> Flow {
        match msg {
            Msg::Levels(levels, voice) => self.publish_levels(&levels, voice),
            Msg::State(record) => self.publish(&record),
            Msg::AudioError(note) => self.audio_note = note,
            Msg::Cover { name, body } => self.save_cover(&name, &body),
            Msg::Quit => return Flow::Quit,
        }
        Flow::Continue
    }

    /// The whole state body, with the audio thread's verdict riding along.
    ///
    /// The audio thread never writes `state.json` itself: two writers would each overwrite the
    /// other's body, blanking the row every time one of them fired. A session body carries `stamp`,
    /// so it changes every poll and the dedupe below covers the no-session body.
    fn publish(&mut self, record: &StateBody) {
        let mut body = record.clone();
        body.insert("v".into(), Value::from(PROTOCOL_V));
        body.insert("band_hz".into(), band_hz());
        body.insert(
            "audio".into(),
            match &self.audio_note {
                Some(note) => Value::String(note.clone()),
                None => Value::Null,
            },
        );
        let body = Value::Object(body).to_string();
        if self.state.as_deref() == Some(body.as_str()) {
            return;
        }
        self.state = Some(body.clone());
        let _ = atomic_write(&self.dir.join("state.json"), &body);
    }

    /// Every number at a fixed width, so every body is exactly the same length.
    fn publish_levels(&mut self, levels: &[f64], voice: f64) {
        let mut body = String::from("{\"l\":[");
        for (i, level) in levels.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str(&format!("{:.2}", level.clamp(0.0, 1.0)));
        }
        body.push_str("],\"v\":");
        body.push_str(&format!("{:.2}", voice.clamp(0.0, 1.0)));
        body.push('}');
        if self.levels.as_deref() == Some(body.as_str()) {
            return;
        }
        let now = Instant::now();
        if let (Some(_), Some(at)) = (&self.levels, self.levels_at) {
            if now.duration_since(at).as_secs_f64() < LEVELS_EVERY_S {
                return;
            }
        }
        self.levels = Some(body.clone());
        self.levels_at = Some(now);
        let _ = stream_write(&self.dir.join("levels.json"), &mut self.levels_file, &body);
    }

    /// Store cover art under a content-addressed name, then drop the older ones.
    fn save_cover(&mut self, name: &str, body: &[u8]) {
        let path = self.dir.join(name);
        if path.exists() {
            return;
        }
        let tmp = with_suffix(&path, ".tmp");
        let written = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(SHARE_ALL)
            .open(&tmp)
            .and_then(|mut file| file.write_all(body))
            .and_then(|()| fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let old = entry.file_name();
                let old = old.to_string_lossy();
                if old.starts_with("cover-") && old != name {
                    // A failed delete is not worth a retry: the next encode prunes again.
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

pub enum Flow {
    Continue,
    Quit,
}

/// The lock that makes one helper per app home.
pub struct Lock {
    file: File,
    pub pid: u32,
}

pub enum LockError {
    Held(u32),
    Io(io::Error),
}
impl std::fmt::Debug for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held(pid) => write!(f, "Held({pid})"),
            Self::Io(err) => write!(f, "Io({err})"),
        }
    }
}

impl Lock {
    /// Created exclusively with its handle kept open, so a second helper cannot take it while this
    /// one lives: on Windows an open handle also refuses deletion, which is how a live owner is
    /// told from a lock a dead process left behind. The file goes with the handle, so a crash
    /// leaves nothing and there is no window between closing and unlinking.
    pub fn acquire(path: &Path, pid: u32, stale_s: f64) -> Result<Self, LockError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(LockError::Io)?;
        }
        match open_lock(path) {
            Ok(file) => return Ok(Self::write_pid(file, path, pid)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(LockError::Io(err)),
        }
        let stale = fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .map(|age| age.as_secs_f64() > stale_s)
            .unwrap_or(false);
        if !stale {
            return Err(LockError::Held(lock_pid(path)));
        }
        // A lock older than the staleness window whose owner still holds its handle cannot be
        // removed, which is the liveness test.
        if fs::remove_file(path).is_err() {
            return Err(LockError::Held(lock_pid(path)));
        }
        match open_lock(path) {
            Ok(file) => Ok(Self::write_pid(file, path, pid)),
            Err(err) => Err(LockError::Io(err)),
        }
    }

    fn write_pid(mut file: File, _path: &Path, pid: u32) -> Self {
        let _ = file.write_all(pid.to_string().as_bytes());
        let _ = file.flush();
        Self { file, pid }
    }

    pub fn release(self) {
        drop(self.file);
    }
}

fn open_lock(path: &Path) -> io::Result<File> {
    let access = windows_sys::Win32::Foundation::GENERIC_READ
        | windows_sys::Win32::Foundation::GENERIC_WRITE
        | windows_sys::Win32::Storage::FileSystem::DELETE;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(access)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE)
        .share_mode(SHARE_READ)
        .open(path)
}

fn lock_pid(path: &Path) -> u32 {
    fs::read_to_string(path)
        .ok()
        .and_then(|body| body.trim().parse().ok())
        .unwrap_or(0)
}
