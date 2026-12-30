//! Output engine thread: compose program scene at fps, encode H.264+AAC,
//! fan out to MP4 recording and/or RTMP streaming.

use crate::audio::{self, SharedAudio};
use crate::capture::SharedProvider;
use crate::compose::{self, Frame, ImageCache};
use crate::encode::Encoders;
use crate::model::{Orientation, OutputPreset, Profile, Scene, TransitionKind};
use crate::mp4::Sample;
use crate::mux::{RecordFormat, TrackMuxer};
use crate::rtmp::{self, RtmpClient, RtmpSink};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Poison-tolerant lock (1.0.41): stats/config/providers must keep
/// working after any single thread panic, never cascade.
pub(crate) fn poison_lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct EngineConfig {
    pub profile: Profile,
    pub program_scene: usize,
    pub pause_live: bool,
    pub alert_text: String,
}

#[derive(Default, Clone)]
pub struct EngineStats {
    pub recording: bool,
    pub record_secs: u64,
    pub record_path: String,
    pub streaming: bool,
    /// True between Start Streaming and RTMP publish/failure, with
    /// a human stage label so the button never looks hung.
    pub stream_connecting: bool,
    pub stream_stage: String,
    /// 1.0.37: RTMP dropped but the LIVE session is kept and
    /// auto-reconnecting with backoff; no manual Start click.
    pub stream_reconnecting: bool,
    pub stream_reconnect_attempt: u32,
    pub stream_secs: u64,
    pub stream_bitrate_kbps: u32,
    pub dropped_frames: u64,
    /// RTMP send-queue backlog (KB) + video frames dropped to
    /// protect audio + TTS underruns: honest LIVE health (1.0.34).
    pub rtmp_queue_kb: u32,
    pub rtmp_dropped_video: u64,
    pub tts_underruns: u64,
    pub tts_queued_secs: f32,
    pub encoded_frames: u64,
    pub fps_actual: f32,
    pub encoder_load_pct: f32,
    /// 1.0.54 live stage timings (EMA ms, 0 = not measured yet):
    /// compose + encode measured by the engine, preview upload
    /// measured by the UI via perf::record_upload_ms. Mirrors
    /// perf::stage_timings() for the status bar.
    pub compose_ms: f32,
    pub encode_ms: f32,
    pub upload_ms: f32,
    /// Adaptive governor: 0 normal, 1 shedding non-LIVE work
    /// (stage fps/transitions/vcam), 2/3 also shedding LIVE
    /// video frames. Audio is never shed.
    pub perf_level: u8,
    pub governor_skipped: u64,
    pub last_error: Option<String>,
    pub events: Vec<String>,
    pub dual_recording: bool,
    pub dual_streaming: bool,
    pub dual_record_path: String,
    /// actual primary output size/rate (0 until output first starts);
    /// follows the selected preset, dual output mirrors it rotated
    pub output_width: u32,
    pub output_height: u32,
    pub output_fps: u32,
    pub encoder_name: String,
    /// 1.0.40: why the active encoder is a software fallback (exact
    /// Media Foundation failure), `None` when hardware is encoding
    /// or software was chosen deliberately. Shown in the status bar
    /// hover / Settings so "software fallback" is never a mystery.
    pub encoder_fallback_reason: Option<String>,
    pub replay_buffered_secs: f32,
    /// Non-fatal warning the UI should surface (e.g. as a notice):
    /// output is running, but not exactly as configured. Set when a
    /// recording starts in a degraded mode, cleared on stop / next
    /// start. The same text is also pushed to `events`.
    pub warning: Option<String>,
}

/// Encoder preference from `Profile::encoder_pref`
/// ("auto" | "hardware" | "software").
///
/// The three modes are genuinely different:
/// - `Auto`: Media Foundation hardware when available, otherwise
///   OpenH264 software, silently (the fallback still shows in
///   `EngineStats::encoder_name`).
/// - `Hardware`: Media Foundation is mandatory. If no hardware
///   encoder can be opened — or it fails mid-output — output fails
///   with an honest error instead of quietly using software.
/// - `Software`: OpenH264 only, hardware never probed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EncoderPref {
    Auto,
    Hardware,
    Software,
}

impl EncoderPref {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hardware" | "hw" | "mf" => EncoderPref::Hardware,
            "software" | "sw" | "openh264" => EncoderPref::Software,
            // "auto" and anything unrecognised (legacy/hand-edited
            // profiles) keep the forgiving behaviour.
            _ => EncoderPref::Auto,
        }
    }
}

/// Multi-track audio (mix + mic + desktop + extras) is only muxed
/// into MKV; MP4/FLV recordings carry the mix track only. Returns
/// the honest warning to show when the user asked for multi-track
/// but the chosen container cannot hold it, `None` otherwise.
pub fn multitrack_warning(
    multitrack: bool,
    format: RecordFormat,
    language_id: bool,
) -> Option<String> {
    if !multitrack || format == RecordFormat::Mkv {
        return None;
    }
    Some(if language_id {
        format!(
            "Rekaman multi-track hanya bisa di MKV. Format {} hanya menyimpan satu track audio (mix), jadi track mikrofon/desktop terpisah tidak ikut terekam. Ganti format ke MKV di Pengaturan > Output kalau butuh multi-track.",
            format.label()
        )
    } else {
        format!(
            "Multi-track recording only works with MKV. {} keeps a single audio track (the mix), so the separate mic/desktop tracks will not be recorded. Switch the record format to MKV in Settings > Output for multi-track.",
            format.label()
        )
    })
}

pub type SharedStats = Arc<Mutex<EngineStats>>;
pub type SharedConfig = Arc<Mutex<Arc<EngineConfig>>>;
pub type SharedProviders = Arc<Mutex<HashMap<u64, SharedProvider>>>;

pub enum EngineCmd {
    StartRecord(PathBuf),
    StopRecord,
    StartStream {
        url: String,
        key: String,
        youtube: Option<(String, String)>,
    },
    StopStream,
    SaveReplay {
        secs: u32,
        path: PathBuf,
    },
    Shutdown,
}

/// Latest composed program frame from the engine (1.0.54), for
/// the LIVE preview: the UI reads this instead of composing the
/// scene a second time. The frame is the exact output frame
/// (primary orientation, output resolution); the UI downscales
/// for its texture upload. `seq` increments only when a new
/// frame is published, so the UI can skip re-uploading an
/// unchanged frame (idle compose-cache hits and governor-skipped
/// ticks do not bump it). `captured_at` lets the UI judge
/// staleness; the slot is cleared when output stops, so `None`
/// means the engine is not composing (UI falls back to its own
/// preview compose, e.g. before going LIVE).
#[derive(Clone)]
pub struct OutputFrame {
    pub frame: Arc<Frame>,
    pub seq: u64,
    pub captured_at: Instant,
    /// Audio-clock presentation timestamp of this frame.
    pub pts_ms: u64,
    pub orientation: Orientation,
}

pub type SharedOutputFrame = Arc<Mutex<Option<OutputFrame>>>;

pub struct Engine {
    pub stats: SharedStats,
    pub config: SharedConfig,
    output_frame: SharedOutputFrame,
    tx: std::sync::mpsc::Sender<EngineCmd>,
    handle: Option<std::thread::JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl Engine {
    pub fn start(profile: Profile, audio: SharedAudio, providers: SharedProviders) -> Self {
        let stats: SharedStats = Arc::new(Mutex::new(EngineStats::default()));
        let config: SharedConfig = Arc::new(Mutex::new(Arc::new(EngineConfig {
            program_scene: profile.active_scene,
            profile,
            pause_live: false,
            alert_text: String::new(),
        })));
        let output_frame: SharedOutputFrame = Arc::new(Mutex::new(None));
        let (tx, rx) = std::sync::mpsc::channel();
        let running = Arc::new(AtomicBool::new(true));
        let handle = {
            let stats = stats.clone();
            let config = config.clone();
            let output_frame = output_frame.clone();
            let running = running.clone();
            std::thread::spawn(move || {
                run_engine(rx, stats, config, audio, providers, running, output_frame);
            })
        };
        Self {
            stats,
            config,
            output_frame,
            tx,
            handle: Some(handle),
            running,
        }
    }
    pub fn send(&self, cmd: EngineCmd) {
        let _ = self.tx.send(cmd);
    }
    /// Latest engine-composed program frame for the LIVE preview
    /// (see OutputFrame). Cheap: one mutex lock + Arc clone, no
    /// frame copy. Compare `seq` with the last uploaded frame to
    /// skip redundant texture uploads.
    pub fn latest_output_frame(&self) -> Option<OutputFrame> {
        poison_lock(&self.output_frame).clone()
    }
    /// Shared handle to the same slot, for UI code that prefers
    /// holding it directly. Prefer latest_output_frame().
    pub fn output_frame_handle(&self) -> SharedOutputFrame {
        self.output_frame.clone()
    }
    pub fn shutdown(mut self) {
        self.send(EngineCmd::Shutdown);
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Reconnect result tagged with the generation + target it was
/// spawned for (1.0.41).
type ReconnectRx =
    std::sync::mpsc::Receiver<(u64, (String, String), Result<RtmpSink, String>)>;

/// True only when a reconnect result still belongs to the
/// current session: same generation AND same target AND the
/// user still wants that target (1.0.41). Stop/Start/target
/// changes bump the generation, so stale results drop here.
pub fn reconnect_result_current(
    current_gen: u64,
    result_gen: u64,
    current_target: &Option<(String, String)>,
    result_target: &(String, String),
) -> bool {
    current_gen == result_gen
        && current_target.as_ref() == Some(result_target)
}

/// What StartStream should do for one output (1.0.41), pure +
/// tested: same target already live/reconnecting = no-op;
/// different target = retire the old session safely first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartAction {
    NoOp,
    Connect,
    ReplaceTarget,
}
pub fn start_stream_action(
    live_or_reconnecting: bool,
    current_target: &Option<(String, String)>,
    wanted: &(String, String),
) -> StartAction {
    match current_target {
        Some(t) if t == wanted && live_or_reconnecting => StartAction::NoOp,
        Some(t) if t != wanted && live_or_reconnecting => {
            StartAction::ReplaceTarget
        }
        _ => StartAction::Connect,
    }
}

/// An output survives StopRecord while any stream session is
/// live OR reconnecting (1.0.41): StopRecord must never kill a
/// reconnecting stream by dropping its Output.
pub fn output_keeps_streaming(
    rtmp: bool,
    youtube: bool,
    stream_target: bool,
    youtube_target: bool,
) -> bool {
    rtmp || youtube || stream_target || youtube_target
}

/// Program scene with empty-profile safety (1.0.41): a profile
/// with zero scenes renders the empty fallback, never panics
/// on `scenes[0]`.
pub fn program_scene_or_empty<'a>(
    scenes: &'a [Scene],
    program_scene: usize,
    empty: &'a Scene,
) -> &'a Scene {
    scenes
        .get(program_scene)
        .or_else(|| scenes.first())
        .unwrap_or(empty)
}

fn log_event(stats: &SharedStats, msg: String) {
    let mut st = poison_lock(&stats);
    st.events.push(msg);
    if st.events.len() > 100 {
        st.events.remove(0);
    }
}

struct Output {
    orientation: Orientation,
    preset: OutputPreset,
    encoders: Encoders,
    width: u32,
    height: u32,
    fps: u32,
    started: Instant,
    frame_index: u64,
    muxer: Option<TrackMuxer>,
    youtube: Option<RtmpSink>,
    youtube_headers_sent: bool,
    replay: crate::extras::ReplayBuffer,
    replay_asc: Vec<u8>,
    track_encoders: Vec<crate::encode::AacTrackEncoder>,
    hw_encoder: Option<crate::mfenc::MfH264Encoder>,
    encoder_name: String,
    encoder_fallback_reason: Option<String>,
    encoder_pref: EncoderPref,
    /// One-time note for the event log (Auto software fallback).
    encoder_note: Option<String>,
    /// True only while the open muxer really has extra audio tracks
    /// (multi-track MKV). Gates the extra AAC encoders so MP4/FLV
    /// does not burn CPU encoding tracks that would be dropped.
    multitrack_active: bool,
    multitrack_warned: bool,
    /// Hardware encoder failed mid-output in Hardware mode: this
    /// output must be torn down, never continued on software.
    dead: bool,
    record_path: Option<PathBuf>,
    rtmp: Option<RtmpSink>,
    headers_sent: bool,
    /// Reconnect state (1.0.37): target kept while the user wants
    /// to stream; cleared only by manual Stop.
    stream_target: Option<(String, String)>,
    youtube_target: Option<(String, String)>,
    reconnect_at: Option<Instant>,
    reconnect_attempt: u32,
    /// 1.0.41 generation guard: bumped on Stop / target change.
    /// A reconnect result carrying an older generation (or a
    /// different target) is dropped, never installed.
    stream_gen: u64,
    reconnect_rx: Option<ReconnectRx>,
    youtube_reconnect_at: Option<Instant>,
    youtube_reconnect_attempt: u32,
    youtube_gen: u64,
    youtube_reconnect_rx: Option<ReconnectRx>,
    force_keyframe: bool,
    /// 1.0.38 idle compose cache: (key, frame) reused while the
    /// capture frame + HUD are unchanged and Adi AI is not
    /// speaking/gift-animating. Compose was running at full
    /// output fps even though the idle stage only changes ~8x/s.
    compose_cache: Option<(u64, Arc<Frame>)>,
    /// 1.0.52: reused compose target (taken out during the tick,
    /// put back after encode) -- no fresh multi-MB frame alloc
    /// + zeroing at output fps.
    compose_scratch: Frame,
    nv12_buf: Vec<u8>,
    /// Hardware-encoder input drops already counted into stats.
    hw_dropped_seen: u64,
    audio_pts_samples: u64,
    audio_fed_samples: u64,
    last_pts_ms: u64,
    /// 1.0.44: RTMP timestamps rebase to ~0 at each publish.
    /// The output clock starts when the output is created
    /// (record/replay/preview can predate Start by minutes);
    /// ingest that receives a first timestamp of e.g. 600000 ms
    /// buffers instead of showing the LIVE promptly.
    stream_pts_base: Option<u64>,
    youtube_pts_base: Option<u64>,
}

