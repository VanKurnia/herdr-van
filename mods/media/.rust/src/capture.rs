//! WASAPI loopback capture and the level pipeline: the 91 % of the old helper's cost.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use wasapi::{
    AudioCaptureClient, AudioClient, Direction, Handle, SampleType, StreamMode, WaveFormat,
};

use crate::contract::Msg;
use crate::dsp::{self, Analyzer, BANDS, CHUNK, HOP, RATE};

/// While nothing renders, loopback yields no packets at all, so the paused path publishes its own
/// zeros and sleeps instead of waiting on an event that will not fire.
const PAUSE_SLEEP: Duration = Duration::from_millis(50);
/// How long to wait for the next packet before re-checking the gate.
const WAIT_MS: u32 = 200;
/// After a failed device, before opening one again.
const RETRY_SLEEP: Duration = Duration::from_secs(2);

/// What the log line reports: proof the capture path is really running, not merely cheap.
pub struct Counters {
    pub frames: AtomicU64,
    pub analyses: AtomicU64,
}

impl Counters {
    pub fn new() -> Self {
        Self { frames: AtomicU64::new(0), analyses: AtomicU64::new(0) }
    }
    /// Frames consumed and analyses made since the last call.
    pub fn take(&self) -> (u64, u64) {
        (
            self.frames.swap(0, Ordering::Relaxed),
            self.analyses.swap(0, Ordering::Relaxed),
        )
    }
}

impl Default for Counters {
    fn default() -> Self {
        Self::new()
    }
}

pub struct AudioCtx {
    pub tx: SyncSender<Msg>,
    pub playing: Arc<AtomicBool>,
    pub wanted: Arc<AtomicBool>,
    pub quit: Arc<AtomicBool>,
    pub counters: Arc<Counters>,
}

impl AudioCtx {
    fn levels(&self, levels: Vec<f64>, voice: f64) {
        // A full channel drops the reading: the newest one is what the row draws.
        let _ = self.tx.try_send(Msg::Levels(levels, voice));
    }

    fn note(&self, note: String) {
        let _ = self.tx.try_send(Msg::AudioError(Some(note)));
    }
}

/// The pipeline's memory, kept across a device rebuild so a recovery does not restart the picture.
struct LoopState {
    fresh: Vec<f64>,
    drawn_peak: f64,
    voice_hist: Vec<f64>,
    score_hist: Vec<f64>,
    history: Vec<f32>,
    since_analysis: usize,
    last: Instant,
}

impl LoopState {
    fn new() -> Self {
        Self {
            fresh: vec![0.0; BANDS],
            drawn_peak: 1.0,
            voice_hist: Vec::new(),
            score_hist: Vec::new(),
            history: vec![0.0; dsp::BLOCK],
            since_analysis: 0,
            last: Instant::now(),
        }
    }
}

pub fn run(ctx: AudioCtx) {
    if let Err(err) = wasapi::initialize_mta().ok() {
        // RPC_E_CHANGED_MODE on a thread that is already STA: not retryable.
        ctx.note(format!("Device: {err}"));
        return;
    }
    let mut pipeline = Pipeline::new();
    loop {
        if ctx.quit.load(Ordering::Relaxed) {
            return;
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| stream(&ctx, &mut pipeline)));
        match outcome {
            Ok(Ok(())) => return,
            Ok(Err(note)) => {
                ctx.note(note);
                let silence = pipeline.silence();
                ctx.levels(silence.levels, silence.voice);
                thread::sleep(RETRY_SLEEP);
            }
            Err(payload) => {
                ctx.note(format!("Capture: {}", describe(payload)));
                let silence = pipeline.silence();
                ctx.levels(silence.levels, silence.voice);
                thread::sleep(RETRY_SLEEP);
            }
        }
    }
}

fn describe(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        return (*text).to_string();
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text.clone();
    }
    "panicked".to_string()
}

struct Capture {
    client: AudioClient,
    capture: AudioCaptureClient,
    event: Handle,
}

impl Capture {
    /// A loopback client on the default render endpoint, asking the shared engine for 44.1 kHz
    /// mono f32 and letting it convert.
    fn open() -> Result<Self, String> {
        let mut client = AudioClient::new_default_device_client(Direction::Render)
            .map_err(|err| format!("Device: {err}"))?;
        let format = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 1, None);
        let (_, min_time) =
            client.get_device_period().map_err(|err| format!("Device: {err}"))?;
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: min_time };
        client
            .initialize_client(&format, Direction::Capture, mode, None)
            .map_err(|err| format!("Device: {err}"))?;
        let event = client.set_get_eventhandle().map_err(|err| format!("Device: {err}"))?;
        let capture = client.get_audiocaptureclient().map_err(|err| format!("Device: {err}"))?;
        client.start_stream().map_err(|err| format!("Device: {err}"))?;
        Ok(Self { client, capture, event })
    }

    fn stop(&self) {
        let _ = self.client.stop_stream();
    }
}

/// The pipeline's memory, kept across a device rebuild so a recovery does not restart the picture.
pub struct Pipeline {
    state: LoopState,
    analyzer: Analyzer,
}

