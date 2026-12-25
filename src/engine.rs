//! Output engine thread: compose program scene at fps, encode H.264+AAC,
//! fan out to MP4 recording and/or RTMP streaming.

use crate::audio::{self, SharedAudio};
use crate::capture::SharedProvider;
use crate::compose::{self, Frame, ImageCache};
use crate::encode::Encoders;
use crate::model::{Orientation, Profile, Scene, TransitionKind};
use crate::mp4::{Mp4Muxer, Sample};
use crate::rtmp::{self, RtmpClient};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    pub stream_secs: u64,
    pub stream_bitrate_kbps: u32,
    pub dropped_frames: u64,
    pub encoded_frames: u64,
    pub fps_actual: f32,
    pub encoder_load_pct: f32,
    pub last_error: Option<String>,
    pub events: Vec<String>,
    pub dual_recording: bool,
    pub dual_streaming: bool,
    pub dual_record_path: String,
}

pub type SharedStats = Arc<Mutex<EngineStats>>;
pub type SharedConfig = Arc<Mutex<EngineConfig>>;
pub type SharedProviders = Arc<Mutex<HashMap<u64, SharedProvider>>>;

pub enum EngineCmd {
    StartRecord(PathBuf),
    StopRecord,
    StartStream { url: String, key: String },
    StopStream,
    Shutdown,
}