impl Output {
    fn new(profile: &Profile) -> Result<Self, String> {
        Self::new_orientation(profile, profile.orientation)
    }
    fn new_orientation(profile: &Profile, orientation: Orientation) -> Result<Self, String> {
        // Both orientations use the same selected preset class, so dual
        // output is e.g. 1920x1080 + 1080x1920 at 1080p60.
        let preset = profile.output_preset();
        let (width, height) = preset.canvas_size(orientation);
        let safe_kbps = preset.safe_video_bitrate_kbps(profile.video_bitrate_kbps);
        let encoders = Encoders::new_for_output(
            preset,
            orientation,
            safe_kbps,
            profile.audio_bitrate_kbps,
        )?;
        let encoder_pref = EncoderPref::parse(&profile.encoder_pref);
        let (hw_encoder, encoder_name, encoder_note, encoder_fallback_reason) = match encoder_pref {
            EncoderPref::Software => (None, "OpenH264 (software)".into(), None, None),
            EncoderPref::Auto | EncoderPref::Hardware => {
                match crate::mfenc::MfH264Encoder::new(
                    width,
                    height,
                    preset.fps,
                    safe_kbps,
                    None,
                ) {
                    Ok(hw) => {
                        // Exact MFT name + vendor, e.g.
                        // "AMDh264Encoder (AMD (AMF), Media Foundation
                        // hardware)" on a Ryzen/Vega laptop.
                        let name = format!(
                            "{} ({}, Media Foundation hardware)",
                            hw.name(),
                            crate::mfenc::vendor_from_name(hw.name())
                        );
                        (Some(hw), name, None, None)
                    }
                    Err(e) if encoder_pref == EncoderPref::Hardware => {
                        // Hardware means hardware: fail honestly
                        // instead of silently encoding on software.
                        return Err(if profile.language_id {
                            format!(
                                "Encoder hardware (Media Foundation) tidak tersedia di PC ini, dan Encoder diatur ke Hardware, jadi output tidak dimulai. Pilih Auto atau Software di Pengaturan > Output. Detail: {e}"
                            )
                        } else {
                            format!(
                                "Hardware encoder (Media Foundation) is not available on this PC, and Encoder is set to Hardware, so output was not started. Choose Auto or Software in Settings > Output. Details: {e}"
                            )
                        });
                    }
                    Err(e) => (
                        None,
                        "OpenH264 (software fallback)".into(),
                        Some(format!(
                            "Auto encoder: no Media Foundation hardware encoder available ({e}); using OpenH264 software."
                        )),
                        Some(e),
                    ),
                }
            }
        };
        Ok(Self {
            orientation,
            preset,
            encoders,
            width,
            height,
            fps: preset.fps,
            started: Instant::now(),
            frame_index: 0,
            muxer: None,
            youtube: None,
            youtube_headers_sent: false,
            replay: crate::extras::ReplayBuffer::new(profile.replay_secs.max(30)),
            replay_asc: Vec::new(),
            track_encoders: Vec::new(),
            hw_encoder,
            encoder_name,
            encoder_fallback_reason,
            encoder_pref,
            encoder_note,
            multitrack_active: false,
            multitrack_warned: false,
            dead: false,
            record_path: None,
            rtmp: None,
            headers_sent: false,
            stream_target: None,
            youtube_target: None,
            reconnect_at: None,
            reconnect_attempt: 0,
            stream_gen: 0,
            reconnect_rx: None,
            youtube_reconnect_at: None,
            youtube_reconnect_attempt: 0,
            youtube_gen: 0,
            youtube_reconnect_rx: None,
            force_keyframe: false,
            compose_cache: None,
            compose_scratch: Frame::default(),
            nv12_buf: Vec::new(),
            hw_dropped_seen: 0,
            audio_pts_samples: 0,
            audio_fed_samples: 0,
            last_pts_ms: 0,
            stream_pts_base: None,
            youtube_pts_base: None,
        })
    }
}

/// 1.0.38: key for the idle compose cache. Some only when the
/// scene is made of static/AI-host sources, Adi AI is neither
/// speaking nor gift-animating, and there is no transition/alert/
/// pause overlay animating on top. Capture frame identity + HUD
/// text fields capture every visual change in that state; the
/// LISTENING waveform is static, so reusing the composed frame
/// is pixel-identical.
fn idle_compose_key(
    scene: &Scene,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    program_scene: usize,
    hud: &crate::cohost::HudState,
    speaking: bool,
) -> Option<u64> {
    use crate::model::SourceKind;
    if !scene.sources.iter().filter(|s| s.visible).all(|s| {
        matches!(
            s.kind,
            SourceKind::AiCohost | SourceKind::Color | SourceKind::Text | SourceKind::Image
        )
    }) {
        return None;
    }
    if speaking || hud.gift_active() {
        return None;
    }
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    program_scene.hash(&mut h);
    // 1.0.52: order-independent capture-frame identity hash
    // (wrapping sum of per-entry mixes) -- no Vec + sort alloc
    // per output per tick. Same set of (id, frame) pairs always
    // yields the same key regardless of HashMap iteration order.
    let mut frames_mix: u64 = 0;
    for (id, f) in capture_frames.iter() {
        let mut x = id ^ (Arc::as_ptr(f) as u64).rotate_left(17);
        // splitmix64 finalizer
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        frames_mix = frames_mix.wrapping_add(x ^ (x >> 31));
    }
    frames_mix.hash(&mut h);
    capture_frames.len().hash(&mut h);
    hud.enabled.hash(&mut h);
    hud.name.hash(&mut h);
    hud.caption.hash(&mut h);
    hud.viewer.hash(&mut h);
    hud.persona.hash(&mut h);
    hud.color.hash(&mut h);
    hud.style.hash(&mut h);
    hud.gift_goal_current.hash(&mut h);
    hud.gift_goal_target.hash(&mut h);
    hud.head_status.hash(&mut h);
    hud.reader_live.hash(&mut h);
    hud.board_question.hash(&mut h);
    hud.board_text.hash(&mut h);
    hud.subtitle_source.hash(&mut h);
    for src in &scene.sources {
        src.id.hash(&mut h);
        src.visible.hash(&mut h);
        ((src.x * 1000.0) as i32).hash(&mut h);
        ((src.y * 1000.0) as i32).hash(&mut h);
        ((src.w * 1000.0) as i32).hash(&mut h);
        ((src.h * 1000.0) as i32).hash(&mut h);
        src.text.hash(&mut h);
        src.color.hash(&mut h);
        src.opacity.to_bits().hash(&mut h);
    }
    Some(h.finish())
}

fn pause_scene(orientation: Orientation) -> Scene {
    let mut p = Profile::default();
    p.orientation = orientation;
    let mut scene = Scene {
        name: "Pause".into(),
        sources: vec![],
    };
    let mut bg = p.new_source(crate::model::SourceKind::Color);
    bg.color = [10, 10, 18];
    scene.sources.push(bg);
    let mut t = p.new_source(crate::model::SourceKind::Text);
    t.text = "Pause LIVE\nBe right back".into();
    t.y = 0.40;
    t.h = 0.20;
    t.font_size = 72.0;
    scene.sources.push(t);
    scene
}

fn other_orientation(o: Orientation) -> Orientation {
    o.other()
}

fn dual_record_path(path: &PathBuf, orientation: Orientation) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "AdiStudio".into());
    let suffix = match orientation {
        Orientation::Landscape => "landscape",
        Orientation::Portrait => "portrait",
    };
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "mp4".into());
    path.with_file_name(format!("{stem}-{suffix}.{ext}"))
}

fn ensure_output(
    outputs: &mut Vec<Output>,
    profile: &Profile,
    orientation: Orientation,
    stats: &SharedStats,
) -> bool {
    if let Some(existing) = outputs.iter().find(|o| o.orientation == orientation) {
        if existing.preset == profile.output_preset()
            && existing.encoder_pref == EncoderPref::parse(&profile.encoder_pref)
        {
            return true;
        }
        // Preset changed since this output was created: retire the stale
        // encoder instead of recording/streaming at the old size/rate.
        let mut stale: Vec<Output> = Vec::new();
        let mut i = 0;
        while i < outputs.len() {
            if outputs[i].orientation == orientation {
                stale.push(outputs.remove(i));
            } else {
                i += 1;
            }
        }
        finish_outputs(&mut stale, stats);
    }
    match Output::new_orientation(profile, orientation) {
        Ok(mut o) => {
            if let Some(note) = o.encoder_note.take() {
                log_event(stats, note);
            }
            outputs.push(o);
            true
        }
        Err(e) => {
            poison_lock(&stats).last_error = Some(e);
            false
        }
    }
}

/// 1.0.52 frame pacer: absolute-deadline scheduling instead of
/// the old relative `sleep(frame_dur - elapsed)`. Relative sleep
/// drifts: command handling before the tick and Windows sleep
/// overshoot (~1-15 ms) were added to every period, so output
/// ran below target fps with jittery frame times. Here slots
/// sit on a fixed grid (t0 + n*frame_dur): an overshoot shortens
/// the next sleep, and a spike that overruns a whole slot
/// resyncs to now instead of bursting catch-up frames into the
/// encoder. Pure logic over Durations, unit-tested; `now` is
/// measured from any fixed epoch by the caller.
#[derive(Default)]
pub(crate) struct FramePacer {
    /// Start time of the current slot, if anchored.
    slot: Option<Duration>,
    frame_dur: Duration,
}

impl FramePacer {
    pub fn reset(&mut self) {
        self.slot = None;
    }

    /// Anchor the grid at a tick start (first tick, or after a
    /// reset / fps change). Later ticks keep the grid.
    pub fn begin_tick(&mut self, now: Duration, frame_dur: Duration) {
        if self.slot.is_none() || self.frame_dur != frame_dur {
            self.slot = Some(now);
            self.frame_dur = frame_dur;
        }
    }

    /// Pace repeated events (browser screencast acks) at least
    /// `interval` apart on an absolute grid: returns how long to
    /// wait before firing. First event fires immediately; sleep
    /// overshoot shortens the next wait; a long gap resyncs
    /// instead of bursting. Interval may change between calls
    /// (idle <-> speaking stage fps).
    pub fn pace_from_last(&mut self, now: Duration, interval: Duration) -> Duration {
        match self.slot {
            None => {
                self.slot = Some(now);
                Duration::ZERO
            }
            Some(last) => {
                let candidate = last + interval;
                if now < candidate {
                    self.slot = Some(candidate);
                    candidate - now
                } else if now < candidate + interval {
                    self.slot = Some(candidate);
                    Duration::ZERO
                } else {
                    self.slot = Some(now);
                    Duration::ZERO
                }
            }
        }
    }

    /// Absolute deadline of the current slot start, for
    /// wait_until. Prefer this over `Instant::now() + sleep`:
    /// recomputing from a later `now` re-adds the microseconds
    /// spent between after_tick and the wait to every period.
    pub fn next_deadline(&self, epoch: Instant) -> Option<Instant> {
        self.slot.map(|slot| epoch + slot)
    }

