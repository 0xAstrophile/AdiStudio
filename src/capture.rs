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
    let inner_handle = match kind {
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
        SourceKind::AiCohost => {
            // Ximena's own stage pages, rendered by the isolated
            // browser (Edge) at portrait 720x1280/30fps: Adi AI
            // head (ai-host-manusia.html) for most personas, her
            // complete Pak Guru AI classroom scene (pak-guru-ai.html)
            // for the Guru persona. cfg.media_path carries the
            // persona key so switching persona restarts this
            // provider with the right page. Ring style never spawns
            // this (main.rs only collects it in head style).
            let state = state.clone();
            let stop = stop.clone();
            let persona = cfg.media_path.clone();
            Some(std::thread::spawn(move || {
                let dir = std::env::temp_dir().join("adistudio-adi-ai-head");
                let _ = std::fs::create_dir_all(&dir);
                let page = dir.join(match persona.as_str() {
                    "guru" => "pak-guru-ai.html",
                    "guru-siswa" => "pak-guru-ai-siswa.html",
                    _ => "ai-host-manusia.html",
                });
                if std::fs::write(&page, crate::cohost::stage_page_html(&persona)).is_err() {
                    let mut st = state.lock().unwrap();
                    st.error = Some("Could not write Adi AI head page".into());
                    return;
                }
                let url = format!(
                    "file:///{}",
                    page.display().to_string().replace('\\', "/").trim_start_matches('/')
                );
                let cfg = crate::browser::BrowserConfig {
                    url,
                    // Full portrait resolution: the stage zoom-crops
                    // this frame ~1.39x, so capture at output size
                    // to keep the head sharp.
                    // 1.0.38: render the three.js stage at 540x960
                    // (pixels -44% vs 720x1280: browser paint, JPEG
                    // encode+decode all shrink) and let compose
                    // upscale to the 720x1280 output. TikTok
                    // recompresses anyway; measured server-side
                    // JPEG decode 4.58 -> 2.57 ms/frame.
                    width: 540,
                    height: 960,
                    fps_cap: 24,
                    transparent: false,
                    jpeg_quality: 70,
                    live_eval: Some(crate::cohost::head_live_eval),
                    ..Default::default()
                };
                crate::browser::run_browser_cfg(state, stop, &cfg, None);
            }))
        }
        _ => None,
    };
    // Supervisor: a panicking provider thread (camera/browser/plugin)
    // reports an error and stops only itself, never the app/LIVE.
    let handle = inner_handle.map(|h| {
        let state = state.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            if h.join().is_err() && !stop.load(Ordering::SeqCst) {
                let mut st = state.lock().unwrap();
                st.running = false;
                st.error = Some(
                    "Source stopped unexpectedly; toggle it off/on to restart it.".into(),
                );
            }
        })
    });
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
                Ok(img) => Ok(img.into_rgb8()),
                Err(_) => Err(e),
            }
        }
    }
}

/// Output is 30 fps: capture paths forward at most one frame
/// per this interval. Dropping earlier (before buffer copy /
/// decode) saves the copy+convert cost on a low-spec laptop.
/// A 60 Hz source forwards every other frame (~30 fps, well
/// inside the 4 s stale-fallback window); a static window
/// sends no WGC frames at all, which is the pre-existing
/// behaviour the stale fallback already handles.
pub(crate) const MIN_FRAME_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(33);

/// True when a frame arriving at `now` may be forwarded given
/// the last forwarded frame at `last` (None = first frame).
pub(crate) fn frame_due(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    last.map(|t| now.duration_since(t) >= MIN_FRAME_INTERVAL)
        .unwrap_or(true)
}

/// BGRA -> RGBA in place: swap R/B and force opaque alpha,
/// reusing the same allocation (no second Vec, no per-pixel
/// extend_from_slice). Trailing bytes past a whole pixel are
/// left untouched; callers validate the length first.
pub(crate) fn bgra_to_rgba_in_place(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
}