/// One reading: the 28 drawn levels and the voice score, ready to publish.
pub struct Reading {
    pub levels: Vec<f64>,
    pub voice: f64,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline {
    pub fn new() -> Self {
        Self { state: LoopState::new(), analyzer: Analyzer::new() }
    }

    /// Publish zeros for the paused case, and drop the fall so a resume starts clean.
    pub fn silence(&mut self) -> Reading {
        self.state.fresh = vec![0.0; BANDS];
        Reading { levels: self.state.fresh.clone(), voice: 0.0 }
    }

    /// Drop the pre-pause audio, and start the window again so the first analysis after a resume
    /// cannot be stale.
    pub fn resume(&mut self, now: Instant) {
        self.state.history.fill(0.0);
        self.state.since_analysis = 0;
        self.state.last = now;
    }

    /// Seconds since the previous analysis, and the new mark.
    pub fn since_last(&mut self, now: Instant) -> f64 {
        let dt = now.duration_since(self.state.last).as_secs_f64();
        self.state.last = now;
        dt
    }

    /// One chunk of samples, analysed every `HOP` of them.
    pub fn push(&mut self, chunk: &[f32], dt: f64) -> Option<Reading> {        let state = &mut self.state;
        state.history.copy_within(chunk.len().., 0);
        state.history[dsp::BLOCK - chunk.len()..].copy_from_slice(chunk);
        state.since_analysis += chunk.len();
        if state.since_analysis < HOP {
            return None;
        }
        state.since_analysis = 0;
        let (fresh, flatness) = self.analyzer.analyse(&state.history);
        // The voice score sees the raw levels: it is a share of one band against the rest, and a
        // per-band scale would flatten that share.
        let score =
            dsp::voice_activity(&fresh, &mut state.voice_hist, Some(flatness), RATE / HOP as f64);
        state.score_hist.push(score);
        if state.score_hist.len() > 5 {
            state.score_hist.remove(0);
        }
        let voice = median(&state.score_hist);
        // One gain for the whole spectrum, after the voice score has seen the raw levels.
        let smoothed = dsp::smooth(&fresh, 0.25);
        state.fresh = dsp::envelope(&smoothed, &state.fresh, dt);
        let (drawn, peak) = dsp::gain(&state.fresh, state.drawn_peak, dt);
        state.drawn_peak = peak;
        Some(Reading { levels: drawn, voice })
    }
}

fn stream(ctx: &AudioCtx, pipeline: &mut Pipeline) -> Result<(), String> {
    let capture = Capture::open()?;
    // A packet can be larger than one chunk, and a short buffer is reported as an error, so the
    // buffer is sized by the engine's own buffer rather than by the chunk we consume.
    let buffer_frames = capture
        .client
        .get_buffer_size()
        .map_err(|err| format!("Device: {err}"))?
        .max(CHUNK as u32) as usize;
    let mut packet = vec![0u8; buffer_frames * 4];
    let mut pending: VecDeque<f32> = VecDeque::with_capacity(buffer_frames + CHUNK);
    let mut resumed = false;
    loop {
        if ctx.quit.load(Ordering::Relaxed) {
            capture.stop();
            return Ok(());
        }
        // Nothing to publish while the track is paused or nobody is drawing the bars: the client
        // stays open (a loopback nobody drains costs nothing), so a resume costs no device setup.
        if !(ctx.playing.load(Ordering::Relaxed) && ctx.wanted.load(Ordering::Relaxed)) {
            let silence = pipeline.silence(); // drop the fall, so a resume starts clean
            ctx.levels(silence.levels, silence.voice);
            resumed = true;
            thread::sleep(PAUSE_SLEEP); // still notices a resume within a frame
            continue;
        }
        loop {
            match capture.capture.read_from_device(&mut packet) {
                Ok((0, _)) => break,
                Ok((frames, _)) => {
                    ctx.counters.frames.fetch_add(frames as u64, Ordering::Relaxed);
                    for frame in 0..frames as usize {
                        let at = frame * 4;
                        pending.push_back(f32::from_le_bytes([
                            packet[at],
                            packet[at + 1],
                            packet[at + 2],
                            packet[at + 3],
                        ]));
                    }
                }
                // A lost or changed device is rebuilt, never ignored: a silent error here would
                // leave the bars frozen while the process looked healthy.
                Err(err) => return Err(format!("Device: {err}")),
            }
        }
        while pending.len() >= CHUNK {
            let chunk: Vec<f32> = pending.drain(..CHUNK).collect();
            let now = Instant::now();
            if resumed {
                // A paused loopback buffer still holds pre-pause audio: drop it, and start the
                // window again so the first analysis after a resume cannot be stale.
                resumed = false;
                pipeline.resume(now);
                continue;
            }
            // The pipeline slides the window one chunk and analyses every HOP of samples: the
            // transform sees the newest window, so nothing is analysed twice and nothing is missed.
            let dt = pipeline.since_last(now);
            if let Some(reading) = pipeline.push(&chunk, dt) {
                ctx.counters.analyses.fetch_add(1, Ordering::Relaxed);
                ctx.levels(reading.levels, reading.voice);
            }
        }
        // A timeout is the paused case and the quiet case alike: re-check the gate.
        if let Err(err) = capture.event.wait_for_event(WAIT_MS) {
            if !matches!(err, wasapi::WasapiError::EventTimeout) {
                return Err(format!("Device: {err}"));
            }
        }
    }
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}