pub struct Engine {
    pub stats: SharedStats,
    pub config: SharedConfig,
    tx: std::sync::mpsc::Sender<EngineCmd>,
    handle: Option<std::thread::JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl Engine {
    pub fn start(profile: Profile, audio: SharedAudio, providers: SharedProviders) -> Self {
        let stats: SharedStats = Arc::new(Mutex::new(EngineStats::default()));
        let config: SharedConfig = Arc::new(Mutex::new(EngineConfig {
            program_scene: profile.active_scene,
            profile,
            pause_live: false,
            alert_text: String::new(),
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        let running = Arc::new(AtomicBool::new(true));
        let handle = {
            let stats = stats.clone();
            let config = config.clone();
            let running = running.clone();
            std::thread::spawn(move || {
                run_engine(rx, stats, config, audio, providers, running);
            })
        };
        Self {
            stats,
            config,
            tx,
            handle: Some(handle),
            running,
        }
    }
    pub fn send(&self, cmd: EngineCmd) {
        let _ = self.tx.send(cmd);
    }
    pub fn shutdown(mut self) {
        self.send(EngineCmd::Shutdown);
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn log_event(stats: &SharedStats, msg: String) {
    let mut st = stats.lock().unwrap();
    st.events.push(msg);
    if st.events.len() > 100 {
        st.events.remove(0);
    }
}

struct Output {
    orientation: Orientation,
    encoders: Encoders,
    width: u32,
    height: u32,
    fps: u32,
    started: Instant,
    frame_index: u64,
    muxer: Option<Mp4Muxer>,
    record_path: Option<PathBuf>,
    rtmp: Option<RtmpClient>,
    headers_sent: bool,
    audio_pts_samples: u64,
    audio_fed_samples: u64,
    last_pts_ms: u64,
}

impl Output {
    fn new(profile: &Profile) -> Result<Self, String> {
        Self::new_orientation(profile, profile.orientation)
    }
    fn new_orientation(profile: &Profile, orientation: Orientation) -> Result<Self, String> {
        let (width, height) = orientation.canvas_size();
        let encoders = Encoders::new(
            width,
            height,
            profile.fps,
            profile.video_bitrate_kbps,
            profile.audio_bitrate_kbps,
        )?;
        Ok(Self {
            orientation,
            encoders,
            width,
            height,
            fps: profile.fps.max(1),
            started: Instant::now(),
            frame_index: 0,
            muxer: None,
            record_path: None,
            rtmp: None,
            headers_sent: false,
            audio_pts_samples: 0,
            audio_fed_samples: 0,
            last_pts_ms: 0,
        })
    }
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
    match o {
        Orientation::Landscape => Orientation::Portrait,
        Orientation::Portrait => Orientation::Landscape,
    }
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
    path.with_file_name(format!("{stem}-{suffix}.mp4"))
}

fn ensure_output(
    outputs: &mut Vec<Output>,
    profile: &Profile,
    orientation: Orientation,
    stats: &SharedStats,
) -> bool {
    if outputs.iter().any(|o| o.orientation == orientation) {
        return true;
    }
    match Output::new_orientation(profile, orientation) {
        Ok(o) => {
            outputs.push(o);
            true
        }
        Err(e) => {
            stats.lock().unwrap().last_error = Some(e);
            false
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
) {
    let mut outputs: Vec<Output> = Vec::new();
    let mut images = ImageCache::new();
    let mut transition: Option<(Scene, Instant, u32)> = None;
    let mut last_program_scene: Option<usize> = None;
    let mut last_orientation: Option<Orientation> = None;
    let mut last_dual: Option<bool> = None;

    while running.load(Ordering::SeqCst) {
        loop {
            match rx.try_recv() {
                Ok(EngineCmd::Shutdown) => {
                    finish_outputs(&mut outputs, &stats);
                    return;
                }
                Ok(EngineCmd::StartRecord(path)) => {
                    let profile = config.lock().unwrap().profile.clone();
                    ensure_output(&mut outputs, &profile, profile.orientation, &stats);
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
                    {
                        let mut st = stats.lock().unwrap();
                        st.recording = true;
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
                }
                Ok(EngineCmd::StopRecord) => {
                    for out in outputs.iter_mut() {
                        finish_recording(out, &stats);
                    }
                    outputs.retain(|o| o.rtmp.is_some());
                    let mut st = stats.lock().unwrap();
                    st.dual_recording = false;
                }
                Ok(EngineCmd::StartStream { url, key }) => {
                    let profile = config.lock().unwrap().profile.clone();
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
                    for out in outputs.iter_mut() {
                        if out.rtmp.is_some() {
                            any_streaming = true;
                            continue;
                        }
                        let is_primary = out.orientation == profile.orientation;
                        let (u, k) = if is_primary {
                            (url.clone(), key.clone())
                        } else if !profile.dual_rtmp_url.trim().is_empty() {
                            // second orientation: full URL incl. key, or URL + same key
                            (profile.dual_rtmp_url.clone(), key.clone())
                        } else {
                            continue;
                        };
                        match rtmp::parse_url(&u, &k).and_then(|parsed| RtmpClient::connect(&parsed)) {
                            Ok(client) => {
                                out.rtmp = Some(client);
                                out.headers_sent = false;
                                any_streaming = true;
                                if !is_primary {
                                    dual_streaming = true;
                                }
                                log_event(
                                    &stats,
                                    format!(
                                        "Stream connected ({} RTMP publish started)",
                                        out.orientation.label()
                                    ),
                                );
                            }
                            Err(e) => {
                                stats.lock().unwrap().last_error = Some(e.clone());
                                log_event(
                                    &stats,
                                    format!("Stream failed ({}): {e}", out.orientation.label()),
                                );
                            }
                        }
                    }
                    {
                        let mut st = stats.lock().unwrap();
                        st.streaming = any_streaming;
                        st.dual_streaming = dual_streaming;
                        if any_streaming {
                            st.stream_secs = 0;
                            st.last_error = None;
                        }
                    }
                    outputs.retain(|o| o.rtmp.is_some() || o.record_path.is_some() || o.muxer.is_some());
                }
                Ok(EngineCmd::StopStream) => {
                    for out in outputs.iter_mut() {
                        out.rtmp = None;
                        out.headers_sent = false;
                    }
                    {
                        let mut st = stats.lock().unwrap();
                        st.streaming = false;
                        st.dual_streaming = false;
                        st.stream_bitrate_kbps = 0;
                    }
                    log_event(&stats, "Stream stopped".into());
                    outputs.retain(|o| o.record_path.is_some() || o.muxer.is_some());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finish_outputs(&mut outputs, &stats);
                    return;
                }
            }
        }

        if outputs.is_empty() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        let cfg = config.lock().unwrap().clone();
        let profile = &cfg.profile;
        if (last_orientation.is_some() && last_orientation != Some(profile.orientation))
            || (last_dual.is_some() && last_dual != Some(profile.dual_output))
        {
            finish_outputs(&mut outputs, &stats);
            log_event(
                &stats,
                "Orientation/dual output changed; output restarted. Start record/stream again."
                    .into(),
            );
            last_orientation = Some(profile.orientation);
            last_dual = Some(profile.dual_output);
            continue;
        }
        last_orientation = Some(profile.orientation);
        last_dual = Some(profile.dual_output);

        let fps = profile.fps.max(1);
        let frame_dur = Duration::from_millis(1000 / fps as u64);
        let tick_start = Instant::now();

        if last_program_scene != Some(cfg.program_scene) {
            if let Some(prev) = last_program_scene {
                if profile.transition == TransitionKind::Fade && profile.transition_ms > 0 {
                    if let Some(scene) = profile.scenes.get(prev) {
                        transition = Some((scene.clone(), Instant::now(), profile.transition_ms));
                    }
                }
            }
            last_program_scene = Some(cfg.program_scene);
        }
        let transition_t = transition.as_ref().map(|(_, started, dur)| {
            started.elapsed().as_millis() as f32 / *dur as f32
        });
        if transition_t.map(|t| t >= 1.0).unwrap_or(false) {
            transition = None;
        }

        let capture_frames: HashMap<u64, Arc<Frame>> = {
            let map = providers.lock().unwrap();
            let mut frames = HashMap::new();
            for (id, state) in map.iter() {
                if let Some(f) = &state.lock().unwrap().frame {
                    frames.insert(*id, f.clone());
                }
            }
            frames
        };
        let scene = profile
            .scenes
            .get(cfg.program_scene)
            .unwrap_or(&profile.scenes[0]);

        // audio drained once, encoded into every output
        let primary_started = outputs[0].started;
        let audio_frames = {
            let target =
                (primary_started.elapsed().as_millis() as u64 * audio::SAMPLE_RATE as u64 / 1000)
                    as usize;
            let already = outputs[0].audio_fed_samples as usize;
            target
                .saturating_sub(already)
                .min(audio::SAMPLE_RATE as usize)
        };
        for out in outputs.iter_mut() {
            out.audio_fed_samples += audio_frames as u64;
        }
        let pcm = if cfg.pause_live {
            let _ = audio::drain_mixed(&audio, audio_frames, 0.0, true, 0.0, true);
            vec![0f32; audio_frames * 2]
        } else {
            audio::drain_mixed(
                &audio,
                audio_frames,
                profile.mic_volume,
                profile.mic_muted,
                profile.desktop_volume,
                profile.desktop_muted,
            )
        };

        let encode_start = Instant::now();
        for out in outputs.iter_mut() {
            let pts_ms = (out.started.elapsed().as_millis() as u64).max(out.last_pts_ms + 1);
            out.last_pts_ms = pts_ms;
            let mut frame = if cfg.pause_live {
                compose::render_scene(
                    &pause_scene(out.orientation),
                    out.width,
                    out.height,
                    &HashMap::new(),
                    &mut images,
                )
            } else {
                compose::render_scene_in(
                    scene,
                    &profile.scenes,
                    out.width,
                    out.height,
                    &capture_frames,
                    &mut images,
                )
            };
            if let (Some((from_scene, _, _)), Some(t)) = (&transition, transition_t) {
                if t < 1.0 {
                    let from_frame = compose::render_scene_in(
                        from_scene,
                        &profile.scenes,
                        out.width,
                        out.height,
                        &capture_frames,
                        &mut images,
                    );
                    frame = compose::blend(&from_frame, &frame, t);
                }
            }
            if profile.alert_box && !cfg.alert_text.is_empty() && !cfg.pause_live {
                compose::draw_alert(&mut frame, &cfg.alert_text);
            }
            if out.orientation == profile.orientation {
                crate::vcam::publish_frame(&frame);
            }
            let force_key = out.frame_index % (out.fps as u64 * 2) == 0;
            match out.encoders.encode_video(&frame, pts_ms, force_key) {
                Ok(encoded_list) => {
                    for enc in encoded_list {
                        if out.muxer.is_none() {
                            if let Some(path) = out.record_path.clone() {
                                let spool = path.with_extension("mp4.spool");
                                match Mp4Muxer::new(
                                    spool,
                                    out.width,
                                    out.height,
                                    out.fps,
                                    enc.sps.clone(),
                                    enc.pps.clone(),
                                    out.encoders.asc().to_vec(),
                                    audio::SAMPLE_RATE,
                                    2,
                                ) {
                                    Ok(m) => out.muxer = Some(m),
                                    Err(e) => {
                                        stats.lock().unwrap().last_error =
                                            Some(format!("Could not create recording: {e}"));
                                        out.record_path = None;
                                        stats.lock().unwrap().recording = false;
                                    }
                                }
                            }
                        }
                        if let Some(client) = out.rtmp.as_mut() {
                            if !out.headers_sent {
                                if let Err(e) = client
                                    .send_avc_header(&enc.sps, &enc.pps)
                                    .and_then(|_| client.send_aac_header(out.encoders.asc()))
                                {
                                    stream_failed(out, &stats, e);
                                } else {
                                    out.headers_sent = true;
                                }
                            }
                        }
                        if let Some(muxer) = out.muxer.as_mut() {
                            if let Err(e) = muxer.add_video(&Sample {
                                data: enc.avcc.clone(),
                                pts_ms: enc.pts_ms,
                                keyframe: enc.keyframe,
                            }) {
                                stats.lock().unwrap().last_error =
                                    Some(format!("Recording write failed: {e}"));
                            }
                        }
                        if let Some(client) = out.rtmp.as_mut() {
                            if out.headers_sent {
                                if let Err(e) =
                                    client.send_video(&enc.avcc, enc.pts_ms as u32, enc.keyframe)
                                {
                                    stream_failed(out, &stats, e);
                                }
                            }
                        }
                        stats.lock().unwrap().encoded_frames += 1;
                    }
                }
                Err(e) => {
                    stats.lock().unwrap().last_error =
                        Some(format!("Video encoder error: {e}"));
                    stats.lock().unwrap().dropped_frames += 1;
                }
            }
            match out.encoders.encode_audio(&pcm) {
                Ok(aus) => {
                    for au in aus {
                        let pts_ms = out.audio_pts_samples * 1000 / audio::SAMPLE_RATE as u64;
                        out.audio_pts_samples += 1024;
                        if let Some(muxer) = out.muxer.as_mut() {
                            let _ = muxer.add_audio(&Sample {
                                data: au.clone(),
                                pts_ms,
                                keyframe: true,
                            });
                        }
                        if let Some(client) = out.rtmp.as_mut() {
                            if out.headers_sent {
                                if let Err(e) = client.send_audio(&au, pts_ms as u32) {
                                    stream_failed(out, &stats, e);
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    stats.lock().unwrap().last_error =
                        Some(format!("Audio encoder error: {e}"));
                }
            }
            out.frame_index += 1;
        }
        {
            let mut st = stats.lock().unwrap();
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
                st.dual_streaming = outputs.iter().filter(|o| o.rtmp.is_some()).count() > 1;
            }
            let elapsed = tick_start.elapsed();
            st.fps_actual = 1.0 / elapsed.max(frame_dur).as_secs_f32();
            st.encoder_load_pct =
                (encode_start.elapsed().as_secs_f32() / frame_dur.as_secs_f32() * 100.0).min(999.0);
        }
        let elapsed = tick_start.elapsed();
        if elapsed < frame_dur {
            std::thread::sleep(frame_dur - elapsed);
        } else {
            stats.lock().unwrap().dropped_frames +=
                (elapsed.as_millis() as u64 / frame_dur.as_millis() as u64).saturating_sub(1);
        }
        outputs.retain(|o| o.muxer.is_some() || o.record_path.is_some() || o.rtmp.is_some());
    }
    finish_outputs(&mut outputs, &stats);
}

fn finish_outputs(outputs: &mut Vec<Output>, stats: &SharedStats) {
    for out in outputs.iter_mut() {
        finish_recording(out, stats);
        out.rtmp = None;
    }
    outputs.clear();
    let mut st = stats.lock().unwrap();
    st.streaming = false;
    st.dual_streaming = false;
    st.dual_recording = false;
}

fn stream_failed(out: &mut Output, stats: &SharedStats, e: String) {
    out.rtmp = None;
    out.headers_sent = false;
    let mut st = stats.lock().unwrap();
    st.streaming = false;
    st.stream_bitrate_kbps = 0;
    st.last_error = Some(e.clone());
    drop(st);
    log_event(stats, format!("Stream disconnected: {e}"));
}

fn finish_recording(out: &mut Output, stats: &SharedStats) {
    if let Some(muxer) = out.muxer.take() {
        if let Some(path) = out.record_path.take() {
            match muxer.finalize(&path) {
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
                    stats.lock().unwrap().last_error =
                        Some(format!("Could not finalize recording: {e}"));
                }
            }
        }
    } else {
        out.record_path = None;
    }
    let mut st = stats.lock().unwrap();
    st.recording = false;
    st.record_secs = 0;
}

fn finish_output(output: &mut Option<Output>, stats: &SharedStats) {
    if let Some(out) = output.as_mut() {
        finish_recording(out, stats);
        out.rtmp = None;
        let mut st = stats.lock().unwrap();
        st.streaming = false;
    }
    *output = None;
}