/// Pick a camera format that does not exceed output needs:
/// at most 30 fps and at most 1080p area when such a mode
/// exists (the old AbsoluteHighestFrameRate could pick
/// 1080p60/4K and burn CPU decoding frames the 30 fps
/// output never shows). Preference order: fps tier
/// (24..=30, then <24, then >30 lowest), resolution within
/// the 1080p cap (largest effective area, fps-weighted),
/// fps closest to 30, then cheapest-to-decode format.
/// None when no decodable color format is offered.
fn pick_camera_format(
    formats: &[nokhwa::utils::CameraFormat],
) -> Option<nokhwa::utils::CameraFormat> {
    use nokhwa::utils::FrameFormat;
    const MAX_AREA: u64 = 1920 * 1080;
    let format_rank = |f: FrameFormat| match f {
        FrameFormat::NV12 => 0,
        FrameFormat::YUYV => 1,
        FrameFormat::RAWRGB | FrameFormat::RAWBGR => 2,
        FrameFormat::MJPEG => 3,
        FrameFormat::GRAY => 4,
    };
    formats
        .iter()
        .filter(|f| f.format() != FrameFormat::GRAY)
        .min_by_key(|f| {
            let fps = f.frame_rate();
            let tier = if (24..=30).contains(&fps) {
                0
            } else if fps < 24 {
                1
            } else {
                2
            };
            let area = f.width() as u64 * f.height() as u64;
            let over_cap = area > MAX_AREA;
            // Under cap: larger fps-weighted area wins (negated
            // for ascending sort). Over cap: smallest area wins.
            let area_key = if over_cap {
                area as i64
            } else {
                -((area * fps.min(30) as u64 / 30) as i64)
            };
            let fps_key = if tier == 2 { fps - 30 } else { 30 - fps.min(30) };
            // Above 30 fps, lowest fps wins before resolution:
            // 720p60 must beat 1080p120 (decode cost), while in
            // the <=30 tiers resolution wins before fps.
            let fps_first = if tier == 2 { fps } else { 0 };
            (
                tier,
                fps_first,
                over_cap,
                area_key,
                fps_key,
                format_rank(f.format()),
            )
        })
        .copied()
}

