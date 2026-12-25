//! Capture providers: display, window, camera.
//! Each provider runs a thread publishing the latest frame.

use crate::compose::Frame;
use crate::model::SourceKind;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Default)]
pub struct ProviderState {
    pub frame: Option<Arc<Frame>>,
    pub error: Option<String>,
    pub running: bool,
    pub fps: f32,
    pub width: u32,
    pub height: u32,
    /// media source playback position / duration (seconds)
    pub position: f64,
    pub duration: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ProviderConfig {
    pub kind: SourceKind,
    pub device_id: String,
    pub media_path: String,
    pub media_playing: bool,
    pub media_loop: bool,
    pub media_volume: f32,
}

#[derive(Clone, Debug)]
pub struct MediaControl {
    pub playing: bool,
    pub loop_: bool,
    pub volume: f32,
    pub seek_to: Option<f64>,
}
impl Default for MediaControl {
    fn default() -> Self { Self { playing: true, loop_: true, volume: 1.0, seek_to: None } }
}
pub type SharedMediaControl = Arc<Mutex<MediaControl>>;

pub type SharedProvider = Arc<Mutex<ProviderState>>;

pub struct Provider {
    pub state: SharedProvider,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    pub kind: SourceKind,
    pub device_id: String,
    pub media_path: String,
    pub control: SharedMediaControl,
}

impl Provider {
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub fn list_monitors() -> Vec<DeviceInfo> {
    #[cfg(windows)]
    {
        crate::capture_windows::list_monitors()
    }
    #[cfg(not(windows))]
    {
        crate::capture_linux::list_monitors()
    }
}

pub fn list_windows() -> Vec<DeviceInfo> {
    #[cfg(windows)]
    {
        crate::capture_windows::list_windows()
    }
    #[cfg(not(windows))]
    {
        crate::capture_linux::list_windows()
    }
}

pub fn list_processes() -> Vec<DeviceInfo> {
    #[cfg(windows)]
    {
        crate::capture_windows::list_processes()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn list_cameras() -> Vec<DeviceInfo> {
    match nokhwa::query(nokhwa::utils::ApiBackend::Auto) {
        Ok(cams) => cams
            .iter()
            .map(|c| DeviceInfo {
                id: match c.index() {
                    nokhwa::utils::CameraIndex::Index(i) => i.to_string(),
                    nokhwa::utils::CameraIndex::String(s) => s.clone(),
                },
                name: c.human_name().to_string(),
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub fn start_provider(kind: SourceKind, device_id: &str) -> Provider {
    start_provider_cfg(&ProviderConfig { kind, device_id: device_id.to_owned(), media_playing: true, media_loop: true, media_volume: 1.0, ..Default::default() }, crate::audio::new_shared())
}

pub fn start_provider_cfg(cfg: &ProviderConfig, audio_state: crate::audio::SharedAudio) -> Provider {
    let kind = cfg.kind;
    let device_id = cfg.device_id.clone();
    let control: SharedMediaControl = Arc::new(Mutex::new(MediaControl {
        playing: cfg.media_playing, loop_: cfg.media_loop, volume: cfg.media_volume, seek_to: None,
    }));
    let state: SharedProvider = Arc::new(Mutex::new(ProviderState::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let handle = match kind {
        SourceKind::Camera => {
            let state = state.clone();
            let stop = stop.clone();
            let id = device_id.clone();
            Some(std::thread::spawn(move || run_camera(state, stop, &id)))
        }
        SourceKind::DisplayCapture | SourceKind::WindowCapture | SourceKind::GameCapture => {
            let state = state.clone();
            let stop = stop.clone();
            let id = device_id.clone();
            Some(std::thread::spawn(move || {
                #[cfg(windows)]
                crate::capture_windows::run_capture(state, stop, kind, &id);
                #[cfg(not(windows))]
                crate::capture_linux::run_capture(state, stop, kind, &id);
            }))
        }
        SourceKind::Media => {
            let state = state.clone();
            let stop = stop.clone();
            let path = cfg.media_path.clone();
            let control = control.clone();
            Some(std::thread::spawn(move || {
                run_media(state, stop, &path, control, audio_state);
            }))
        }
        SourceKind::MobileCast => {
            let state = state.clone();
            let stop = stop.clone();
            let port: u16 = device_id.parse().unwrap_or(1935);
            let volume = cfg.media_volume;
            Some(std::thread::spawn(move || {
                crate::ingest::run_ingest(state, stop, port, audio_state, volume);
            }))
        }
        SourceKind::Browser => {
            let state = state.clone();
            let stop = stop.clone();
            let url = cfg.media_path.clone();
            Some(std::thread::spawn(move || {
                crate::browser::run_browser(state, stop, &url);
            }))
        }
        _ => None,
    };
    Provider {
        state,
        stop,
        handle,
        kind,
        device_id,
        media_path: cfg.media_path.clone(),
        control,
    }
}

fn decode_camera_buffer(
    buffer: &nokhwa::Buffer,
) -> Result<image::ImageBuffer<image::Rgb<u8>, Vec<u8>>, nokhwa::NokhwaError> {
    use nokhwa::pixel_format::RgbFormat;
    match buffer.decode_image::<RgbFormat>() {
        Ok(img) => Ok(img),
        Err(e) => {
            // MJPEG cameras: decode the JPEG ourselves (nokhwa built
            // without its mozjpeg decoder for MSVC cross-builds)
            match image::load_from_memory(buffer.buffer()) {
                Ok(img) => Ok(img.to_rgb8()),
                Err(_) => Err(e),
            }
        }
    }
}

fn run_camera(state: SharedProvider, stop: Arc<AtomicBool>, device_id: &str) {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    let index = device_id
        .parse::<u32>()
        .map(CameraIndex::Index)
        .unwrap_or(CameraIndex::Index(0));
    let requested =
        RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut camera = match nokhwa::Camera::new(index, requested) {
        Ok(c) => c,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(format!("Camera unavailable: {e}"));
            st.running = false;
            return;
        }
    };
    if let Err(e) = camera.open_stream() {
        let mut st = state.lock().unwrap();
        st.error = Some(format!("Could not open camera: {e}"));
        st.running = false;
        return;
    }
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
    }
    let mut frames = 0u32;
    let mut last = std::time::Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match camera.frame() {
            Ok(buffer) => match decode_camera_buffer(&buffer) {
                Ok(img) => {
                    let (w, h) = (img.width(), img.height());
                    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                    for px in img.pixels() {
                        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                    frames += 1;
                    let mut st = state.lock().unwrap();
                    st.frame = Some(Arc::new(Frame {
                        width: w,
                        height: h,
                        rgba,
                    }));
                    st.width = w;
                    st.height = h;
                    st.error = None;
                    if last.elapsed() >= std::time::Duration::from_secs(1) {
                        st.fps = frames as f32 / last.elapsed().as_secs_f32();
                        frames = 0;
                        last = std::time::Instant::now();
                    }
                }
                Err(e) => {
                    let mut st = state.lock().unwrap();
                    st.error = Some(format!("Camera frame decode failed: {e}"));
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            },
            Err(e) => {
                let mut st = state.lock().unwrap();
                st.error = Some(format!("Camera stopped: {e}"));
                st.running = false;
                break;
            }
        }
    }
    let _ = camera.stop_stream();
    let mut st = state.lock().unwrap();
    st.running = false;
}

/// Registry of active providers keyed by source id.
#[derive(Default)]
pub struct Providers {
    map: HashMap<u64, Provider>,
    registry: crate::engine::SharedProviders,
    audio_state: Option<crate::audio::SharedAudio>,
}
impl Providers {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_audio(&mut self, audio: crate::audio::SharedAudio) {
        self.audio_state = Some(audio);
    }
    pub fn registry(&self) -> crate::engine::SharedProviders {
        self.registry.clone()
    }
    fn publish_registry(&self) {
        let mut reg = self.registry.lock().unwrap();
        reg.clear();
        for (id, p) in &self.map {
            reg.insert(*id, p.state.clone());
        }
    }
    /// Ensure providers exist for all capture sources in the scene set.
    pub fn sync_cfg(&mut self, wanted: &[(u64, ProviderConfig)]) {
        let wanted_ids: Vec<u64> = wanted.iter().map(|w| w.0).collect();
        let stale: Vec<u64> = self
            .map
            .keys()
            .filter(|id| !wanted_ids.contains(id))
            .copied()
            .collect();
        for id in stale {
            if let Some(p) = self.map.remove(&id) {
                p.stop();
            }
        }
        for (id, cfg) in wanted {
            let restart = match self.map.get(id) {
                Some(p) => p.kind != cfg.kind || p.device_id != cfg.device_id || p.media_path != cfg.media_path,
                None => true,
            };
            if restart {
                if let Some(p) = self.map.remove(id) {
                    p.stop();
                }
                let audio = self.audio_state.clone().unwrap_or_else(crate::audio::new_shared);
                self.map.insert(*id, start_provider_cfg(cfg, audio));
            } else if let Some(p) = self.map.get(id) {
                let mut ctl = p.control.lock().unwrap();
                ctl.playing = cfg.media_playing;
                ctl.loop_ = cfg.media_loop;
                ctl.volume = cfg.media_volume;
            }
        }
        self.publish_registry();
    }
    pub fn sync(&mut self, wanted: &[(u64, SourceKind, String)]) {
        let cfgs: Vec<(u64, ProviderConfig)> = wanted.iter().map(|(id, kind, dev)| {
            (*id, ProviderConfig { kind: *kind, device_id: dev.clone(), media_playing: true, media_loop: true, media_volume: 1.0, ..Default::default() })
        }).collect();
        self.sync_cfg(&cfgs);
    }
    pub fn media_control(&self, id: u64) -> Option<SharedMediaControl> {
        self.map.get(&id).map(|p| p.control.clone())
    }
    pub fn frames(&self) -> HashMap<u64, Arc<Frame>> {
        let mut out = HashMap::new();
        for (id, p) in &self.map {
            if let Some(f) = &p.state.lock().unwrap().frame {
                out.insert(*id, f.clone());
            }
        }
        out
    }
    pub fn state(&self, id: u64) -> Option<SharedProvider> {
        self.map.get(&id).map(|p| p.state.clone())
    }
    pub fn stop_all(&mut self) {
        for (_, p) in self.map.drain() {
            p.stop();
        }
        self.publish_registry();
    }
}

/// Media source thread: decode H.264+AAC MP4 in real time with
/// play/pause/loop/seek; audio goes to the mixer media channel.
fn run_media(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    path: &str,
    control: SharedMediaControl,
    audio_state: crate::audio::SharedAudio,
) {
    use crate::media::{AudioDecoder, Mp4File, VideoDecoder};
    if path.is_empty() {
        let mut st = state.lock().unwrap();
        st.error = Some("Choose a media file (H.264 MP4) in Properties.".into());
        st.running = false;
        return;
    }
    let file = match Mp4File::open(path) {
        Ok(f) => f,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(e);
            st.running = false;
            return;
        }
    };
    let duration = file.duration;
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
        st.duration = duration;
        if let Some(v) = &file.video {
            st.width = v.width;
            st.height = v.height;
        }
    }
    let mut vdec = file.video.as_ref().and_then(|t| VideoDecoder::new(t).ok());
    let mut adec = AudioDecoder::new(
        file.audio.as_ref().map(|t| t.asc.as_slice()).unwrap_or(&[]),
    );
    let mut v_idx = 0usize;
    let mut a_idx = 0usize;
    let mut position = 0f64;
    let mut last = std::time::Instant::now();
    let mut frames = 0u32;
    let mut fps_last = std::time::Instant::now();
    // decode first frame immediately so preview is not black when paused
    let seek_to = |file: &Mp4File,
                   vdec: &mut Option<VideoDecoder>,
                   adec: &mut AudioDecoder,
                   target: f64,
                   state: &SharedProvider|
     -> (usize, usize) {
        let mut vi = 0usize;
        if let (Some(track), Some(dec)) = (&file.video, vdec.as_mut()) {
            dec.reset();
            // start at keyframe at or before target, decode forward to target
            let mut start = 0usize;
            for (i, s) in track.samples.iter().enumerate() {
                if s.key && s.pts <= target {
                    start = i;
                }
                if s.pts > target {
                    break;
                }
            }
            let mut shown = None;
            let mut i = start;
            while i < track.samples.len() && track.samples[i].pts <= target {
                let s = &track.samples[i];
                if let Some(f) = dec.decode_avcc(file.sample_bytes(s), s.key) {
                    shown = Some(f);
                }
                i += 1;
            }
            vi = i;
            if let Some(f) = shown {
                let mut st = state.lock().unwrap();
                st.width = f.width;
                st.height = f.height;
                st.frame = Some(Arc::new(f));
            }
        }
        let ai = file
            .audio
            .as_ref()
            .map(|t| t.samples.iter().position(|s| s.pts > target).unwrap_or(t.samples.len()))
            .unwrap_or(0);
        *adec = AudioDecoder::new(
            file.audio.as_ref().map(|t| t.asc.as_slice()).unwrap_or(&[]),
        );
        (vi, ai)
    };
    let (vi, ai) = seek_to(&file, &mut vdec, &mut adec, 0.0, &state);
    v_idx = vi;
    a_idx = ai;
    while !stop.load(Ordering::SeqCst) {
        let (playing, loop_, volume, seek) = {
            let mut ctl = control.lock().unwrap();
            (ctl.playing, ctl.loop_, ctl.volume, ctl.seek_to.take())
        };
        if let Some(target) = seek {
            position = target.clamp(0.0, duration.max(0.0));
            let (vi, ai) = seek_to(&file, &mut vdec, &mut adec, position, &state);
            v_idx = vi;
            a_idx = ai;
            last = std::time::Instant::now();
        }
        if !playing {
            last = std::time::Instant::now();
            state.lock().unwrap().position = position;
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        let now = std::time::Instant::now();
        position += now.duration_since(last).as_secs_f64();
        last = now;
        if duration > 0.0 && position >= duration {
            if loop_ {
                position = 0.0;
                let (vi, ai) = seek_to(&file, &mut vdec, &mut adec, 0.0, &state);
                v_idx = vi;
                a_idx = ai;
            } else {
                position = duration;
                control.lock().unwrap().playing = false;
            }
        }
        // video samples due
        if let (Some(track), Some(dec)) = (&file.video, vdec.as_mut()) {
            while v_idx < track.samples.len() && track.samples[v_idx].pts <= position {
                let s = &track.samples[v_idx];
                if let Some(f) = dec.decode_avcc(file.sample_bytes(s), s.key) {
                    frames += 1;
                    let mut st = state.lock().unwrap();
                    st.width = f.width;
                    st.height = f.height;
                    st.frame = Some(Arc::new(f));
                    st.error = None;
                }
                v_idx += 1;
            }
        }
        // audio samples due
        if let Some(track) = &file.audio {
            while a_idx < track.samples.len() && track.samples[a_idx].pts <= position {
                let s = &track.samples[a_idx];
                let pcm = adec.decode(file.sample_bytes(s), volume);
                crate::audio::push_media_audio(&audio_state, &pcm);
                a_idx += 1;
            }
        }
        {
            let mut st = state.lock().unwrap();
            st.position = position;
            if fps_last.elapsed() >= std::time::Duration::from_secs(1) {
                st.fps = frames as f32 / fps_last.elapsed().as_secs_f32();
                frames = 0;
                fps_last = std::time::Instant::now();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    state.lock().unwrap().running = false;
}