    /// Call at the end of a tick. Returns (sleep, missed_slots):
    /// how long to wait before the next tick, and how many whole
    /// slots were overrun by a spike (dropped, never burst).
    pub fn after_tick(&mut self, now: Duration, frame_dur: Duration) -> (Duration, u64) {
        self.begin_tick(now, frame_dur);
        let slot = self.slot.unwrap();
        let next = slot + frame_dur;
        if now < next {
            self.slot = Some(next);
            (next - now, 0)
        } else if now < next + frame_dur {
            // Late by less than one frame: next tick immediately,
            // the following slot stays on grid so the interval
            // after it shortens and cadence is recovered.
            self.slot = Some(next);
            (Duration::ZERO, 0)
        } else {
            // Spike: whole slots overrun. Resync the grid to now
            // so recovery is one frame, not a catch-up burst.
            let missed = ((now - next).as_micros() / frame_dur.as_micros().max(1)) as u64 + 1;
            self.slot = Some(now);
            (Duration::ZERO, missed)
        }
    }
}

/// Sleep until an absolute deadline, spinning only the final
/// `spin` slice. Windows sleep granularity can overshoot by
/// several ms; a <=1 ms spin at level 0 keeps frame times even
/// without burning a core (the governor disables it when the
/// CPU is already saturated).
pub(crate) fn wait_until(deadline: Instant, spin: Duration) {
    let now = Instant::now();
    if now >= deadline {
        return;
    }
    let remaining = deadline - now;
    if remaining > spin {
        std::thread::sleep(remaining - spin);
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

/// Current governor level, published for the browser stage
/// thread (stage fps is shed before LIVE quality, see below).
static PERF_LEVEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub(crate) fn perf_level() -> u8 {
    PERF_LEVEL.load(Ordering::Relaxed)
}

fn publish_perf_level(level: u8) {
    PERF_LEVEL.store(level, Ordering::Relaxed);
}

/// Adaptive performance governor (1.0.39, reordered 1.0.52).
/// When measured tick load stays saturated (Ryzen 3 laptop:
/// stage browser + UI + compose + encode competing), degrade
/// in steps that protect the LIVE first:
///   level 1: shed NON-LIVE work only -- stage fps (browser.rs
///            reads perf_level()), scene-transition rendering,
///            virtual-camera publish. LIVE frames untouched.
///   level 2: additionally encode 2 of 3 LIVE frames.
///   level 3: additionally encode every other LIVE frame.
/// Audio is never shed; keyframes are never shed; recovery
/// needs sustained headroom (hysteresis, no flapping).
#[derive(Default)]
pub struct PerfGovernor {
    pub level: u8,
    ema_load: f32,
    hot_streak: u32,
    cool_streak: u32,
}
impl PerfGovernor {
    pub fn update(&mut self, load_pct: f32) -> u8 {
        self.ema_load = if self.ema_load == 0.0 {
            load_pct
        } else {
            self.ema_load * 0.85 + load_pct * 0.15
        };
        if self.ema_load > 92.0 {
            self.hot_streak += 1;
            self.cool_streak = 0;
        } else if self.ema_load < 62.0 {
            self.cool_streak += 1;
            self.hot_streak = 0;
        } else {
            self.hot_streak = 0;
            self.cool_streak = 0;
        }
        // Level 1 is harmless to the LIVE, so it may engage
        // after ~1 s of saturation; deeper levels keep the
        // slower 1.5 s step.
        let hot_needed = if self.level == 0 { 30 } else { 45 };
        if self.hot_streak >= hot_needed && self.level < 3 {
            self.level += 1;
            self.hot_streak = 0;
        } else if self.cool_streak >= 180 && self.level > 0 {
            self.level -= 1;
            self.cool_streak = 0;
        }
        self.level
    }
    /// Non-LIVE work (stage fps, transitions, vcam) is shed
    /// from level 1, before any LIVE frame is dropped.
    pub fn shed_non_live(&self) -> bool {
        self.level >= 1
    }
    pub fn skip_video(&self, frame_index: u64, force_key: bool) -> bool {
        if force_key {
            return false;
        }
        match self.level {
            2 => frame_index % 3 == 2,
            3 => frame_index % 2 == 1,
            _ => false,
        }
    }
}

fn run_engine(
    rx: std::sync::mpsc::Receiver<EngineCmd>,
    stats: SharedStats,
    config: SharedConfig,
    audio: SharedAudio,
    providers: SharedProviders,
    running: Arc<AtomicBool>,
    output_frame: SharedOutputFrame,
) {
    let mut outputs: Vec<Output> = Vec::new();
    let mut images = ImageCache::new();
    let mut transition: Option<(Scene, Instant, u32)> = None;
    let mut last_program_scene: Option<usize> = None;
    // (orientation, dual, preset, encoder pref) outputs were built for
    let mut last_output_cfg: Option<(Orientation, bool, OutputPreset, EncoderPref)> = None;
    let mut governor = PerfGovernor::default();
    let mut governor_skipped: u64 = 0;
    // 1.0.52 pacing + per-tick scratch state (capacity retained).
    let mut pacer = FramePacer::default();
    let engine_epoch = Instant::now();
    let mut prev_tick_start: Option<Instant> = None;
    let mut fps_ema: f32 = 0.0;
    let mut capture_frames: HashMap<u64, Arc<Frame>> = HashMap::new();
    let empty_scene = Scene {
        name: String::new(),
        sources: Vec::new(),
    };
    let mut pause_scenes: [Option<Scene>; 2] = [None, None];
    let mut from_scratch = Frame::default();
    let mut trans_scratch = Frame::default();
    // 1.0.54 preview publish: composed scratch frames are moved
    // into an Arc for the UI (no clone); buffers the UI has
    // finished with are reclaimed into this small pool and
    // become the next compose scratch, so steady state allocates
    // nothing per tick. Pool cap 2 (+1 published +1 compose
    // cache) bounds the extra memory at output resolution.
    let mut preview_pool: Vec<Frame> = Vec::new();
    let mut preview_seq: u64 = 0;
    let empty_frames: HashMap<u64, Arc<Frame>> = HashMap::new();
    // Backoff for replay-only output creation: if creation fails
    // (e.g. Encoder = Hardware with no MF encoder), retrying every
    // 50 ms would spin and spam last_error. Retry at most every 5 s.
    let mut next_replay_retry = Instant::now();
    let mut pro_chain = crate::extras::ProChain::new(crate::extras::ProAudio::default());

    while running.load(Ordering::SeqCst) {
        loop {
            match rx.try_recv() {
                Ok(EngineCmd::Shutdown) => {
                    finish_outputs(&mut outputs, &stats);
                    *poison_lock(&output_frame) = None;
                    return;
                }
                Ok(EngineCmd::StartRecord(path)) => {
                    let profile = poison_lock(&config).profile.clone();
                    let primary_ok =
                        ensure_output(&mut outputs, &profile, profile.orientation, &stats);
                    if !primary_ok {
                        // e.g. Encoder = Hardware but no Media
                        // Foundation encoder exists: ensure_output
                        // already set last_error. Do not claim to be
                        // recording when nothing is.
                        let mut st = poison_lock(&stats);
                        st.recording = false;
                        st.dual_recording = false;
                        st.warning = None;
                        drop(st);
                        log_event(&stats, "Recording not started: output unavailable".into());
                        continue;
                    }
                    if profile.dual_output {
                        ensure_output(
                            &mut outputs,
                            &profile,
                            other_orientation(profile.orientation),
                            &stats,
                        );
                    }
                    for out in outputs.iter_mut() {
                        if out.muxer.is_some() || out.record_path.is_some() {
                            continue;
                        }
                        let p = if profile.dual_output {
                            dual_record_path(&path, out.orientation)
                        } else {
                            path.clone()
                        };
                        out.record_path = Some(p);
                    }
                    let dual_path = outputs
                        .iter()
                        .find(|o| o.orientation != profile.orientation)
                        .and_then(|o| o.record_path.clone())
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    // Multi-track only muxes into MKV; warn honestly
                    // (UI notice via stats.warning + session event)
                    // instead of silently recording the mix only.
                    let record_format =
                        RecordFormat::from_path(&path).unwrap_or(RecordFormat::Mp4);
                    let warning = multitrack_warning(
                        profile.multitrack,
                        record_format,
                        profile.language_id,
                    );
                    {
                        let mut st = poison_lock(&stats);
                        st.recording = true;
                        st.warning = warning.clone();
                        st.record_secs = 0;
                        st.record_path = if profile.dual_output {
                            dual_record_path(&path, profile.orientation)
                                .display()
                                .to_string()
                        } else {
                            path.display().to_string()
                        };
                        st.dual_recording = profile.dual_output && !dual_path.is_empty();
                        st.dual_record_path = dual_path;
                        st.last_error = None;
                    }
                    log_event(
                        &stats,
                        if profile.dual_output {
                            format!(
                                "Dual recording started (landscape + portrait): {}",
                                path.display()
                            )
                        } else {
                            format!("Recording started: {}", path.display())
                        },
                    );
                    if let Some(warning) = warning {
                        log_event(&stats, warning);
                    }
                }
                Ok(EngineCmd::StopRecord) => {
                    for out in outputs.iter_mut() {
                        finish_recording(out, &stats);
                    }
                    // 1.0.41: keep outputs whose stream is live
                    // OR reconnecting (target kept); StopRecord
                    // must not kill a reconnecting LIVE.
                    outputs.retain(|o| {
                        output_keeps_streaming(
                            o.rtmp.is_some(),
                            o.youtube.is_some(),
                            o.stream_target.is_some(),
                            o.youtube_target.is_some(),
                        )
                    });
                    let mut st = poison_lock(&stats);
                    st.dual_recording = false;
                    st.warning = None;
                }
                Ok(EngineCmd::StartStream { url, key, youtube }) => {
                    // Stage timings describe this LIVE, not the last.
                    crate::perf::reset_stage_timings();
                    {
                        let mut st = poison_lock(&stats);
                        st.stream_connecting = true;
                        st.stream_stage = "Menyiapkan encoder...".into();
                    }
                    let profile = poison_lock(&config).profile.clone();
                    ensure_output(&mut outputs, &profile, profile.orientation, &stats);
                    if profile.dual_output {
                        ensure_output(
                            &mut outputs,
                            &profile,
                            other_orientation(profile.orientation),
                            &stats,
                        );
                    }
                    let mut any_streaming = false;
                    let mut dual_streaming = false;
                    let mut started_new = false;
                    for out in outputs.iter_mut() {
                        let is_primary = out.orientation == profile.orientation;
                        let (u, k) = if is_primary {
                            (url.clone(), key.clone())
                        } else if !profile.dual_rtmp_url.trim().is_empty() {
                            // second orientation: full URL incl. key, or URL + same key
                            (profile.dual_rtmp_url.clone(), key.clone())
                        } else {
                            if out.rtmp.is_some() || out.stream_target.is_some() {
                                any_streaming = true;
                            }
                            continue;
                        };
                        // 1.0.41: Start during reconnect with the
                        // same target is a no-op (no second
                        // connect, attempt counter untouched); a
                        // different target retires the old session
                        // (generation bump drops its results).
                        let live_or_reconnecting = out.rtmp.is_some()
                            || out.reconnect_rx.is_some()
                            || out.reconnect_at.is_some();
                        match start_stream_action(
                            live_or_reconnecting,
                            &out.stream_target,
                            &(u.clone(), k.clone()),
                        ) {
                            StartAction::NoOp => {
                                any_streaming = true;
                                if !is_primary {
                                    dual_streaming = true;
                                }
                                continue;
                            }
                            StartAction::ReplaceTarget => {
                                out.stream_gen += 1;
                                out.rtmp = None;
                                out.headers_sent = false;
                                out.reconnect_rx = None;
                                out.reconnect_at = None;
                                out.reconnect_attempt = 0;
                            }
                            StartAction::Connect => {}
                        }
                        out.stream_gen += 1;
                        started_new = true;
                        out.stream_target = Some((u.clone(), k.clone()));
                        poison_lock(&stats).stream_stage =
                            "Menghubungkan ke server LIVE...".into();
                        match rtmp::parse_url(&u, &k)
                            .and_then(|parsed| RtmpClient::connect(&parsed))
                        {
                            Ok(client) => {
                                let verified = client.publish_verified();
                                out.rtmp = Some(RtmpSink::spawn(client));
                                out.headers_sent = false;
                                out.stream_pts_base = None;
                                // First frame after publish is an
                                // IDR + headers, not up to 2 s later
                                // at the next GOP boundary.
                                out.force_keyframe = true;
                                any_streaming = true;
                                if !is_primary {
                                    dual_streaming = true;
                                }
                                log_event(
                                    &stats,
                                    if verified {
                                        format!(
                                            "Stream connected ({} RTMP publish accepted by server)",
                                            out.orientation.label()
                                        )
                                    } else {
                                        format!(
                                            "Stream connected ({} RTMP sent; server gave no publish verdict yet)",
                                            out.orientation.label()
                                        )
                                    },
                                );
                            }
                            Err(e) if rtmp::is_publish_rejected(&e) => {
                                // Dead room/key: reconnecting the
                                // same key can never succeed and
                                // only fakes a running LIVE.
                                out.stream_target = None;
                                out.reconnect_at = None;
                                out.reconnect_rx = None;
                                let mut st = poison_lock(&stats);
                                st.last_error = Some(e.clone());
                                st.stream_reconnecting = false;
                                st.stream_stage = String::new();
                                drop(st);
                                log_event(
                                    &stats,
                                    format!("Stream rejected ({}): {e}", out.orientation.label()),
                                );
                            }
                            Err(e) => {
                                // Keep trying by itself (1.0.37):
                                // session wanted, reconnect scheduled.
                                any_streaming = true;
                                out.reconnect_attempt = 1;
                                out.reconnect_at =
                                    Some(Instant::now() + reconnect_backoff(0));
                                let mut st = poison_lock(&stats);
                                st.last_error = Some(e.clone());
                                st.stream_reconnecting = true;
                                st.stream_reconnect_attempt = 1;
                                st.stream_stage =
                                    "Koneksi putus, menyambung ulang... (percobaan 1)".into();
                                drop(st);
                                log_event(
                                    &stats,
                                    format!("Stream failed ({}), auto-reconnect: {e}", out.orientation.label()),
                                );
                            }
                        }
                    }
                    if let Some((yt_url, yt_key)) = &youtube {
                        if let Some(out) = outputs
                            .iter_mut()
                            .find(|o| o.orientation == profile.orientation)
                        {
                            let yt_wanted = (yt_url.clone(), yt_key.clone());
                            let yt_live = out.youtube.is_some()
                                || out.youtube_reconnect_rx.is_some()
                                || out.youtube_reconnect_at.is_some();
                            match start_stream_action(
                                yt_live,
                                &out.youtube_target,
                                &yt_wanted,
                            ) {
                                StartAction::NoOp => {}
                                action => {
                                    if action == StartAction::ReplaceTarget {
                                        out.youtube = None;
                                        out.youtube_headers_sent = false;
                                        out.youtube_reconnect_rx = None;
                                        out.youtube_reconnect_at = None;
                                        out.youtube_reconnect_attempt = 0;
                                    }
                                    out.youtube_gen += 1;
                                    out.youtube_target = Some(yt_wanted);
                                match rtmp::parse_url(yt_url, yt_key)
                                    .and_then(|parsed| RtmpClient::connect(&parsed))
                                {
                                    Ok(client) => {
                                        out.youtube = Some(RtmpSink::spawn(client));
                                        out.youtube_headers_sent = false;
                                        log_event(&stats, "YouTube double stream connected".into());
                                    }
                                    Err(e) => {
                                        out.youtube_reconnect_attempt = 1;
                                        out.youtube_reconnect_at = Some(
                                            Instant::now() + reconnect_backoff(0),
                                        );
                                        poison_lock(&stats).last_error = Some(format!(
                                            "YouTube stream failed, auto-reconnect: {e}"
                                        ));
                                    }
                                }
                                }
                            }
                        }
                    }
                    {
                        let mut st = poison_lock(&stats);
                        st.stream_connecting = false;
                        st.stream_stage = String::new();
                        st.streaming = any_streaming;
                        st.dual_streaming = dual_streaming;
                        if any_streaming && started_new {
                            // Only a genuinely new session resets
                            // the clock; Start-as-no-op during
                            // reconnect keeps the running timer.
                            st.stream_secs = 0;
                            st.last_error = None;
                        }
                        if outputs.iter().any(|o| o.rtmp.is_some())
                            && !outputs.iter().any(|o| {
                                o.rtmp.is_none() && o.stream_target.is_some()
                            })
                        {
                            st.stream_reconnecting = false;
                            st.stream_reconnect_attempt = 0;
                        }
                    }
                    outputs.retain(|o| {
                        o.rtmp.is_some()
                            || o.youtube.is_some()
                            || o.stream_target.is_some()
                            || o.youtube_target.is_some()
                            || o.record_path.is_some()
                            || o.muxer.is_some()
                    });
                }
                Ok(EngineCmd::SaveReplay { secs, path }) => {
                    let profile = poison_lock(&config).profile.clone();
                    ensure_output(&mut outputs, &profile, profile.orientation, &stats);
                    match outputs
                        .iter_mut()
                        .find(|o| o.orientation == profile.orientation)
                    {
                        Some(out) => {
                            let asc = if out.replay_asc.is_empty() {
                                out.encoders.asc().to_vec()
                            } else {
                                out.replay_asc.clone()
                            };
                            match out
                                .replay
                                .save_last(secs, &path, out.width, out.height, out.fps, &asc)
                            {
                                Ok(bytes) => log_event(
                                    &stats,
                                    format!(
                                        "Replay clip saved: {} ({:.1} MB)",
                                        path.display(),
                                        bytes as f64 / 1e6
                                    ),
                                ),
                                Err(e) => {
                                    poison_lock(&stats).last_error =
                                        Some(format!("Replay save failed: {e}"))
                                }
                            }
                        }
                        None => {
                            poison_lock(&stats).last_error =
                                Some("Replay buffer not running yet".into())
                        }
                    }
                }
                Ok(EngineCmd::StopStream) => {
                    for out in outputs.iter_mut() {
                        out.rtmp = None;
                        out.youtube = None;
                        out.youtube_headers_sent = false;
                        out.headers_sent = false;
                        out.stream_pts_base = None;
                        out.youtube_pts_base = None;
                        // Manual stop ends reconnect too, instantly.
                        // Generation bump (1.0.41): any reconnect
                        // result already in flight is now stale.
                        out.stream_gen += 1;
                        out.youtube_gen += 1;
                        out.reconnect_attempt = 0;
                        out.youtube_reconnect_attempt = 0;
                        out.stream_target = None;
                        out.youtube_target = None;
                        out.reconnect_at = None;
                        out.reconnect_rx = None;
                        out.youtube_reconnect_at = None;
                        out.youtube_reconnect_rx = None;
                    }
                    {
                        let mut st = poison_lock(&stats);
                        st.streaming = false;
                        st.dual_streaming = false;
                        st.stream_reconnecting = false;
                        st.stream_stage = String::new();
                        st.stream_bitrate_kbps = 0;
                    }
                    log_event(&stats, "Stream stopped".into());
                    outputs.retain(|o| {
                        o.record_path.is_some() || o.muxer.is_some() || o.youtube.is_some()
                    });
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finish_outputs(&mut outputs, &stats);
                    return;
                }
            }
        }

        if outputs.is_empty() {
            let profile = poison_lock(&config).profile.clone();
            if profile.replay_secs > 0 && Instant::now() >= next_replay_retry {
                if !ensure_output(&mut outputs, &profile, profile.orientation, &stats) {
                    next_replay_retry = Instant::now() + Duration::from_secs(5);
                }
            }
            if outputs.is_empty() {
                // No output: stage/preview get full rate again and
                // the next start re-anchors pacing + governor.
                governor = PerfGovernor::default();
                publish_perf_level(0);
                pacer.reset();
                prev_tick_start = None;
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        }

        // 1.0.37 auto-reconnect poll: spawn due attempts off-thread,
        // collect results, resend headers + force a keyframe on
        // success. Timestamps keep running from the audio clock, so
        // the republish continues the same LIVE session/room.
        // 1.0.41: results are generation+target tagged; a result
        // from before Stop/Start/target-change is dropped.
        for out in outputs.iter_mut() {
            if out.rtmp.is_none() && out.reconnect_rx.is_none() {
                if let (Some(target), Some(at)) = (&out.stream_target, out.reconnect_at) {
                    if Instant::now() >= at {
                        out.reconnect_rx =
                            Some(spawn_reconnect(target.clone(), out.stream_gen));
                        out.reconnect_at = None;
                    }
                }
            }
            if let Some(rx) = &out.reconnect_rx {
                match rx.try_recv() {
                    Ok((gen, target, result))
                        if !reconnect_result_current(
                            out.stream_gen,
                            gen,
                            &out.stream_target,
                            &target,
                        ) =>
                    {
                        // Stale: Stop/Start/target changed while
                        // connecting. Drop the sink (disconnects)
                        // and leave scheduling to the new session.
                        drop(result);
                        out.reconnect_rx = None;
                        log_event(
                            &stats,
                            "Stale stream reconnect result dropped (session changed)"
                                .into(),
                        );
                    }
                    Ok((_, _, Ok(sink))) => {
                        out.rtmp = Some(sink);
                        out.headers_sent = false;
                        out.stream_pts_base = None;
                        out.force_keyframe = true;
                        out.reconnect_attempt = 0;
                        out.reconnect_rx = None;
                        let mut st = poison_lock(&stats);
                        st.streaming = true;
                        st.stream_reconnecting = false;
                        st.stream_reconnect_attempt = 0;
                        st.stream_stage = String::new();
                        st.last_error = None;
                        drop(st);
                        log_event(&stats, "Stream reconnected automatically".into());
                    }
                    Ok((_, _, Err(e))) if rtmp::is_publish_rejected(&e) => {
                        out.reconnect_rx = None;
                        out.reconnect_at = None;
                        out.stream_target = None;
                        let mut st = poison_lock(&stats);
                        st.streaming = false;
                        st.stream_reconnecting = false;
                        st.stream_stage = String::new();
                        st.last_error = Some(e.clone());
                        drop(st);
                        log_event(&stats, format!("Stream rejected on reconnect: {e}"));
                    }
                    Ok((_, _, Err(e))) => {
                        out.reconnect_rx = None;
                        out.reconnect_attempt += 1;
                        out.reconnect_at = Some(
                            Instant::now()
                                + reconnect_backoff(out.reconnect_attempt - 1),
                        );
                        let mut st = poison_lock(&stats);
                        st.streaming = true;
                        st.stream_reconnecting = true;
                        st.stream_reconnect_attempt = out.reconnect_attempt;
                        st.stream_stage = format!(
                            "Koneksi putus, menyambung ulang... (percobaan {})",
                            out.reconnect_attempt
                        );
                        st.last_error = Some(e);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        out.reconnect_rx = None;
                        if out.stream_target.is_some() {
                            out.reconnect_at = Some(
                                Instant::now()
                                    + reconnect_backoff(out.reconnect_attempt),
                            );
                        }
                    }
                }
            }
            if out.youtube.is_none() && out.youtube_reconnect_rx.is_none() {
                if let (Some(target), Some(at)) =
                    (&out.youtube_target, out.youtube_reconnect_at)
                {
                    if Instant::now() >= at {
                        out.youtube_reconnect_rx =
                            Some(spawn_reconnect(target.clone(), out.youtube_gen));
                        out.youtube_reconnect_at = None;
                    }
                }
            }
            if let Some(rx) = &out.youtube_reconnect_rx {
                match rx.try_recv() {
                    Ok((gen, target, result))
                        if !reconnect_result_current(
                            out.youtube_gen,
                            gen,
                            &out.youtube_target,
                            &target,
                        ) =>
                    {
                        drop(result);
                        out.youtube_reconnect_rx = None;
                        log_event(
                            &stats,
                            "Stale YouTube reconnect result dropped (session changed)"
                                .into(),
                        );
                    }
                    Ok((_, _, Ok(sink))) => {
                        out.youtube = Some(sink);
                        out.youtube_headers_sent = false;
                        out.youtube_reconnect_attempt = 0;
                        out.youtube_reconnect_rx = None;
                        log_event(&stats, "YouTube reconnected automatically".into());
                    }
                    Ok((_, _, Err(_))) => {
                        out.youtube_reconnect_rx = None;
                        out.youtube_reconnect_attempt += 1;
                        out.youtube_reconnect_at = Some(
                            Instant::now()
                                + reconnect_backoff(out.youtube_reconnect_attempt - 1),
                        );
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        out.youtube_reconnect_rx = None;
                        if out.youtube_target.is_some() {
                            out.youtube_reconnect_at = Some(
                                Instant::now()
                                    + reconnect_backoff(out.youtube_reconnect_attempt),
                            );
                        }
                    }
                }
            }
        }

        let cfg = poison_lock(&config).clone();
        let profile = &cfg.profile;
        let output_cfg = (
            profile.orientation,
            profile.dual_output,
            profile.output_preset(),
            EncoderPref::parse(&profile.encoder_pref),
        );
        if last_output_cfg.is_some() && last_output_cfg != Some(output_cfg) {
            finish_outputs(&mut outputs, &stats);
            *poison_lock(&output_frame) = None;
            log_event(
                &stats,
                format!(
                    "Output settings changed to {} {}; output restarted. Start record/stream again.",
                    profile.orientation.label(),
                    profile.output_preset().short_label()
                ),
            );
            last_output_cfg = Some(output_cfg);
            pacer.reset();
            prev_tick_start = None;
            continue;
        }
        last_output_cfg = Some(output_cfg);

        let fps = profile.effective_fps();
        // Microsecond precision matters at 60 FPS: 1000/60 in whole
        // milliseconds is 16 ms, which would run the output at 62.5 FPS.
        let frame_dur = Duration::from_micros(1_000_000 / fps as u64);
        let tick_start = Instant::now();
        pacer.begin_tick(tick_start.duration_since(engine_epoch), frame_dur);
        // Measured output rate (EMA of tick-start periods), not
        // the old 1/max(work, frame_dur) which always read <= fps
        // even when pacing drifted below it.
        if let Some(prev) = prev_tick_start {
            let period = tick_start.duration_since(prev).as_secs_f32();
            if period > 0.001 && period < 1.0 {
                let inst = 1.0 / period;
                fps_ema = if fps_ema == 0.0 { inst } else { fps_ema * 0.9 + inst * 0.1 };
            }
        }
        prev_tick_start = Some(tick_start);

        if last_program_scene != Some(cfg.program_scene) {
            if let Some(prev) = last_program_scene {
                if profile.transition != TransitionKind::Cut && profile.transition_ms > 0 {
                    if let Some(scene) = profile.scenes.get(prev) {
                        transition = Some((scene.clone(), Instant::now(), profile.transition_ms));
                    }
                }
            }
            last_program_scene = Some(cfg.program_scene);
        }
        // 1.0.52: smoothstep easing, wall-clock delta-time (fps-independent).
        let transition_t = transition.as_ref().map(|(_, started, dur)| {
            crate::extras::transition_progress_ms(started.elapsed().as_millis() as f32, *dur as f32)
        });
        if transition_t.map(|t| t >= 1.0).unwrap_or(false) {
            transition = None;
        }

        // Scratch map reused across ticks (capacity retained);
        // only Arc clones of the latest provider frames.
        capture_frames.clear();
        {
            let map = poison_lock(&providers);
            for (id, state) in map.iter() {
                if let Some(f) = &poison_lock(&state).frame {
                    capture_frames.insert(*id, f.clone());
                }
            }
        }
        // 1.0.41: empty-scene profile renders an empty scene
        // instead of panicking the engine thread on scenes[0].
        let scene = program_scene_or_empty(
            &profile.scenes,
            cfg.program_scene,
            &empty_scene,
        );

        // audio drained once, encoded into every output
        let primary_started = outputs[0].started;
        let audio_frames = {
            let target = (primary_started.elapsed().as_millis() as u64 * audio::SAMPLE_RATE as u64
                / 1000) as usize;
            let already = outputs[0].audio_fed_samples as usize;
            target
                .saturating_sub(already)
                .min(audio::SAMPLE_RATE as usize * 2)
        };
        for out in outputs.iter_mut() {
            out.audio_fed_samples += audio_frames as u64;
        }
        pro_chain.cfg = profile.pro_audio.clone();
        let tracks = if cfg.pause_live {
            let _ = audio::drain_tracks(&audio, audio_frames, 0.0, true, 0.0, true, &mut pro_chain);
            vec![vec![0f32; audio_frames * 2]; 4]
        } else {
            audio::drain_tracks(
                &audio,
                audio_frames,
                profile.mic_volume,
                profile.mic_muted,
                profile.desktop_volume,
                profile.desktop_muted,
                &mut pro_chain,
            )
        };
        // Borrow the mix track; cloning it was a ~13 KB alloc +
        // copy per tick for no reason (encode_audio takes a slice).
        let pcm: &[f32] = &tracks[0];

        let encode_start = Instant::now();
        for out in outputs.iter_mut() {
            // A/V sync: video timestamps come from the AUDIO sample
            // clock, not wall time, so a CPU stall cannot desync
            // lip-sync or make the server buffer (1.0.34).
            let pts_ms = (out.audio_fed_samples * 1000 / audio::SAMPLE_RATE as u64)
                .max(out.last_pts_ms + 1);
            out.last_pts_ms = pts_ms;
            let force_key = out.force_keyframe || out.frame_index % (out.fps as u64 * 2) == 0;
            // 1.0.39 governor: shed this video frame BEFORE compose
            // when saturated. Audio below still encodes/sends.
            let gov_skip = governor.skip_video(out.frame_index, force_key);
            if gov_skip {
                governor_skipped += 1;
            }
            // 1.0.38 idle compose cache (see idle_compose_key).
            let cache_key = if cfg.pause_live
                || transition.is_some()
                || (profile.alert_box && !cfg.alert_text.is_empty())
            {
                None
            } else {
                { let hud = crate::cohost::hud(); idle_compose_key(scene, &capture_frames, cfg.program_scene, &hud, hud.speaking()) }
            };
            let cache_hit = cache_key.is_some()
                && out
                    .compose_cache
                    .as_ref()
                    .map(|(k, f)| *k == cache_key.unwrap() && f.width == out.width && f.height == out.height)
                    .unwrap_or(false);
            // 1.0.52: compose into the output's reused scratch
            // frame; Arc frame only for idle-cache hits. The
            // effective frame is exactly one of: cache Arc,
            // scratch, or transition scratch.
            let compose_start = Instant::now();
            let mut scratch = std::mem::take(&mut out.compose_scratch);
            let mut frame: Option<Arc<Frame>> = None;
            let mut have_scratch = false;
            let mut have_trans = false;
            if gov_skip {
                // Governor level >= 2 only; audio still encodes.
            } else if cache_hit {
                frame = Some(out.compose_cache.as_ref().unwrap().1.clone());
            } else if cfg.pause_live {
                let idx = match out.orientation {
                    Orientation::Landscape => 0,
                    Orientation::Portrait => 1,
                };
                let pause = pause_scenes[idx].get_or_insert_with(|| pause_scene(out.orientation));
                compose::render_scene_output_into(
                    pause,
                    &[],
                    out.preset,
                    out.orientation,
                    &empty_frames,
                    &mut images,
                    profile.chatbox_message_limit,
                    &mut scratch,
                );
                have_scratch = true;
            } else {
                compose::render_scene_output_into(
                    scene,
                    &profile.scenes,
                    out.preset,
                    out.orientation,
                    &capture_frames,
                    &mut images,
                    profile.chatbox_message_limit,
                    &mut scratch,
                );
                have_scratch = true;
            }
            // 1.0.54: the idle compose cache is stored at the
            // publish step below from the same Arc handed to the
            // preview -- the old code cloned the whole scratch
            // frame here on every idle change.
            if cache_key.is_none() && !gov_skip {
                if let Some((_, old_cache)) = out.compose_cache.take() {
                    if let Ok(f) = Arc::try_unwrap(old_cache) {
                        if preview_pool.len() < 2 {
                            preview_pool.push(f);
                        }
                    }
                }
            }
            // Transition rendering is an effect: at governor
            // level >= 1 it is shed (cut to the new scene) before
            // any LIVE frame is dropped.
            if !governor.shed_non_live() {
                if let (Some((from_scene, _, _)), Some(t)) = (&transition, transition_t) {
                    if t < 1.0 && (have_scratch || frame.is_some()) {
                        compose::render_scene_output_into(
                            from_scene,
                            &profile.scenes,
                            out.preset,
                            out.orientation,
                            &capture_frames,
                            &mut images,
                            profile.chatbox_message_limit,
                            &mut from_scratch,
                        );
                        let cur: &Frame = if have_scratch {
                            &scratch
                        } else {
                            frame.as_deref().unwrap()
                        };
                        compose::transition_frame_into(
                            profile.transition,
                            &from_scratch,
                            cur,
                            t,
                            &mut trans_scratch,
                        );
                        have_trans = true;
                        have_scratch = false;
                        frame = None;
                    }
                }
            }
            if profile.alert_box && !cfg.alert_text.is_empty() && !cfg.pause_live {
                if have_trans {
                    compose::draw_alert(&mut trans_scratch, &cfg.alert_text);
                } else if have_scratch {
                    compose::draw_alert(&mut scratch, &cfg.alert_text);
                } else if let Some(f) = &mut frame {
                    compose::draw_alert(Arc::make_mut(f), &cfg.alert_text);
                }
            }
            if have_scratch || have_trans {
                // Real compose work only; idle cache hits would
                // drag the EMA toward a fake ~0.
                crate::perf::record_compose_ms(
                    compose_start.elapsed().as_secs_f32() * 1000.0,
                );
            }
            // Virtual camera is a non-LIVE consumer: at governor
            // level >= 1 publish every 3rd frame only.
            if out.orientation == profile.orientation
                && (!governor.shed_non_live() || out.frame_index % 3 == 0)
            {
                let f: Option<&Frame> = if have_trans {
                    Some(&trans_scratch)
                } else if have_scratch {
                    Some(&scratch)
                } else {
                    frame.as_deref()
                };
                if let Some(f) = f {
                    crate::vcam::publish_frame(f);
                }
            }
            out.force_keyframe = false;
            // 1.0.38: identical idle frame (compose cache hit) is
            // encoded at half rate; pts still comes from the audio
            // clock so players/RTMP see correct timing, and audio
            // below is never skipped. Speaking/gift frames are
            // never cache hits, so mouth motion keeps full fps.
            let skip_encode = gov_skip || (cache_hit && !force_key && out.frame_index % 2 == 1);
            let frame_ref: Option<&Frame> = if have_trans {
                Some(&trans_scratch)
            } else if have_scratch {
                Some(&scratch)
            } else {
                frame.as_deref()
            };
            let video_start = Instant::now();
            let video_result = if skip_encode || frame_ref.is_none() {
                Ok(Vec::new())
            } else if let Some(hw) = out.hw_encoder.as_mut() {
                compose::rgba_to_nv12_into(frame_ref.unwrap(), &mut out.nv12_buf);
                let hw_result = hw.encode_nv12(&out.nv12_buf, pts_ms, force_key);
                // Honest dropped-frame accounting for frames the
                // hardware encoder shed to stay realtime (1.0.42).
                let dropped_now = hw.dropped_input();
                if dropped_now > out.hw_dropped_seen {
                    poison_lock(&stats).dropped_frames +=
                        dropped_now - out.hw_dropped_seen;
                    out.hw_dropped_seen = dropped_now;
                }
                match hw_result {
                    Ok(list) if !list.is_empty() => Ok(list),
                    Ok(_) => Ok(Vec::new()),
                    Err(e) => {
                        out.hw_encoder = None;
                        if out.encoder_pref == EncoderPref::Hardware {
                            // Hardware means hardware, also mid-output:
                            // stop this output with an honest error
                            // instead of silently switching to
                            // software. Teardown happens after the
                            // per-output loop (see `dead`).
                            out.dead = true;
                            let msg = if profile.language_id {
                                format!(
                                    "Encoder hardware gagal di tengah output ({e}) dan Encoder diatur ke Hardware, jadi output dihentikan. Pilih Auto di Pengaturan > Output kalau mau cadangan software otomatis."
                                )
                            } else {
                                format!(
                                    "Hardware encoder failed mid-output ({e}) and Encoder is set to Hardware, so output was stopped. Choose Auto in Settings > Output for automatic software fallback."
                                )
                            };
                            poison_lock(&stats).last_error = Some(msg.clone());
                            log_event(&stats, msg);
                            Ok(Vec::new())
                        } else {
                            // Auto: fall back to software, visibly,
                            // with the exact failure kept for the UI.
                            out.encoder_name = "OpenH264 (software fallback)".into();
                            out.encoder_fallback_reason = Some(format!(
                                "hardware encoder failed mid-output: {e}"
                            ));
                            poison_lock(&stats).last_error = Some(format!(
                                "Hardware encoder failed ({e}); using software"
                            ));
                            out.encoders.encode_video(frame_ref.unwrap(), pts_ms, true)
                        }
                    }
                }
            } else {
                out.encoders.encode_video(frame_ref.unwrap(), pts_ms, force_key)
            };
            if !skip_encode && frame_ref.is_some() {
                // NV12/YUV conversion + video encode only;
                // audio + fan-out are not the encoder's cost.
                crate::perf::record_encode_ms(
                    video_start.elapsed().as_secs_f32() * 1000.0,
                );
            }
            match video_result {
                Ok(encoded_list) => {
                    for mut enc in encoded_list {
                        if out.muxer.is_none() {
                            if let Some(path) = out.record_path.clone() {
                                let format =
                                    RecordFormat::from_path(&path).unwrap_or(RecordFormat::Mp4);
                                let extra = if profile.multitrack && format == RecordFormat::Mkv {
                                    3
                                } else {
                                    0
                                };
                                out.multitrack_active = extra > 0;
                                if !out.multitrack_warned {
                                    out.multitrack_warned = true;
                                    // Safety net for record paths that
                                    // did not come through StartRecord's
                                    // warning (e.g. dual second file).
                                    if let Some(warning) = multitrack_warning(
                                        profile.multitrack,
                                        format,
                                        profile.language_id,
                                    ) {
                                        // StartRecord already logged
                                        // this; only (re)assert the UI
                                        // warning here, no duplicate event.
                                        poison_lock(&stats).warning = Some(warning);
                                    }
                                }
                                match TrackMuxer::new(
                                    path.clone(),
                                    format,
                                    out.width,
                                    out.height,
                                    out.fps,
                                    enc.sps.clone(),
                                    enc.pps.clone(),
                                    out.encoders.asc().to_vec(),
                                    audio::SAMPLE_RATE,
                                    2,
                                    extra,
                                ) {
                                    Ok(m) => out.muxer = Some(m),
                                    Err(e) => {
                                        poison_lock(&stats).last_error =
                                            Some(format!("Could not create recording: {e}"));
                                        out.record_path = None;
                                        poison_lock(&stats).recording = false;
                                    }
                                }
                            }
                        }
                        if let Some(client) = out.rtmp.as_ref() {
                            if !out.headers_sent {
                                let vkbps = out
                                    .preset
                                    .safe_video_bitrate_kbps(profile.video_bitrate_kbps);
                                if let Err(e) = client
                                    .send_metadata(
                                        out.width,
                                        out.height,
                                        out.fps,
                                        vkbps,
                                        profile.audio_bitrate_kbps,
                                    )
                                    .and_then(|_| client.send_avc_header(&enc.sps, &enc.pps))
                                    .and_then(|_| client.send_aac_header(out.encoders.asc()))
                                {
                                    stream_failed(out, &stats, e);
                                } else {
                                    out.headers_sent = true;
                                    out.stream_pts_base = Some(enc.pts_ms);
                                }
                            }
                        }
                        if out.rtmp.is_some() && out.headers_sent {
                            let pts = rebase_pts(&mut out.stream_pts_base, enc.pts_ms);
                            let client = out.rtmp.as_ref().unwrap();
                            if let Err(e) = client.send_video(&enc.avcc, pts, enc.keyframe) {
                                stream_failed(out, &stats, e);
                            }
                        }
                        if out.youtube.is_some() && !out.youtube_headers_sent {
                            let asc = out.encoders.asc().to_vec();
                            let vkbps = out
                                .preset
                                .safe_video_bitrate_kbps(profile.video_bitrate_kbps);
                            if let Some(client) = out.youtube.as_ref() {
                                if client
                                    .send_metadata(
                                        out.width,
                                        out.height,
                                        out.fps,
                                        vkbps,
                                        profile.audio_bitrate_kbps,
                                    )
                                    .and_then(|_| client.send_avc_header(&enc.sps, &enc.pps))
                                    .and_then(|_| client.send_aac_header(&asc))
                                    .is_ok()
                                {
                                    out.youtube_headers_sent = true;
                                    out.youtube_pts_base = Some(enc.pts_ms);
                                }
                            }
                        }
                        if out.youtube.is_some() && out.youtube_headers_sent {
                            let pts = rebase_pts(&mut out.youtube_pts_base, enc.pts_ms);
                            let client = out.youtube.as_ref().unwrap();
                            if let Err(e) = client.send_video(&enc.avcc, pts, enc.keyframe) {
                                youtube_failed(out, &stats, e);
                            }
                        }
                        // 1.0.39: replay buffer only when enabled.
                        // Default replay_secs=0 previously still
                        // cloned every encoded frame + held 30 s
                        // of samples in RAM for nothing.
                        if profile.replay_secs > 0 {
                            if out.replay_asc.as_slice() != out.encoders.asc() {
                                out.replay_asc = out.encoders.asc().to_vec();
                            }
                            out.replay.push(crate::extras::ReplaySample {
                                // Clone only when recording also
                                // needs the bytes (muxer below
                                // takes ownership last); sps/pps
                                // are moved, headers already sent.
                                video_avcc: if out.muxer.is_some() {
                                    enc.avcc.clone()
                                } else {
                                    std::mem::take(&mut enc.avcc)
                                },
                                sps: std::mem::take(&mut enc.sps),
                                pps: std::mem::take(&mut enc.pps),
                                keyframe: enc.keyframe,
                                audio_aac: Vec::new(),
                                pts_ms: enc.pts_ms,
                            });
                        }
                        // Recording muxer is the last consumer:
                        // move the encoded frame instead of the
                        // old per-frame avcc.clone().
                        if let Some(muxer) = out.muxer.as_mut() {
                            if let Err(e) = muxer.add_video(&Sample {
                                data: std::mem::take(&mut enc.avcc),
                                pts_ms: enc.pts_ms,
                                keyframe: enc.keyframe,
                            }) {
                                poison_lock(&stats).last_error =
                                    Some(format!("Recording write failed: {e}"));
                            }
                        }
                        poison_lock(&stats).encoded_frames += 1;
                    }
                }
                Err(e) => {
                    poison_lock(&stats).last_error = Some(format!("Video encoder error: {e}"));
                    poison_lock(&stats).dropped_frames += 1;
                }
            }
            match out.encoders.encode_audio(pcm) {
                Ok(aus) => {
                    for au in aus {
                        let pts_ms = out.audio_pts_samples * 1000 / audio::SAMPLE_RATE as u64;
                        out.audio_pts_samples += 1024;
                        if let Some(muxer) = out.muxer.as_mut() {
                            let _ = muxer.add_audio(
                                0,
                                &Sample {
                                    data: au.clone(),
                                    pts_ms,
                                    keyframe: true,
                                },
                            );
                        }
                        if profile.replay_secs > 0 {
                            out.replay.push_audio(au.clone(), pts_ms);
                        }
                        if out.rtmp.is_some() && out.headers_sent {
                            let pts = rebase_pts(&mut out.stream_pts_base, pts_ms);
                            let client = out.rtmp.as_ref().unwrap();
                            if let Err(e) = client.send_audio(&au, pts) {
                                stream_failed(out, &stats, e);
                                break;
                            }
                        }
                        if out.youtube.is_some() && out.youtube_headers_sent {
                            let pts = rebase_pts(&mut out.youtube_pts_base, pts_ms);
                            let client = out.youtube.as_ref().unwrap();
                            let _ = client.send_audio(&au, pts);
                        }
                    }
                }
                Err(e) => {
                    poison_lock(&stats).last_error = Some(format!("Audio encoder error: {e}"));
                }
            }
            // Only encode the extra tracks when the muxer can really
            // store them (multi-track MKV). Before, MP4/FLV encoded
            // three AAC tracks per frame and the muxer dropped them:
            // wasted CPU on exactly the low-spec laptops that can
            // least afford it, for a file that never contained them.
            if out.multitrack_active && out.muxer.is_some() {
                while out.track_encoders.len() < 3 {
                    match crate::encode::AacTrackEncoder::new(profile.audio_bitrate_kbps) {
                        Ok(e) => out.track_encoders.push(e),
                        Err(_) => break,
                    }
                }
                for (i, track_pcm) in tracks.iter().skip(1).enumerate() {
                    if let Some(enc) = out.track_encoders.get_mut(i) {
                        if let Ok(aus) = enc.encode(track_pcm) {
                            for au in aus {
                                if let Some(muxer) = out.muxer.as_mut() {
                                    let _ = muxer.add_audio(
                                        i + 1,
                                        &Sample {
                                            data: au,
                                            pts_ms: out.audio_pts_samples * 1000
                                                / audio::SAMPLE_RATE as u64,
                                            keyframe: true,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
            }
            // 1.0.54 preview publish + idle-cache store, sharing
            // one Arc (see preview_pool note). The composed
            // scratch/trans frame is MOVED into the Arc and the
            // scratch slot refilled from the reclaim pool, so
            // publishing costs an Arc swap, never a frame clone.
            // Governor-skipped ticks publish nothing (seq holds,
            // UI keeps the last frame). Only the primary
            // orientation is published; dual secondary is not.
            if have_scratch || have_trans || frame.is_some() {
                let arc: Arc<Frame> = if let Some(f) = frame.take() {
                    f
                } else if have_trans {
                    let owned = std::mem::replace(
                        &mut trans_scratch,
                        preview_pool.pop().unwrap_or_default(),
                    );
                    Arc::new(owned)
                } else {
                    let owned = std::mem::replace(
                        &mut scratch,
                        preview_pool.pop().unwrap_or_default(),
                    );
                    Arc::new(owned)
                };
                if let Some(k) = cache_key {
                    if !cache_hit {
                        if let Some((_, old_cache)) =
                            out.compose_cache.replace((k, arc.clone()))
                        {
                            if let Ok(f) = Arc::try_unwrap(old_cache) {
                                if preview_pool.len() < 2 {
                                    preview_pool.push(f);
                                }
                            }
                        }
                    }
                }
                if out.orientation == profile.orientation {
                    let old = {
                        let mut slot = poison_lock(&output_frame);
                        let same = slot
                            .as_ref()
                            .map(|o| Arc::ptr_eq(&o.frame, &arc))
                            .unwrap_or(false);
                        if same {
                            None
                        } else {
                            preview_seq += 1;
                            slot.replace(OutputFrame {
                                frame: arc,
                                seq: preview_seq,
                                captured_at: Instant::now(),
                                pts_ms,
                                orientation: out.orientation,
                            })
                        }
                    };
                    if let Some(old) = old {
                        if let Ok(f) = Arc::try_unwrap(old.frame) {
                            if preview_pool.len() < 2 {
                                preview_pool.push(f);
                            }
                        }
                    }
                }
            }
            out.compose_scratch = scratch;
            out.frame_index += 1;
        }
        if outputs.iter().any(|o| o.dead) {
            // Hardware encoder failed in Hardware mode: finalize the
            // recording file properly, disconnect, and remove the
            // output instead of continuing on software.
            for out in outputs.iter_mut().filter(|o| o.dead) {
                finish_recording(out, &stats);
                out.rtmp = None;
                out.youtube = None;
                out.youtube_headers_sent = false;
                out.headers_sent = false;
                out.stream_gen += 1;
                out.youtube_gen += 1;
                out.stream_target = None;
                out.youtube_target = None;
                out.reconnect_rx = None;
                out.youtube_reconnect_rx = None;
                out.reconnect_at = None;
                out.youtube_reconnect_at = None;
            }
            outputs.retain(|o| !o.dead);
            next_replay_retry = Instant::now() + Duration::from_secs(5);
            let mut st = poison_lock(&stats);
            if !outputs.iter().any(|o| o.rtmp.is_some()) {
                st.streaming = false;
                st.dual_streaming = false;
                st.stream_bitrate_kbps = 0;
            }
            if !outputs
                .iter()
                .any(|o| o.muxer.is_some() || o.record_path.is_some())
            {
                st.recording = false;
                st.dual_recording = false;
                st.warning = None;
            }
            if outputs.is_empty() {
                // No output left: do not keep showing the dead
                // hardware encoder as if it were still active.
                st.encoder_name.clear();
                st.encoder_fallback_reason = None;
            }
            drop(st);
            if outputs.is_empty() {
                *poison_lock(&output_frame) = None;
                pacer.reset();
                prev_tick_start = None;
                continue;
            }
        }
        {
            let mut st = poison_lock(&stats);
            st.output_width = outputs[0].width;
            st.output_height = outputs[0].height;
            st.output_fps = outputs[0].fps;
            if st.encoder_name != outputs[0].encoder_name {
                st.encoder_name.clone_from(&outputs[0].encoder_name);
            }
            if st.encoder_fallback_reason != outputs[0].encoder_fallback_reason {
                st.encoder_fallback_reason
                    .clone_from(&outputs[0].encoder_fallback_reason);
            }
            st.replay_buffered_secs = outputs[0].replay.buffered_secs();
            if st.recording {
                st.record_secs = outputs[0].started.elapsed().as_secs();
            }
            if st.streaming {
                st.stream_secs = outputs[0].started.elapsed().as_secs();
                let total: u32 = outputs
                    .iter()
                    .filter_map(|o| o.rtmp.as_ref().map(|c| c.bitrate_kbps()))
                    .sum();
                st.stream_bitrate_kbps = total;
                let (q, dv) = outputs.iter().filter_map(|o| o.rtmp.as_ref()).fold(
                    (0usize, 0u64),
                    |(q, dv), c| {
                        let s = c.stats();
                        (q + s.queued_bytes, dv + s.dropped_video)
                    },
                );
                st.rtmp_queue_kb = (q / 1024) as u32;
                st.rtmp_dropped_video = dv;
                let (under, _dropped, queued) = audio::tts_stats(&audio);
                st.tts_underruns = under;
                st.tts_queued_secs = queued;
                st.dual_streaming = outputs.iter().filter(|o| o.rtmp.is_some()).count() > 1;
            }
            st.fps_actual = if fps_ema > 0.0 {
                fps_ema
            } else {
                fps as f32
            };
            st.encoder_load_pct =
                (encode_start.elapsed().as_secs_f32() / frame_dur.as_secs_f32() * 100.0).min(999.0);
            let timings = crate::perf::stage_timings();
            st.compose_ms = timings.compose_ms;
            st.encode_ms = timings.encode_ms;
            st.upload_ms = timings.upload_ms;
            st.perf_level = governor.level;
            st.governor_skipped = governor_skipped;
        }
        // Whole-tick load (compose+encode+audio+fanout), not
        // just encode: that is what saturates her CPU.
        governor.update(tick_start.elapsed().as_secs_f32() / frame_dur.as_secs_f32() * 100.0);
        publish_perf_level(governor.level);
        // Absolute-deadline pacing (see FramePacer): sleep
        // overshoot is absorbed by the next slot instead of
        // drifting the output below target fps, and a spike
        // resyncs instead of bursting. Spin only the last 1 ms
        // and only while the CPU is not saturated.
        let (sleep_for, missed) =
            pacer.after_tick(Instant::now().duration_since(engine_epoch), frame_dur);
        if missed > 0 {
            poison_lock(&stats).dropped_frames += missed;
        }
        if sleep_for > Duration::ZERO {
            let spin = if governor.level == 0 {
                Duration::from_millis(1)
            } else {
                Duration::ZERO
            };
            // Absolute slot deadline, not now+sleep: the latter
            // re-added the time spent since after_tick to every
            // period (small, but exactly the drift 1.0.52 removed).
            if let Some(deadline) = pacer.next_deadline(engine_epoch) {
                wait_until(deadline, spin);
            }
        }
        outputs.retain(|o| {
            o.muxer.is_some()
                || o.record_path.is_some()
                || o.rtmp.is_some()
                || o.youtube.is_some()
                || o.stream_target.is_some()
                || o.youtube_target.is_some()
                || profile.replay_secs > 0
        });
        if outputs.is_empty() {
            // Engine no longer composing: preview must not keep
            // showing the last LIVE frame as if it were live.
            *poison_lock(&output_frame) = None;
        }
    }
    publish_perf_level(0);
    finish_outputs(&mut outputs, &stats);
}

fn finish_outputs(outputs: &mut Vec<Output>, stats: &SharedStats) {
    for out in outputs.iter_mut() {
        finish_recording(out, stats);
        out.rtmp = None;
        out.youtube = None;
        out.stream_gen += 1;
        out.youtube_gen += 1;
        out.stream_target = None;
        out.youtube_target = None;
        out.reconnect_rx = None;
        out.youtube_reconnect_rx = None;
        out.reconnect_at = None;
        out.youtube_reconnect_at = None;
    }
    outputs.clear();
    let mut st = poison_lock(&stats);
    st.encoder_name.clear();
    st.encoder_fallback_reason = None;
    st.streaming = false;
    st.dual_streaming = false;
    st.dual_recording = false;
    st.warning = None;
}

/// Reconnect backoff: 1,2,4,8,15,30,30... seconds.
pub fn reconnect_backoff(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_secs(1),
        1 => Duration::from_secs(2),
        2 => Duration::from_secs(4),
        3 => Duration::from_secs(8),
        4 => Duration::from_secs(15),
        _ => Duration::from_secs(30),
    }
}

/// Rebase an output-clock timestamp to the publish clock.
pub fn rebase_pts(base: &mut Option<u64>, pts_ms: u64) -> u32 {
    let b = *base.get_or_insert(pts_ms);
    pts_ms.saturating_sub(b).min(u32::MAX as u64) as u32
}

fn stream_failed(out: &mut Output, stats: &SharedStats, e: String) {
    // 1.0.37 (Ximena: LIVE gampang terputus, harus klik Start lagi):
    // a dropped RTMP connection no longer ends the session. The
    // target is kept, streaming stays true, the platform room is
    // NOT finished, and the engine reconnects by itself with
    // backoff. Only manual Stop ends the LIVE.
    out.rtmp = None;
    out.headers_sent = false;
    out.stream_pts_base = None;
    if out.stream_target.is_none() {
        // Already stopped/replaced: do not resurrect reconnect.
        out.reconnect_at = None;
        return;
    }
    out.reconnect_attempt += 1;
    let wait = reconnect_backoff(out.reconnect_attempt - 1);
    out.reconnect_at = Some(Instant::now() + wait);
    let mut st = poison_lock(&stats);
    st.streaming = out.stream_target.is_some();
    st.stream_reconnecting = out.stream_target.is_some();
    st.stream_reconnect_attempt = out.reconnect_attempt;
    st.stream_stage = format!(
        "Koneksi putus, menyambung ulang... (percobaan {})",
        out.reconnect_attempt
    );
    st.stream_bitrate_kbps = 0;
    st.last_error = Some(e.clone());
    drop(st);
    log_event(
        stats,
        format!("Stream disconnected, auto-reconnect in {}s: {e}", wait.as_secs()),
    );
}

fn youtube_failed(out: &mut Output, stats: &SharedStats, e: String) {
    out.youtube = None;
    out.youtube_headers_sent = false;
    if out.youtube_target.is_none() {
        out.youtube_reconnect_at = None;
        return;
    }
    out.youtube_reconnect_attempt += 1;
    out.youtube_reconnect_at =
        Some(Instant::now() + reconnect_backoff(out.youtube_reconnect_attempt - 1));
    poison_lock(&stats).last_error =
        Some(format!("YouTube terputus, menyambung ulang otomatis: {e}"));
    log_event(stats, format!("YouTube disconnected, auto-reconnect: {e}"));
}

/// Spawn a reconnect attempt off the engine thread (connect can
/// block up to ~5 s; audio/compose must never wait on it).
fn spawn_reconnect(target: (String, String), gen: u64) -> ReconnectRx {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = rtmp::parse_url(&target.0, &target.1)
            .and_then(|parsed| RtmpClient::connect(&parsed))
            .map(RtmpSink::spawn);
        let _ = tx.send((gen, target, r));
    });
    rx
}

fn finish_recording(out: &mut Output, stats: &SharedStats) {
    out.multitrack_active = false;
    out.multitrack_warned = false;
    if let Some(muxer) = out.muxer.take() {
        if let Some(path) = out.record_path.take() {
            match muxer.finalize() {
                Ok(bytes) => {
                    log_event(
                        stats,
                        format!(
                            "Recording saved: {} ({:.1} MB)",
                            path.display(),
                            bytes as f64 / 1e6
                        ),
                    );
                }
                Err(e) => {
                    poison_lock(&stats).last_error =
                        Some(format!("Could not finalize recording: {e}"));
                }
            }
        }
    } else {
        out.record_path = None;
    }
    let mut st = poison_lock(&stats);
    st.recording = false;
    st.record_secs = 0;
}

fn finish_output(output: &mut Option<Output>, stats: &SharedStats) {
    if let Some(out) = output.as_mut() {
        finish_recording(out, stats);
        out.rtmp = None;
        let mut st = poison_lock(&stats);
        st.streaming = false;
    }
    *output = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtmp_pts_rebase_starts_near_zero() {
        let mut base = None;
        assert_eq!(rebase_pts(&mut base, 600_000), 0);
        assert_eq!(rebase_pts(&mut base, 600_033), 33);
        // audio slightly behind the video base clamps to 0
        assert_eq!(rebase_pts(&mut base, 599_990), 0);
    }

    #[test]
    fn dual_outputs_follow_selected_preset_class() {
        let mut profile = Profile::default();
        // default stays light
        let out = Output::new_orientation(&profile, Orientation::Landscape).unwrap();
        assert_eq!((out.width, out.height, out.fps), (1280, 720, 30));
        drop(out);

        profile.set_output_preset(OutputPreset::P1080_60);
        profile.dual_output = true;
        let land = Output::new_orientation(&profile, Orientation::Landscape).unwrap();
        let port = Output::new_orientation(&profile, Orientation::Portrait).unwrap();
        assert_eq!((land.width, land.height, land.fps), (1920, 1080, 60));
        assert_eq!((port.width, port.height, port.fps), (1080, 1920, 60));
        assert_eq!(land.preset, OutputPreset::P1080_60);
        assert_eq!(port.preset, OutputPreset::P1080_60);
        assert_eq!(land.encoders.width(), 1920);
        assert_eq!(port.encoders.height(), 1920);
    }

    #[test]
    fn governor_sheds_only_when_saturated_and_recovers() {
        let mut g = PerfGovernor::default();
        // Healthy load: never sheds.
        for _ in 0..300 {
            assert_eq!(g.update(50.0), 0);
        }
        assert!(!g.skip_video(2, false));
        assert!(!g.shed_non_live());
        // Saturated: level 1 first (non-LIVE only, LIVE intact),
        // only deeper saturation sheds LIVE frames.
        let mut saw_level1_without_live_shed = false;
        for _ in 0..400 {
            g.update(120.0);
            if g.level == 1 {
                assert!(g.shed_non_live());
                assert!(!(0..6).any(|i| g.skip_video(i, false)));
                saw_level1_without_live_shed = true;
            }
        }
        assert!(saw_level1_without_live_shed);
        assert_eq!(g.level, 3);
        assert!(g.skip_video(1, false));
        // Keyframes never shed, at any level.
        assert!(!g.skip_video(1, true));
        assert!(!g.skip_video(2, true));
        // Recovery needs sustained headroom, steps back down.
        for _ in 0..1200 {
            g.update(40.0);
        }
        assert_eq!(g.level, 0);
        assert!(!g.shed_non_live());
    }

    #[test]
    fn governor_level_patterns() {
        let mut g = PerfGovernor::default();
        g.level = 1;
        assert!(!(0..9).any(|i| g.skip_video(i, false)), "L1 must not shed LIVE");
        g.level = 2;
        let kept: Vec<u64> = (0..6).filter(|i| !g.skip_video(*i, false)).collect();
        assert_eq!(kept, vec![0, 1, 3, 4], "L2 encodes 2 of 3");
        g.level = 3;
        let kept: Vec<u64> = (0..6).filter(|i| !g.skip_video(*i, false)).collect();
        assert_eq!(kept, vec![0, 2, 4], "L3 encodes every other");
    }

    #[test]
    fn pacer_next_deadline_is_absolute_slot() {
        let d = Duration::from_micros(33_333);
        let epoch = Instant::now();
        let mut p = FramePacer::default();
        assert_eq!(p.next_deadline(epoch), None);
        p.begin_tick(Duration::ZERO, d);
        let (sleep, missed) = p.after_tick(Duration::from_millis(10), d);
        assert_eq!(missed, 0);
        assert_eq!(sleep, d - Duration::from_millis(10));
        // Deadline is the slot start on the epoch grid, exactly
        // one frame duration after the tick start -- independent
        // of when the caller asks (no now+sleep drift).
        assert_eq!(p.next_deadline(epoch), Some(epoch + d));
    }

    #[test]
    fn pacer_steady_30fps_and_overshoot_absorbed() {
        let d = Duration::from_micros(33_333);
        let mut p = FramePacer::default();
        // Tick work 10 ms, sleep wakes exactly: period = d.
        let mut t = Duration::ZERO;
        for _ in 0..10 {
            p.begin_tick(t, d);
            let (sleep, missed) = p.after_tick(t + Duration::from_millis(10), d);
            assert_eq!(missed, 0);
            t += Duration::from_millis(10) + sleep;
        }
        assert_eq!(t, d * 10);
        // Sleep overshoot 5 ms once: next sleep shortens by 5 ms,
        // grid (and long-run fps) unchanged.
        p.begin_tick(t, d);
        let (sleep, _) = p.after_tick(t + Duration::from_millis(10), d);
        t += Duration::from_millis(10) + sleep + Duration::from_millis(5);
        p.begin_tick(t, d);
        let (sleep2, missed) = p.after_tick(t + Duration::from_millis(10), d);
        assert_eq!(missed, 0);
        assert_eq!(sleep2, d - Duration::from_millis(15));
    }

    #[test]
    fn pacer_spike_resyncs_without_burst() {
        let d = Duration::from_micros(33_333);
        let mut p = FramePacer::default();
        p.begin_tick(Duration::ZERO, d);
        // 100 ms spike: slots at 33/66/99 ms all missed, no
        // catch-up burst (next tick immediate once, then full
        // interval again).
        let (sleep, missed) = p.after_tick(Duration::from_millis(100), d);
        assert_eq!(sleep, Duration::ZERO);
        assert_eq!(missed, 3);
        let t = Duration::from_millis(100);
        p.begin_tick(t, d);
        let (sleep, missed) = p.after_tick(t + Duration::from_millis(10), d);
        assert_eq!(missed, 0);
        assert_eq!(sleep, d - Duration::from_millis(10));
        // Late by less than one frame: immediate next tick, grid kept.
        let mut p = FramePacer::default();
        p.begin_tick(Duration::ZERO, d);
        let (sleep, missed) = p.after_tick(d + Duration::from_millis(5), d);
        assert_eq!((sleep, missed), (Duration::ZERO, 0));
        let t = d + Duration::from_millis(5);
        p.begin_tick(t, d);
        let (sleep, _) = p.after_tick(t + Duration::from_millis(10), d);
        assert_eq!(sleep, d - Duration::from_millis(15));
        // fps change re-anchors.
        let d60 = Duration::from_micros(16_666);
        p.begin_tick(t, d60);
        let (sleep, missed) = p.after_tick(t + Duration::from_millis(5), d60);
        assert_eq!(missed, 0);
        assert_eq!(sleep, d60 - Duration::from_millis(5));
    }

    #[test]
    fn pacer_pace_from_last_ack_grid() {
        let d = Duration::from_millis(33);
        let mut p = FramePacer::default();
        // First ack immediate, then grid-spaced.
        assert_eq!(p.pace_from_last(Duration::ZERO, d), Duration::ZERO);
        assert_eq!(
            p.pace_from_last(Duration::from_millis(10), d),
            Duration::from_millis(23)
        );
        // Overshoot: ack actually fired at 38 ms, next wait
        // shortens so the grid (66 ms) is kept.
        assert_eq!(
            p.pace_from_last(Duration::from_millis(48), d),
            Duration::from_millis(18)
        );
        // Long idle gap resyncs, no burst.
        assert_eq!(
            p.pace_from_last(Duration::from_millis(500), d),
            Duration::ZERO
        );
        // Interval change idle(125) -> speaking(33): next ack is
        // due 33 ms after the last, not 125.
        let mut p = FramePacer::default();
        assert_eq!(
            p.pace_from_last(Duration::ZERO, Duration::from_millis(125)),
            Duration::ZERO
        );
        assert_eq!(
            p.pace_from_last(Duration::from_millis(40), Duration::from_millis(33)),
            Duration::ZERO
        );
    }

    #[test]
    fn idle_compose_key_order_independent() {
        // Static scene (Color only) + no speech: key exists and
        // does not depend on capture-map insertion order; a new
        // capture frame identity changes it.
        let mut profile = Profile::default();
        profile.scenes[0].sources.retain(|s| {
            matches!(s.kind, crate::model::SourceKind::Color)
        });
        if profile.scenes[0].sources.is_empty() {
            return; // default profile shape changed; key logic covered elsewhere
        }
        let scene = &profile.scenes[0];
        let f1 = Arc::new(Frame::solid(4, 4, [1, 2, 3, 255]));
        let f2 = Arc::new(Frame::solid(4, 4, [4, 5, 6, 255]));
        let mut a: HashMap<u64, Arc<Frame>> = HashMap::new();
        a.insert(7, f1.clone());
        a.insert(9, f2.clone());
        let mut b: HashMap<u64, Arc<Frame>> = HashMap::new();
        b.insert(9, f2.clone());
        b.insert(7, f1.clone());
        // Explicit default HUD: the global HUD is mutated by
        // parallel cohost tests and must not flake this test.
        let hud = crate::cohost::HudState::default();
        let ka = idle_compose_key(scene, &a, 0, &hud, false);
        assert!(ka.is_some());
        assert_eq!(ka, idle_compose_key(scene, &b, 0, &hud, false));
        b.insert(7, Arc::new(Frame::solid(4, 4, [1, 2, 3, 255])));
        assert_ne!(ka, idle_compose_key(scene, &b, 0, &hud, false));
    }

    #[test]
    fn encoder_pref_parse() {
        assert_eq!(EncoderPref::parse("auto"), EncoderPref::Auto);
        assert_eq!(EncoderPref::parse("hardware"), EncoderPref::Hardware);
        assert_eq!(EncoderPref::parse(" Hardware "), EncoderPref::Hardware);
        assert_eq!(EncoderPref::parse("software"), EncoderPref::Software);
        // legacy / hand-edited values stay forgiving
        assert_eq!(EncoderPref::parse(""), EncoderPref::Auto);
        assert_eq!(EncoderPref::parse("nvenc-please"), EncoderPref::Auto);
    }

    #[test]
    fn multitrack_warning_only_for_non_mkv() {
        assert_eq!(multitrack_warning(false, RecordFormat::Mp4, false), None);
        assert_eq!(multitrack_warning(false, RecordFormat::Flv, true), None);
        assert_eq!(multitrack_warning(true, RecordFormat::Mkv, false), None);
        assert_eq!(multitrack_warning(true, RecordFormat::Mkv, true), None);
        let en = multitrack_warning(true, RecordFormat::Mp4, false).unwrap();
        assert!(en.contains("MP4") && en.contains("MKV"), "{en}");
        let id = multitrack_warning(true, RecordFormat::Flv, true).unwrap();
        assert!(id.contains("FLV") && id.contains("MKV"), "{id}");
        assert!(id.contains("multi-track"), "{id}");
    }

    #[test]
    fn hardware_pref_fails_honestly_without_mf_auto_falls_back() {
        // On a machine with a real MF hardware encoder all three
        // modes succeed; the distinction is only observable where
        // hardware is absent (always true on non-Windows).
        if !crate::mfenc::probe_hardware_encoders().is_empty() {
            return;
        }
        let mut profile = Profile::default();

        profile.encoder_pref = "hardware".into();
        let err = Output::new_orientation(&profile, Orientation::Landscape)
            .err()
            .expect("Hardware mode must not silently use software");
        assert!(err.contains("Hardware"), "{err}");
        assert!(err.contains("Auto"), "{err}");

        profile.language_id = true;
        let err_id = Output::new_orientation(&profile, Orientation::Landscape)
            .err()
            .expect("Hardware mode must fail in Indonesian too");
        assert!(err_id.contains("tidak tersedia"), "{err_id}");
        profile.language_id = false;

        profile.encoder_pref = "auto".into();
        let out = Output::new_orientation(&profile, Orientation::Landscape).unwrap();
        assert!(out.hw_encoder.is_none());
        assert_eq!(out.encoder_name, "OpenH264 (software fallback)");
        assert!(out.encoder_note.is_some());
        let reason = out
            .encoder_fallback_reason
            .clone()
            .expect("Auto fallback must keep the exact MF failure reason");
        assert!(!reason.is_empty(), "{reason}");
        drop(out);

        profile.encoder_pref = "software".into();
        let out = Output::new_orientation(&profile, Orientation::Landscape).unwrap();
        assert!(out.hw_encoder.is_none());
        assert_eq!(out.encoder_name, "OpenH264 (software)");
        assert!(out.encoder_note.is_none());
        assert!(out.encoder_fallback_reason.is_none());
    }
}

#[cfg(test)]
mod reconnect_tests {
    use super::reconnect_backoff;
    use std::time::Duration;
    #[test]
    fn backoff_grows_then_caps() {
        assert_eq!(reconnect_backoff(0), Duration::from_secs(1));
        assert_eq!(reconnect_backoff(1), Duration::from_secs(2));
        assert_eq!(reconnect_backoff(2), Duration::from_secs(4));
        assert_eq!(reconnect_backoff(3), Duration::from_secs(8));
        assert_eq!(reconnect_backoff(4), Duration::from_secs(15));
        assert_eq!(reconnect_backoff(5), Duration::from_secs(30));
        assert_eq!(reconnect_backoff(99), Duration::from_secs(30));
    }

    #[test]
    fn reconnect_republishes_after_server_drop() {
        use std::io::{Read, Write};
        // Fake RTMP server: accepts twice. First connection is
        // dropped by the server (network blip); the reconnect
        // attempt must publish again on the same target.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for round in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut c0c1 = vec![0u8; 1537];
                s.read_exact(&mut c0c1).unwrap();
                let mut resp = vec![3u8];
                resp.extend(vec![0u8; 3072]);
                s.write_all(&resp).unwrap();
                let mut c2 = vec![0u8; 1536];
                s.read_exact(&mut c2).unwrap();
                for i in 0..4 {
                    // fmt0 chunk: 1 + 11 header + payload (chunked 4096)
                    let mut b0 = [0u8; 1];
                    s.read_exact(&mut b0).unwrap();
                    let mut h = [0u8; 11];
                    s.read_exact(&mut h).unwrap();
                    let len = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
                    let mut got = 0usize;
                    while got < len {
                        let want = (len - got).min(4096);
                        let mut chunk = vec![0u8; want];
                        s.read_exact(&mut chunk).unwrap();
                        got += want;
                        if got < len {
                            let mut c = [0u8; 1];
                            s.read_exact(&mut c).unwrap();
                        }
                    }
                    let mut p = Vec::new();
                    match i {
                        1 => {
                            crate::rtmp::amf_string(&mut p, "_result");
                            crate::rtmp::amf_number(&mut p, 1.0);
                            crate::rtmp::amf_null(&mut p);
                            crate::rtmp::amf_null(&mut p);
                        }
                        2 => {
                            crate::rtmp::amf_string(&mut p, "_result");
                            crate::rtmp::amf_number(&mut p, 2.0);
                            crate::rtmp::amf_null(&mut p);
                            crate::rtmp::amf_number(&mut p, 1.0);
                        }
                        3 => {
                            crate::rtmp::amf_string(&mut p, "NetStream.Publish.Start");
                        }
                        _ => {}
                    }
                    if !p.is_empty() {
                        let mut out = vec![3u8, 0, 0, 0];
                        out.extend_from_slice(&(p.len() as u32).to_be_bytes()[1..]);
                        out.push(20);
                        out.extend_from_slice(&1u32.to_le_bytes());
                        out.extend_from_slice(&p);
                        s.write_all(&out).unwrap();
                    }
                }
                if round == 0 {
                    // Network blip: server drops the connection.
                    drop(s);
                } else {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        });
        let target = (format!("rtmp://127.0.0.1:{port}/live"), "testkey".to_string());
        let rx = super::spawn_reconnect(target.clone(), 7);
        let (gen, got_target, sink) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(gen, 7);
        assert_eq!(got_target, target);
        let sink = sink.unwrap();
        sink.send_avc_header(&[0x64, 0, 0x1f, 0xac, 1, 2, 3], &[0x68, 1, 2]).unwrap();
        // Wait for the drop to surface, then reconnect same target.
        let mut dropped = false;
        for i in 0..100 {
            if sink.send_audio(&[1u8; 100], i * 21).is_err() {
                dropped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(dropped, "server drop must surface as send error");
        drop(sink);
        let rx = super::spawn_reconnect(target, 7);
        let (_, _, sink2) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let sink2 = sink2.expect("auto-reconnect must republish on same target");
        sink2.send_avc_header(&[0x64, 0, 0x1f, 0xac, 1, 2, 3], &[0x68, 1, 2]).unwrap();
        sink2.send_audio(&[1u8; 100], 5000).unwrap();
        drop(sink2);
        let _ = server.join();
    }

    #[test]
    fn reconnect_generation_and_target_guard() {
        use super::{rebase_pts, reconnect_result_current, start_stream_action, StartAction};
        let a = ("rtmp://a/live".to_string(), "k1".to_string());
        let b = ("rtmp://b/live".to_string(), "k2".to_string());
        // Same generation + same wanted target: install.
        assert!(reconnect_result_current(3, 3, &Some(a.clone()), &a));
        // Stop bumped the generation: stale result drops.
        assert!(!reconnect_result_current(4, 3, &Some(a.clone()), &a));
        // Target changed: old target's result drops.
        assert!(!reconnect_result_current(3, 3, &Some(b.clone()), &a));
        // Stopped (no target): nothing installs.
        assert!(!reconnect_result_current(3, 3, &None, &a));
        // Start during reconnect, same target: no-op.
        assert_eq!(
            start_stream_action(true, &Some(a.clone()), &a),
            StartAction::NoOp
        );
        // Start with a different target while live/reconnecting:
        // replace safely.
        assert_eq!(
            start_stream_action(true, &Some(a.clone()), &b),
            StartAction::ReplaceTarget
        );
        // Not live: plain connect (incl. retry after failure).
        assert_eq!(
            start_stream_action(false, &Some(a.clone()), &a),
            StartAction::Connect
        );
        assert_eq!(start_stream_action(false, &None, &a), StartAction::Connect);
    }

    #[test]
    fn stop_record_keeps_reconnecting_output_and_empty_scenes_safe() {
        use super::{output_keeps_streaming, program_scene_or_empty};
        // Reconnecting (no sink yet, target kept): survives.
        assert!(output_keeps_streaming(false, false, true, false));
        assert!(output_keeps_streaming(false, false, false, true));
        assert!(output_keeps_streaming(true, false, false, false));
        assert!(!output_keeps_streaming(false, false, false, false));
        // Empty profile scenes: fallback, never panic.
        let empty = crate::model::Scene {
            name: "empty".into(),
            sources: Vec::new(),
        };
        assert_eq!(program_scene_or_empty(&[], 0, &empty).name, "empty");
        assert_eq!(program_scene_or_empty(&[], 99, &empty).name, "empty");
        let scenes = vec![crate::model::Scene {
            name: "Main".into(),
            sources: Vec::new(),
        }];
        assert_eq!(program_scene_or_empty(&scenes, 99, &empty).name, "Main");
    }
}