fn run_camera(state: SharedProvider, stop: Arc<AtomicBool>, device_id: &str) {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    let index = device_id
        .parse::<u32>()
        .map(CameraIndex::Index)
        .unwrap_or(CameraIndex::Index(0));
    // Start from any decodable format, then switch to the
    // capped pick below before opening the stream. Never
    // AbsoluteHighestFrameRate (see pick_camera_format).
    let requested = RequestedFormat::new::<RgbFormat>(RequestedFormatType::None);
    let mut camera = match nokhwa::Camera::new(index, requested) {
        Ok(c) => c,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(format!("Camera unavailable: {e}"));
            st.running = false;
            return;
        }
    };
    if let Ok(formats) = camera.compatible_camera_formats() {
        if let Some(fmt) = pick_camera_format(&formats) {
            if fmt != camera.camera_format() {
                let decoders = [fmt.format()];
                let exact = RequestedFormat::with_formats(
                    RequestedFormatType::Exact(fmt),
                    &decoders,
                );
                // Best effort: if the driver rejects the capped
                // mode, keep the initial format rather than
                // failing the camera outright.
                let _ = camera.set_camera_requset(exact);
            }
        }
    }
    let chosen = camera.camera_format();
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
        st.method = format!(
            "Camera {}x{}@{}fps",
            chosen.width(),
            chosen.height(),
            chosen.frame_rate()
        );
        st.status = Some("Menunggu frame kamera pertama…".into());
        st.width = chosen.width();
        st.height = chosen.height();
    }
    // Only throttle when the negotiated mode is faster than
    // output; at a native 30 fps, jitter around 33 ms would
    // otherwise drop frames down to ~15 fps.
    let throttle = chosen.frame_rate() > 30;
    // 1.0.54: recycled RGBA buffer from the replaced published
    // frame (when no consumer still holds it), instead of a
    // fresh alloc + 255-fill of the whole frame every capture.
    let mut spare_rgba: Option<Vec<u8>> = None;
    let mut last_published: Option<std::time::Instant> = None;
    let mut frames = 0u32;
    let mut last = std::time::Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match camera.frame() {
            Ok(buffer) => {
                if throttle && !frame_due(last_published, std::time::Instant::now()) {
                    continue;
                }
                match decode_camera_buffer(&buffer) {
                    Ok(img) => {
                        let (w, h) = (img.width(), img.height());
                        // Alpha bytes are 255 in every camera frame
                        // this loop publishes, so a recycled buffer
                        // only needs its RGB rewritten; resize
                        // fills any growth with 255.
                        let mut rgba = spare_rgba.take().unwrap_or_default();
                        rgba.resize((w * h * 4) as usize, 255);
                        for (dst, px) in rgba
                            .chunks_exact_mut(4)
                            .zip(img.as_raw().chunks_exact(3))
                        {
                            dst[..3].copy_from_slice(px);
                            dst[3] = 255;
                        }
                        frames += 1;
                        last_published = Some(std::time::Instant::now());
                        let old = {
                            let mut st = state.lock().unwrap();
                            st.frames_received += 1;
                            st.last_frame = last_published;
                            st.status = None;
                            let old = st.frame.replace(Arc::new(Frame {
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
                            old
                        };
                        if let Some(old) = old {
                            if let Ok(mut f) = Arc::try_unwrap(old) {
                                spare_rgba = Some(std::mem::take(&mut f.rgba));
                            }
                        }
                    }
                    Err(e) => {
                        let mut st = state.lock().unwrap();
                        st.error = Some(format!("Camera frame decode failed: {e}"));
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                }
            }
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

/// Publish a decoded media frame, handing the replaced frame's
/// buffer back to the player for reuse when no consumer (engine
/// compose / UI preview) still holds it (1.0.54). When a consumer
/// does hold it, only our Arc reference drops -- no copy either way.
fn publish_media_frame(
    state: &SharedProvider,
    player: &mut crate::media::MediaPlayer,
    frame: Frame,
) {
    let old = {
        let mut st = state.lock().unwrap();
        st.width = frame.width;
        st.height = frame.height;
        st.frame.replace(Arc::new(frame))
    };
    if let Some(old) = old {
        if let Ok(f) = Arc::try_unwrap(old) {
            player.recycle_frame(f);
        }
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
        publish_media_frame(&state, &mut player, f);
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
                publish_media_frame(&state, &mut player, f);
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
                    publish_media_frame(&state, &mut player, f);
                }
            } else {
                position = duration;
                control.lock().unwrap().playing = false;
            }
        }
        let (frame, pcm) = player.advance(position, volume);
        if let Some(f) = frame {
            frames += 1;
            publish_media_frame(&state, &mut player, f);
            state.lock().unwrap().error = None;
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
mod perf_tests {
    use super::*;
    use nokhwa::utils::{CameraFormat, FrameFormat};

    #[test]
    fn throttle_drops_frames_under_33ms() {
        let t0 = std::time::Instant::now();
        // First frame always forwarded.
        assert!(frame_due(None, t0));
        // 60 Hz cadence: 16 ms frame dropped, 33 ms forwarded,
        // so an active window still delivers ~30 fps and the
        // 4 s stale fallback is never triggered by throttling.
        assert!(!frame_due(Some(t0), t0 + std::time::Duration::from_millis(16)));
        assert!(!frame_due(Some(t0), t0 + std::time::Duration::from_millis(32)));
        assert!(frame_due(Some(t0), t0 + std::time::Duration::from_millis(33)));
        assert!(frame_due(Some(t0), t0 + std::time::Duration::from_millis(100)));
    }

    #[test]
    fn bgra_swap_in_place() {
        // BGRA pixels -> RGBA, alpha forced opaque.
        let mut buf = vec![10, 20, 30, 0, 200, 150, 100, 128];
        bgra_to_rgba_in_place(&mut buf);
        assert_eq!(buf, vec![30, 20, 10, 255, 100, 150, 200, 255]);
        // Empty / partial trailing bytes do not panic.
        let mut empty: Vec<u8> = Vec::new();
        bgra_to_rgba_in_place(&mut empty);
        let mut partial = vec![1, 2, 3];
        bgra_to_rgba_in_place(&mut partial);
        assert_eq!(partial, vec![1, 2, 3]);
    }

    #[test]
    fn camera_format_capped_at_30fps_1080p() {
        let fmt = |w, h, f, fps| CameraFormat::new_from(w, h, f, fps);
        // 4K60 / 1080p60 must not win over 1080p30.
        let formats = vec![
            fmt(3840, 2160, FrameFormat::MJPEG, 60),
            fmt(1920, 1080, FrameFormat::MJPEG, 60),
            fmt(1920, 1080, FrameFormat::MJPEG, 30),
            fmt(1280, 720, FrameFormat::YUYV, 30),
            fmt(640, 480, FrameFormat::YUYV, 30),
        ];
        let pick = pick_camera_format(&formats).unwrap();
        assert_eq!((pick.width(), pick.height(), pick.frame_rate()), (1920, 1080, 30));
        // Only >30 fps modes: take the lowest fps, capped res.
        let formats = vec![
            fmt(1920, 1080, FrameFormat::MJPEG, 120),
            fmt(1280, 720, FrameFormat::MJPEG, 60),
        ];
        let pick = pick_camera_format(&formats).unwrap();
        assert_eq!(pick.frame_rate(), 60);
        // Only oversized modes: smallest area above the cap.
        let formats = vec![
            fmt(3840, 2160, FrameFormat::MJPEG, 30),
            fmt(2560, 1440, FrameFormat::MJPEG, 30),
        ];
        let pick = pick_camera_format(&formats).unwrap();
        assert_eq!((pick.width(), pick.height()), (2560, 1440));
        // Same res/fps: cheaper decode (YUYV) beats MJPEG.
        let formats = vec![
            fmt(1280, 720, FrameFormat::MJPEG, 30),
            fmt(1280, 720, FrameFormat::YUYV, 30),
        ];
        assert_eq!(pick_camera_format(&formats).unwrap().format(), FrameFormat::YUYV);
        // Nothing decodable / empty.
        assert!(pick_camera_format(&[]).is_none());
        assert!(pick_camera_format(&[fmt(640, 480, FrameFormat::GRAY, 30)]).is_none());
    }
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
