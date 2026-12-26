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
    /// Honest waiting/stale status for canvas + Properties, so a
    /// black source never sits unexplained (2026-12-26: Game
    /// Capture 1280x720 black, no status anywhere).
    pub status: Option<String>,
    pub frames_received: u64,
    /// Active capture method for diagnostics ("Windows Graphics
    /// Capture", "BitBlt fallback", ...).
    pub method: String,
    pub last_frame: Option<std::time::Instant>,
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
    fn default() -> Self {
        Self {
            playing: true,
            loop_: true,
            volume: 1.0,
            seek_to: None,
        }
    }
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
    pub browser_control: crate::browser::SharedBrowserControl,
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

/// Dedicated HDMI capture-card heuristic from the device name
/// (Elgato/AVerMedia/generic HDMI grabbers). Used to offer auto-link
/// of the card's HDMI audio input; never hides a device.
pub fn is_capture_card(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "elgato",
        "avermedia",
        "cam link",
        "capture card",
        "hdmi capture",
        "usb video capture",
        "magewell",
        "blackmagic",
        "atem",
    ]
    .iter()
    .any(|k| n.contains(k))
}
pub fn capture_card_audio_hint(name: &str) -> Option<String> {
    if is_capture_card(name) {
        Some(format!("Capture card detected: {name}. Its HDMI audio usually appears as a separate input with a similar name; select it as Mic/Aux or Desktop Audio to auto-link."))
    } else {
        None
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
    start_provider_cfg(
        &ProviderConfig {
            kind,
            device_id: device_id.to_owned(),
            media_playing: true,
            media_loop: true,
            media_volume: 1.0,
            ..Default::default()
        },
        crate::audio::new_shared(),
    )
}

pub fn start_provider_cfg(
    cfg: &ProviderConfig,
    audio_state: crate::audio::SharedAudio,
) -> Provider {
    let kind = cfg.kind;
    let device_id = cfg.device_id.clone();
    let control: SharedMediaControl = Arc::new(Mutex::new(MediaControl {
        playing: cfg.media_playing,
        loop_: cfg.media_loop,
        volume: cfg.media_volume,
        seek_to: None,
    }));
    let browser_control: crate::browser::SharedBrowserControl =
        Arc::new(Mutex::new(crate::browser::BrowserControl::default()));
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
        SourceKind::IphoneUsb => {
            let state = state.clone();
            let stop = stop.clone();
            Some(std::thread::spawn(move || {
                crate::iphone::run_iphone_usb(state, stop);
            }))
        }
        SourceKind::MobileCast | SourceKind::Guest => {
            let state = state.clone();
            let stop = stop.clone();
            let port: u16 = device_id.parse().unwrap_or(if kind == SourceKind::Guest {
                crate::extras::GUEST_RTMP_PORT
            } else {
                1935
            });
            let volume = cfg.media_volume;
            Some(std::thread::spawn(move || {
                crate::ingest::run_ingest(state, stop, port, audio_state, volume);
            }))
        }
        SourceKind::Browser | SourceKind::PluginOverlay => {
            let state = state.clone();
            let stop = stop.clone();
            let raw = cfg.media_path.clone();
            // plugin overlay entry is a local html file -> file:// URL
            let url = if kind == SourceKind::PluginOverlay
                && !raw.starts_with("http")
                && !raw.starts_with("file:")
            {
                format!("file:///{}", raw.replace('\\', "/").trim_start_matches('/'))
            } else {
                raw
            };
            let bctl = browser_control.clone();
            Some(std::thread::spawn(move || {
                let cfg = crate::browser::BrowserConfig {
                    url,
                    transparent: true,
                    ..Default::default()
                };
                crate::browser::set_browser_audio_sink(audio_state.clone());
                crate::browser::run_browser_cfg(state, stop, &cfg, Some(bctl));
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
        browser_control,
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
                Some(p) => {
                    p.kind != cfg.kind
                        || p.device_id != cfg.device_id
                        || p.media_path != cfg.media_path
                }
                None => true,
            };
            if restart {
                if let Some(p) = self.map.remove(id) {
                    p.stop();
                }
                let audio = self
                    .audio_state
                    .clone()
                    .unwrap_or_else(crate::audio::new_shared);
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
        let cfgs: Vec<(u64, ProviderConfig)> = wanted
            .iter()
            .map(|(id, kind, dev)| {
                (
                    *id,
                    ProviderConfig {
                        kind: *kind,
                        device_id: dev.clone(),
                        media_playing: true,
                        media_loop: true,
                        media_volume: 1.0,
                        ..Default::default()
                    },
                )
            })
            .collect();
        self.sync_cfg(&cfgs);
    }
    pub fn media_control(&self, id: u64) -> Option<SharedMediaControl> {
        self.map.get(&id).map(|p| p.control.clone())
    }
    pub fn browser_control(&self, id: u64) -> Option<crate::browser::SharedBrowserControl> {
        self.map.get(&id).map(|p| p.browser_control.clone())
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

/// Media source thread: native demux/decode (MP4/MOV/MKV/WebM/AVI/WAV)
/// with Windows Media Foundation fallback for system codecs.
/// Play/pause/loop/seek clock lives here; audio goes to mixer.
fn run_media(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    path: &str,
    control: SharedMediaControl,
    audio_state: crate::audio::SharedAudio,
) {
    if path.is_empty() {
        let mut st = state.lock().unwrap();
        st.error = Some("Choose a media file in Properties.".into());
        st.running = false;
        return;
    }
    let mut player = match crate::media::MediaPlayer::open(path) {
        Ok(p) => p,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(e);
            st.running = false;
            return;
        }
    };
    let duration = player.info().duration;
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
        st.duration = duration;
        st.width = player.info().width;
        st.height = player.info().height;
    }
    if let Some(f) = player.seek(0.0) {
        let mut st = state.lock().unwrap();
        st.width = f.width;
        st.height = f.height;
        st.frame = Some(Arc::new(f));
    }
    let mut position = 0f64;
    let mut last = std::time::Instant::now();
    let mut frames = 0u32;
    let mut fps_last = std::time::Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let (playing, loop_, volume, seek) = {
            let mut ctl = control.lock().unwrap();
            (ctl.playing, ctl.loop_, ctl.volume, ctl.seek_to.take())
        };
        if let Some(target) = seek {
            position = target.clamp(0.0, duration.max(0.0));
            if let Some(f) = player.seek(position) {
                let mut st = state.lock().unwrap();
                st.width = f.width;
                st.height = f.height;
                st.frame = Some(Arc::new(f));
            }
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
                if let Some(f) = player.seek(0.0) {
                    state.lock().unwrap().frame = Some(Arc::new(f));
                }
            } else {
                position = duration;
                control.lock().unwrap().playing = false;
            }
        }
        let (frame, pcm) = player.advance(position, volume);
        if let Some(f) = frame {
            frames += 1;
            let mut st = state.lock().unwrap();
            st.width = f.width;
            st.height = f.height;
            st.frame = Some(Arc::new(f));
            st.error = None;
        }
        if !pcm.is_empty() {
            crate::audio::push_media_audio(&audio_state, &pcm);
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

#[cfg(test)]
mod capture_card_tests {
    use super::*;
    #[test]
    fn detects_cards_not_webcams() {
        assert!(is_capture_card("Elgato Cam Link 4K"));
        assert!(is_capture_card("AVerMedia Live Gamer MINI"));
        assert!(!is_capture_card("Integrated Webcam"));
        assert!(capture_card_audio_hint("Elgato HD60 X").is_some());
        assert!(capture_card_audio_hint("USB Camera").is_none());
    }
}

/// True when a frame is (near-)uniform black: sampled, cheap.
/// A live-but-black game capture (exclusive fullscreen, DRM,
/// minimized window) must say so instead of looking broken.
pub fn frame_is_black(frame: &Frame) -> bool {
    if frame.rgba.len() < 4 {
        return false;
    }
    let step = (frame.rgba.len() / 4 / 512).max(1) * 4;
    let mut i = 0;
    while i + 2 < frame.rgba.len() {
        if frame.rgba[i] > 8 || frame.rgba[i + 1] > 8 || frame.rgba[i + 2] > 8 {
            return false;
        }
        i += step;
    }
    true
}

/// No new frame for this long (after at least one frame) means
/// the capture path is stale: WGC delivered, then stopped
/// (proven on Ximena's laptop 2026-12-26, 42 s stale with the
/// target window open), or the content is perfectly static.
/// Either way, switch to the polling BitBlt fallback so the
/// preview is provably fresh instead of frozen.
pub const STALE_FRAME_SECS: f32 = 4.0;

pub fn stale_fallback_due(frames_received: u64, last_frame_age_secs: Option<f32>) -> bool {
    frames_received > 0
        && last_frame_age_secs
            .map(|age| age >= STALE_FRAME_SECS)
            .unwrap_or(false)
}

/// Canvas/Properties status line for a capture-like source.
/// None = live with real frames, nothing to explain.
pub fn capture_status(
    kind: SourceKind,
    device_id: &str,
    error: Option<&str>,
    status: Option<&str>,
    frames_received: u64,
    last_frame_age_secs: Option<f32>,
    black: bool,
) -> Option<String> {
    if let Some(e) = error {
        return Some(e.to_string());
    }
    if matches!(kind, SourceKind::WindowCapture | SourceKind::GameCapture)
        && device_id.trim().is_empty()
    {
        return Some(
            "Belum ada window dipilih. Buka Properties source ini, pilih window game-nya."
                .into(),
        );
    }
    if frames_received == 0 {
        return Some(status.map(|s| s.to_string()).unwrap_or_else(|| {
            "Menunggu frame pertama… pastikan window target terbuka dan tidak diminimize."
                .into()
        }));
    }
    if let Some(age) = last_frame_age_secs {
        if age > STALE_FRAME_SECS {
            // Do not blame the user/window: on Ximena's laptop
            // (2026-12-26) WGC delivered the first frames then
            // stopped while the target window was wide open.
            // A static window also legitimately produces no new
            // WGC frames. Either way the capture thread switches
            // to the BitBlt fallback; say that, not "minimized".
            return Some(format!(
                "Frame terakhir {age:.0} detik lalu — capture macet atau isi window tidak berubah. Beralih ke metode cadangan…"
            ));
        }
    }
    if black {
        return Some(
            "Frame diterima tapi hitam. Game exclusive fullscreen/DRM sering begitu — coba mode borderless/windowed, atau Display Capture."
                .into(),
        );
    }
    None
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn capture_status_explains_black_and_waiting() {
        // No window chosen (template Gameplay source).
        let s = capture_status(SourceKind::GameCapture, "", None, None, 0, None, false)
            .unwrap();
        assert!(s.contains("Belum ada window dipilih"));
        // Window chosen, no frame yet.
        let s = capture_status(
            SourceKind::GameCapture, "Game", None, None, 0, None, false,
        )
        .unwrap();
        assert!(s.contains("Menunggu frame"));
        // Live black frame.
        let s = capture_status(
            SourceKind::GameCapture, "Game", None, None, 120, Some(0.1), true,
        )
        .unwrap();
        assert!(s.contains("hitam"));
        // Stale: must not blame a minimized window (the target
        // was open when WGC stalled on Ximena's laptop).
        let s = capture_status(
            SourceKind::GameCapture, "Game", None, None, 120, Some(42.0), false,
        )
        .unwrap();
        assert!(s.contains("Frame terakhir 42 detik"));
        assert!(!s.contains("diminimize"));
        // Healthy live: silent.
        assert!(capture_status(
            SourceKind::GameCapture, "Game", None, None, 120, Some(0.1), false
        )
        .is_none());
        // Error wins.
        assert_eq!(
            capture_status(
                SourceKind::GameCapture, "Game", Some("Window not found: Game"),
                None, 0, None, false
            )
            .unwrap(),
            "Window not found: Game"
        );
    }

    #[test]
    fn stale_fallback_only_after_frames_then_silence() {
        // No frame ever: handled by the zero-frame path, not stale.
        assert!(!stale_fallback_due(0, None));
        assert!(!stale_fallback_due(0, Some(30.0)));
        // Fresh frames: keep WGC.
        assert!(!stale_fallback_due(120, Some(0.1)));
        assert!(!stale_fallback_due(120, Some(STALE_FRAME_SECS - 0.1)));
        // Delivered then stopped (42 s on Ximena's laptop): fall back.
        assert!(stale_fallback_due(120, Some(42.0)));
        assert!(stale_fallback_due(1, Some(STALE_FRAME_SECS)));
    }

    #[test]
    fn black_frame_detection() {
        let black = Frame { width: 64, height: 64, rgba: vec![0; 64 * 64 * 4] };
        assert!(frame_is_black(&black));
        let mut lit = black.rgba.clone();
        lit[100] = 200;
        // sampled step may skip index 100; light a broad area
        for i in (0..lit.len()).step_by(16) { lit[i] = 200; }
        let lit = Frame { width: 64, height: 64, rgba: lit };
        assert!(!frame_is_black(&lit));
    }
}
