use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Orientation {
    Portrait,
    Landscape,
}
impl Orientation {
    /// Legacy canvas size: the 720p class. Kept so existing callers keep
    /// compiling; new code should use `canvas_size_for` with the profile's
    /// selected `OutputResolution` (see `Profile::canvas_size_for`).
    pub fn canvas_size(self) -> (u32, u32) {
        self.canvas_size_for(OutputResolution::P720)
    }
    pub fn canvas_size_for(self, resolution: OutputResolution) -> (u32, u32) {
        resolution.canvas_size(self)
    }
    pub fn label(self) -> &'static str {
        match self {
            Orientation::Portrait => "Portrait",
            Orientation::Landscape => "Landscape",
        }
    }
    pub fn other(self) -> Orientation {
        match self {
            Orientation::Landscape => Orientation::Portrait,
            Orientation::Portrait => Orientation::Landscape,
        }
    }
}

/// Output resolution class. The same class drives both orientations, so
/// dual output encodes e.g. 1920x1080 landscape + 1080x1920 portrait.
/// Default is 720p: the lightweight setting for low-spec laptops.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum OutputResolution {
    #[default]
    P720,
    P1080,
}
impl OutputResolution {
    pub fn all() -> [OutputResolution; 2] {
        [OutputResolution::P720, OutputResolution::P1080]
    }
    /// Short class label, e.g. "720p" / "1080p".
    pub fn label(self) -> &'static str {
        match self {
            OutputResolution::P720 => "720p",
            OutputResolution::P1080 => "1080p",
        }
    }
    pub fn canvas_size(self, orientation: Orientation) -> (u32, u32) {
        match (self, orientation) {
            (OutputResolution::P720, Orientation::Landscape) => (1280, 720),
            (OutputResolution::P720, Orientation::Portrait) => (720, 1280),
            (OutputResolution::P1080, Orientation::Landscape) => (1920, 1080),
            (OutputResolution::P1080, Orientation::Portrait) => (1080, 1920),
        }
    }
    pub fn pixels(self) -> u64 {
        let (w, h) = self.canvas_size(Orientation::Landscape);
        w as u64 * h as u64
    }
}

/// How heavy an output preset is relative to 720p30 (= 1.0x), for UI
/// warnings on low-spec laptops. Dual output counts both orientations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutputLoad {
    Light,
    Moderate,
    Heavy,
    VeryHeavy,
}
impl OutputLoad {
    pub fn label(self) -> &'static str {
        match self {
            OutputLoad::Light => "Light",
            OutputLoad::Moderate => "Moderate",
            OutputLoad::Heavy => "Heavy",
            OutputLoad::VeryHeavy => "Very heavy",
        }
    }
}

/// One selectable output combination: resolution class + frame rate.
/// Stored in `Profile` as the two fields `output_resolution` and `fps`
/// (the latter predates presets), so old profile JSON keeps loading.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutputPreset {
    pub resolution: OutputResolution,
    pub fps: u32,
}
impl OutputPreset {
    pub const P720_30: OutputPreset = OutputPreset {
        resolution: OutputResolution::P720,
        fps: 30,
    };
    pub const P720_60: OutputPreset = OutputPreset {
        resolution: OutputResolution::P720,
        fps: 60,
    };
    pub const P1080_30: OutputPreset = OutputPreset {
        resolution: OutputResolution::P1080,
        fps: 30,
    };
    pub const P1080_60: OutputPreset = OutputPreset {
        resolution: OutputResolution::P1080,
        fps: 60,
    };
    /// Default preset: 1280x720@30 landscape / 720x1280@30 portrait.
    pub const DEFAULT: OutputPreset = OutputPreset::P720_30;

    /// All presets offered in Settings, lightest first.
    /// One step down the adaptive ladder 1080p60->1080p30->720p60->720p30.
    pub fn step_down(self) -> Option<Self> {
        match (self.resolution, self.fps) {
            (OutputResolution::P1080, 60) => Some(Self::P1080_30),
            (OutputResolution::P1080, _) => Some(Self::P720_60),
            (OutputResolution::P720, 60) => Some(Self::P720_30),
            _ => None,
        }
    }
    pub fn all() -> [OutputPreset; 4] {
        [
            OutputPreset::P720_30,
            OutputPreset::P720_60,
            OutputPreset::P1080_30,
            OutputPreset::P1080_60,
        ]
    }
    pub fn new(resolution: OutputResolution, fps: u32) -> Self {
        Self {
            resolution,
            fps: fps.clamp(1, 60),
        }
    }
    /// Parse a CLI-style preset name: "720p30", "720p60", "1080p30",
    /// "1080p60" (case-insensitive, optional '@', e.g. "1080p@60").
    pub fn parse(s: &str) -> Option<OutputPreset> {
        let s = s.trim().to_ascii_lowercase().replace('@', "");
        OutputPreset::all()
            .into_iter()
            .find(|p| p.short_label() == s)
    }
    /// "720p30" / "1080p60" style label (orientation independent).
    pub fn short_label(self) -> String {
        format!("{}{}", self.resolution.label(), self.fps)
    }
    pub fn canvas_size(self, orientation: Orientation) -> (u32, u32) {
        self.resolution.canvas_size(orientation)
    }
    /// Settings-row label for one orientation, e.g.
    /// "1920 x 1080 @ 60 FPS (1080p60)".
    pub fn label(self, orientation: Orientation) -> String {
        let (w, h) = self.canvas_size(orientation);
        format!("{w} x {h} @ {} FPS ({})", self.fps, self.short_label())
    }
    /// Canvas readout label, e.g. "1920 x 1080 | 60 FPS".
    pub fn readout(self, orientation: Orientation) -> String {
        let (w, h) = self.canvas_size(orientation);
        format!("{w} x {h} | {} FPS", self.fps)
    }
    /// Encode load relative to a single 720p30 output (= 1.0).
    pub fn relative_load(self, dual_output: bool) -> f32 {
        let base = OutputResolution::P720.pixels() as f32 * 30.0;
        let one = self.resolution.pixels() as f32 * self.fps.max(1) as f32 / base;
        if dual_output {
            one * 2.0
        } else {
            one
        }
    }
    pub fn load(self, dual_output: bool) -> OutputLoad {
        let load = self.relative_load(dual_output);
        if load <= 1.05 {
            OutputLoad::Light
        } else if load <= 2.3 {
            OutputLoad::Moderate
        } else if load <= 4.6 {
            OutputLoad::Heavy
        } else {
            OutputLoad::VeryHeavy
        }
    }
    /// Warning text for the Settings UI; `None` for the light default.
    pub fn load_warning(self, dual_output: bool) -> Option<String> {
        let load = self.relative_load(dual_output);
        match self.load(dual_output) {
            OutputLoad::Light => None,
            OutputLoad::Moderate => Some(format!(
                "{} is about {load:.1}x the encode load of 720p30. \
                 Fine on most laptops; watch Encoder % / dropped frames on low-spec machines.",
                self.short_label()
            )),
            OutputLoad::Heavy => Some(format!(
                "{} is about {load:.1}x the encode load of 720p30 and is heavy \
                 for low-spec laptops: expect high CPU use and possible dropped frames. \
                 720p30 is recommended there.",
                self.short_label()
            )),
            OutputLoad::VeryHeavy => Some(format!(
                "{} with dual output is about {load:.1}x the encode load of 720p30 \
                 (both orientations at once) and is very heavy for low-spec laptops: \
                 expect high CPU use and dropped frames. Use 720p30, or turn dual output off.",
                self.short_label()
            )),
        }
    }
    /// Suggested video bitrate for this preset. Advisory only: applying a
    /// preset does not overwrite the user's bitrate setting.
    /// Hard cap actually used for encoding, even if an old profile
    /// still stores the previous 4500 kbps default. Protects the
    /// uplink queue (and therefore the audio) on home internet.
    pub fn safe_video_bitrate_kbps(self, requested: u32) -> u32 {
        let cap = match (self.resolution, self.fps) {
            (OutputResolution::P720, 0..=30) => 2500,
            (OutputResolution::P720, _) => 3800,
            (OutputResolution::P1080, 0..=30) => 4500,
            (OutputResolution::P1080, _) => 6500,
        };
        requested.clamp(400, cap)
    }
    pub fn recommended_video_bitrate_kbps(self) -> u32 {
        match (self.resolution, self.fps) {
            // Safe for home upload + TikTok portrait (1.0.34):
            // 4500 kbps default saturated typical uplinks and the
            // resulting queueing chopped LIVE audio.
            (OutputResolution::P720, 0..=30) => 2500,
            (OutputResolution::P720, _) => 3500,
            (OutputResolution::P1080, 0..=30) => 4000,
            (OutputResolution::P1080, _) => 6000,
        }
    }
}
impl Default for OutputPreset {
    fn default() -> Self {
        OutputPreset::DEFAULT
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum SourceKind {
    #[default]
    Color,
    Text,
    Image,
    DisplayCapture,
    WindowCapture,
    GameCapture,
    Camera,
    ImageSlideshow,
    Media,
    MobileCast,
    Group,
    NestedScene,
    Browser,
    Chatbox,
    Counter,
    Guest,
    PluginOverlay,
    IphoneUsb,
    AiCohost,
}
impl SourceKind {
    pub fn label(&self) -> &'static str {
        match self {
            SourceKind::Color => "Color Source",
            SourceKind::Text => "Text",
            SourceKind::Image => "Image",
            SourceKind::DisplayCapture => "Display Capture",
            SourceKind::WindowCapture => "Window Capture",
            SourceKind::Camera => "Camera",
            SourceKind::GameCapture => "Game Capture",
            SourceKind::ImageSlideshow => "Image Slideshow",
            SourceKind::Media => "Media Source",
            SourceKind::MobileCast => "Mobile Cast",
            SourceKind::Group => "Group",
            SourceKind::NestedScene => "Scene",
            SourceKind::Browser => "Browser Source",
            SourceKind::Chatbox => "Chatbox Overlay",
            SourceKind::Counter => "Counter & Timer",
            SourceKind::Guest => "Guest Feed (Multi-Guest)",
            SourceKind::PluginOverlay => "Plugin Overlay",
            SourceKind::IphoneUsb => "iPhone USB",
            SourceKind::AiCohost => "AI Co-host HUD",
        }
    }
    /// Small glyph per kind for the source list.
    pub fn icon(&self) -> &'static str {
        match self {
            SourceKind::Camera => "\u{25c9}",
            SourceKind::DisplayCapture | SourceKind::WindowCapture | SourceKind::GameCapture => "\u{25a3}",
            SourceKind::Image | SourceKind::ImageSlideshow => "\u{25a6}",
            SourceKind::Media => "\u{25b6}",
            SourceKind::Browser | SourceKind::PluginOverlay => "\u{25ce}",
            SourceKind::Text => "T",
            SourceKind::Color => "\u{25a0}",
            SourceKind::AiCohost => "\u{2726}",
            SourceKind::IphoneUsb | SourceKind::MobileCast => "\u{25af}",
            _ => "\u{25aa}",
        }
    }
    /// Bahasa Indonesia label, plain words for non-technical users.
    /// `label()` stays English (source names, logs, reference parity);
    /// UI pickers should use `label_for(profile.language_id)`.
    pub fn label_id(&self) -> &'static str {
        match self {
            SourceKind::Color => "Warna",
            SourceKind::Text => "Teks",
            SourceKind::Image => "Gambar",
            SourceKind::DisplayCapture => "Tangkap Layar",
            SourceKind::WindowCapture => "Tangkap Jendela",
            SourceKind::Camera => "Kamera",
            SourceKind::GameCapture => "Tangkap Game",
            SourceKind::ImageSlideshow => "Slideshow Gambar",
            SourceKind::Media => "Video / Media",
            SourceKind::MobileCast => "Cast HP",
            SourceKind::Group => "Grup",
            SourceKind::NestedScene => "Scene",
            SourceKind::Browser => "Browser",
            SourceKind::Chatbox => "Overlay Chatbox",
            SourceKind::Counter => "Penghitung & Timer",
            SourceKind::Guest => "Tamu (Multi-Guest)",
            SourceKind::PluginOverlay => "Overlay Plugin",
            SourceKind::IphoneUsb => "iPhone USB",
            SourceKind::AiCohost => "HUD AI Co-host",
        }
    }
    /// Label in the UI language (`language_id` = Bahasa Indonesia).
    pub fn label_for(&self, language_id: bool) -> &'static str {
        if language_id {
            self.label_id()
        } else {
            self.label()
        }
    }
    pub fn all() -> [SourceKind; 19] {
        [
            SourceKind::DisplayCapture,
            SourceKind::WindowCapture,
            SourceKind::GameCapture,
            SourceKind::Camera,
            SourceKind::Image,
            SourceKind::ImageSlideshow,
            SourceKind::Media,
            SourceKind::MobileCast,
            SourceKind::IphoneUsb,
            SourceKind::Group,
            SourceKind::NestedScene,
            SourceKind::Browser,
            SourceKind::Chatbox,
            SourceKind::Counter,
            SourceKind::Guest,
            SourceKind::PluginOverlay,
            SourceKind::Text,
            SourceKind::Color,
            SourceKind::AiCohost,
        ]
    }
    /// Kinds backed by a live capture provider thread. `sync_providers`
    /// spawns one provider per such source, so a kind missing here is a
    /// dead feature: its backend exists but never runs. That was the
    /// iPhone USB bug — `capture` spawns `iphone::run_iphone_usb` for
    /// `IphoneUsb`, but the kind was absent here, so no provider was
    /// ever created for it.
    pub fn is_capture(&self) -> bool {
        matches!(
            self,
            SourceKind::DisplayCapture
                | SourceKind::WindowCapture
                | SourceKind::GameCapture
                | SourceKind::Camera
                | SourceKind::Media
                | SourceKind::MobileCast
                | SourceKind::Browser
                | SourceKind::Guest
                | SourceKind::PluginOverlay
                | SourceKind::IphoneUsb
                | SourceKind::AiCohost
        )
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Source {
    pub id: u64,
    pub name: String,
    pub kind: SourceKind,
    /// normalized rect in canvas space (0..1), may exceed for crop-style placement
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub visible: bool,
    pub locked: bool,
    pub opacity: f32,
    pub color: [u8; 3],
    pub text: String,
    pub font_size: f32,
    pub text_color: [u8; 3],
    pub image_path: String,
    /// capture target identifier: monitor index / window id / camera index (as string)
    pub device_id: String,
    pub device_name: String,
    pub flip_h: bool,
    pub flip_v: bool,
    /// crop fractions 0..0.9 from each side
    pub crop_l: f32,
    pub crop_t: f32,
    pub crop_r: f32,
    pub crop_b: f32,
    /// filters
    pub brightness: f32, // -1..1
    pub contrast: f32,   // 0..2, 1 = neutral
    pub saturation: f32, // 0..2, 1 = neutral
    /// media (video file) source
    #[serde(default)]
    pub media_path: String,
    #[serde(default = "default_true")]
    pub media_loop: bool,
    #[serde(default = "default_true")]
    pub media_playing: bool,
    #[serde(default = "default_one")]
    pub media_volume: f32,
    /// group children (Group source) / empty otherwise
    #[serde(default)]
    pub children: Vec<Source>,
    /// nested scene name (NestedScene source)
    #[serde(default)]
    pub scene_ref: String,
    /// chroma key filter
    #[serde(default)]
    pub chroma_enabled: bool,
    #[serde(default = "default_chroma_color")]
    pub chroma_color: [u8; 3],
    #[serde(default = "default_similarity")]
    pub chroma_similarity: f32,
    #[serde(default = "default_smoothness")]
    pub chroma_smoothness: f32,
    /// .cube LUT filter
    #[serde(default)]
    pub lut_path: String,
    #[serde(default = "default_one")]
    pub lut_strength: f32,
    /// sharpen filter amount 0..2 (0 = off)
    #[serde(default)]
    pub sharpen: f32,
    /// rounded corners radius as fraction of min(w,h), 0..0.5
    #[serde(default)]
    pub rounded_corners: f32,
    /// border width in canvas pixels at 720p (0 = off)
    #[serde(default)]
    pub border_width: f32,
    #[serde(default = "default_border_color")]
    pub border_color: [u8; 3],
    /// face beauty: smooth/brighten/warmth 0..1
    #[serde(default)]
    pub beauty_smooth: f32,
    #[serde(default)]
    pub beauty_brighten: f32,
    #[serde(default)]
    pub beauty_warmth: f32,
    /// Face AR style (camera/media sources)
    #[serde(default)]
    pub face_ar: crate::extras::FaceArStyle,
    /// chatbox/browser CSS preset
    #[serde(default)]
    pub css_preset: crate::extras::CssPreset,
    /// counter label / plugin name / guest name reuse
    #[serde(default)]
    pub counter_label: String,
}

pub fn default_true() -> bool {
    true
}
pub fn default_one() -> f32 {
    1.0
}
pub fn default_chroma_color() -> [u8; 3] {
    [0, 255, 0]
}
pub fn default_similarity() -> f32 {
    0.35
}
pub fn default_smoothness() -> f32 {
    0.10
}
pub fn default_border_color() -> [u8; 3] {
    [47, 107, 255]
}

impl Source {
    pub fn new(id: u64, kind: SourceKind, n: usize) -> Self {
        let (x, y, w, h) = match kind {
            SourceKind::Color => (0.0, 0.0, 1.0, 1.0),
            SourceKind::Text => (0.08, 0.80, 0.84, 0.10),
            SourceKind::Image => (0.15, 0.15, 0.7, 0.45),
            SourceKind::Camera => (0.66, 0.68, 0.30, 0.28),
            // HUD is an overlay, never full-screen by default.
            SourceKind::AiCohost => (0.68, 0.03, 0.29, 0.34),
            _ => (0.0, 0.0, 1.0, 1.0),
        };
        Self {
            id,
            name: format!("{} {}", kind.label(), n),
            kind,
            x,
            y,
            w,
            h,
            visible: true,
            locked: false,
            opacity: 1.0,
            color: [18, 20, 38],
            text: "AdiStudio".to_owned(),
            font_size: 54.0,
            text_color: [255, 255, 255],
            image_path: String::new(),
            device_id: String::new(),
            device_name: String::new(),
            flip_h: false,
            flip_v: false,
            crop_l: 0.0,
            crop_t: 0.0,
            crop_r: 0.0,
            crop_b: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            media_path: String::new(),
            media_loop: true,
            media_playing: true,
            media_volume: 1.0,
            children: Vec::new(),
            scene_ref: String::new(),
            chroma_enabled: false,
            chroma_color: [0, 255, 0],
            chroma_similarity: 0.35,
            chroma_smoothness: 0.10,
            lut_path: String::new(),
            lut_strength: 1.0,
            sharpen: 0.0,
            rounded_corners: 0.0,
            border_width: 0.0,
            border_color: [47, 107, 255],
            beauty_smooth: 0.0,
            beauty_brighten: 0.0,
            beauty_warmth: 0.0,
            face_ar: crate::extras::FaceArStyle::Off,
            css_preset: crate::extras::CssPreset::Default,
            counter_label: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Scene {
    pub name: String,
    pub sources: Vec<Source>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum TransitionKind {
    Cut,
    Fade,
    Slide,
    Swipe,
    FadeToColor,
}
impl TransitionKind {
    pub fn all() -> [TransitionKind; 5] {
        [
            TransitionKind::Cut,
            TransitionKind::Fade,
            TransitionKind::Slide,
            TransitionKind::Swipe,
            TransitionKind::FadeToColor,
        ]
    }
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Cut => "Cut",
            TransitionKind::Fade => "Fade",
            TransitionKind::Slide => "Slide",
            TransitionKind::Swipe => "Swipe",
            TransitionKind::FadeToColor => "Fade to Color",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct SoundPad {
    pub name: String,
    pub path: String,
    pub volume: f32,
}
pub fn default_soundboard() -> Vec<SoundPad> {
    // 12 built-in pads synthesized by AdiStudio itself (CC0, no
    // third-party samples); path "builtin:<name>" is rendered by
    // audio::synth_builtin_pad. Users can replace with own files.
    crate::audio::BUILTIN_PADS
        .iter()
        .map(|name| SoundPad {
            name: name.to_string(),
            path: format!("builtin:{name}"),
            volume: 0.8,
        })
        .collect()
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Profile {
    pub orientation: Orientation,
    pub scenes: Vec<Scene>,
    pub active_scene: usize,
    pub mic_volume: f32,     // linear gain 0..2
    pub desktop_volume: f32, // linear gain 0..2
    pub mic_muted: bool,
    pub desktop_muted: bool,
    pub mic_device: String,
    pub desktop_device: String,
    pub next_id: u64,
    pub transition: TransitionKind,
    pub transition_ms: u32,
    pub video_bitrate_kbps: u32,
    pub audio_bitrate_kbps: u32,
    pub fps: u32,
    /// output resolution class (720p default / 1080p); absent in profiles
    /// saved before presets existed, hence the serde default
    #[serde(default)]
    pub output_resolution: OutputResolution,
    pub record_dir: String,
    pub rtmp_url: String,
    /// stream key is NOT persisted unless user explicitly enables this
    pub remember_stream_key: bool,
    #[serde(default = "default_soundboard")]
    pub soundboard: Vec<SoundPad>,
    /// dual simultaneous output: also encode/record/stream the other orientation
    #[serde(default)]
    pub dual_output: bool,
    #[serde(default)]
    pub dual_rtmp_url: String,
    /// per-app audio: Windows process id for WASAPI process loopback (0 = all desktop)
    #[serde(default)]
    pub desktop_app_pid: u32,
    #[serde(default)]
    pub desktop_app_name: String,
    #[serde(default)]
    pub broadcast_title: String,
    #[serde(default)]
    pub broadcast_category: String,
    #[serde(default)]
    pub broadcast_topic: String,
    #[serde(default = "default_true")]
    pub alert_box: bool,
    #[serde(default = "default_true")]
    pub viewer_wishes: bool,
    #[serde(default)]
    pub virtual_camera: bool,
    /// recording container: mp4 | mkv | flv
    #[serde(default = "default_record_format")]
    pub record_format: String,
    /// First-run wizard done. Existing profiles default true so
    /// upgraders are not nagged; brand-new profiles start false.
    #[serde(default = "crate::extras::default_true")]
    pub wizard_done: bool,
    /// multi-track recording (mix + mic + desktop + extras tracks)
    #[serde(default)]
    pub multitrack: bool,
    /// replay buffer seconds (0 = off)
    #[serde(default)]
    pub replay_secs: u32,
    /// YouTube double stream (key is session-only, never persisted)
    #[serde(default)]
    pub youtube_enabled: bool,
    /// encoder preference: auto | hardware | software
    #[serde(default = "default_encoder_pref")]
    pub encoder_pref: String,
    #[serde(default)]
    pub pro_audio: crate::extras::ProAudio,
    #[serde(default)]
    pub tts_enabled: bool,
    #[serde(default)]
    pub web_remote_enabled: bool,
    #[serde(default = "default_remote_port")]
    pub web_remote_port: u16,
    #[serde(default)]
    pub auto_scene_enabled: bool,
    #[serde(default)]
    pub auto_scene_rules: Vec<crate::extras::AutoSceneRule>,
    #[serde(default)]
    pub reastream_enabled: bool,
    #[serde(default = "default_reastream_identifier")]
    pub reastream_identifier: String,
    /// Path to the user's own official ReaStream VST2 DLL (ReaPlugs);
    /// hosted in the isolated AdiStudio-VstHost helper process.
    #[serde(default)]
    pub reastream_vst_path: String,
    /// UI language: false = English, true = Bahasa Indonesia
    #[serde(default)]
    pub language_id: bool,
    /// UI scale percent (100/110/125/150), Ctrl+0 resets to 100
    #[serde(default = "default_ui_scale_percent")]
    pub ui_scale_percent: u32,
    /// Memory Guard lowers preview detail under RAM pressure
    #[serde(default = "default_true")]
    pub memory_guard_enabled: bool,
    /// update version the user chose to skip ("" = none)
    #[serde(default)]
    pub skipped_update_version: String,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Hand-rolled QR login lockout (unix seconds, 0 = none). Set
    /// when the platform rate-limits QR attempts so restarting the
    /// app cannot immediately burn more attempts.
    #[serde(default)]
    pub qr_cooldown_until_unix: i64,
    /// system UI font family name ("" = AdiStudio default)
    #[serde(default)]
    pub ui_font_family: String,
    /// bindable hotkeys: action -> "Ctrl+Shift+L" (24 actions)
    #[serde(default = "default_hotkeys")]
    pub hotkeys: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub auto_adapt_enabled: bool,
    /// Live Feed event filter: all | chat | gifts | activity
    #[serde(default = "default_live_feed_filter")]
    pub live_feed_filter: String,
    /// Live Feed event text size in px
    #[serde(default = "default_live_feed_font_px")]
    pub live_feed_font_px: f32,
    #[serde(default = "default_true")]
    pub live_feed_show_join: bool,
    /// Built-in soundboard pad played on gift ("" = off)
    #[serde(default)]
    pub alert_sound_gift: String,
    /// Built-in soundboard pad played on follow ("" = off)
    #[serde(default)]
    pub alert_sound_follow: String,
    /// Custom CSS for Alert Box / Chatbox overlays (subset, stored only)
    #[serde(default)]
    pub alert_custom_css: String,
    /// Comma-separated usernames TTS must never read aloud
    #[serde(default)]
    pub tts_blocked_users: String,
    /// Live Feed pop-out window options
    #[serde(default = "default_popout_opacity")]
    pub popout_opacity: f32,
    #[serde(default = "default_true")]
    pub popout_always_on_top: bool,
    #[serde(default)]
    pub popout_click_through: bool,
    #[serde(default)]
    pub pin_join_bar: bool,
    #[serde(default = "default_chatbox_message_limit")]
    pub chatbox_message_limit: u32,
    /// AI Co-host (Adi AI): one-click, template brain by default.
    #[serde(default)]
    pub cohost_enabled: bool,
    #[serde(default = "default_cohost_name")]
    pub cohost_name: String,
    #[serde(default = "default_cohost_persona")]
    pub cohost_persona: String,
    /// Pak Guru AI stage visual option (1.0.47): "klasik" = the
    /// previous pak-guru-ai.html scene (kept, default so existing
    /// installs look the same), "siswa" = Adi's newer
    /// pak-guru-ai__8.html scene with the student beside the
    /// teacher. Both pages ship byte-identical; this only picks
    /// which one the Guru persona stage renders.
    #[serde(default = "default_cohost_guru_visual")]
    pub cohost_guru_visual: String,
    /// Editable Adi AI persona text for the Gemini prompt.
    #[serde(default = "default_cohost_persona_text")]
    pub cohost_persona_text: String,
    #[serde(default)]
    pub cohost_topic: String,
    #[serde(default)]
    pub cohost_banned: String,
    #[serde(default = "default_cohost_cooldown")]
    pub cohost_cooldown_secs: u32,
    #[serde(default)]
    pub cohost_approve: bool,
    #[serde(default)]
    pub cohost_muted: bool,
    /// Template/local brain as fallback. Default OFF: with an API
    /// key saved, Gemini is the only answering brain.
    #[serde(default)]
    pub cohost_template_fallback: bool,
    #[serde(default = "default_cohost_volume")]
    pub cohost_volume: f32,
    /// Hear Adi AI on this PC's speaker (monitor). Default ON so
    /// test voice / manual test is audible without LIVE (1.0.55).
    #[serde(default = "default_cohost_monitor")]
    pub cohost_monitor: bool,
    /// Wireframe head colour: orange (default) / blue / green / purple.
    #[serde(default = "default_cohost_color")]
    pub cohost_color: String,
    /// Host display style: "head" (full-screen wireframe host,
    /// default) or "ring" (small corner overlay).
    #[serde(default = "default_cohost_style")]
    pub cohost_style: String,
    /// Natural Indonesian neural voice: "ardi" (male, default) or
    /// "gadis" (female), via Edge Read Aloud; local TTS fallback.
    #[serde(default = "default_cohost_voice")]
    pub cohost_voice: String,
    /// Gift-goal bar target in coins (0 = hide the bar).
    #[serde(default = "default_cohost_gift_goal")]
    pub cohost_gift_goal: u64,
}
pub fn default_cohost_name() -> String { "Adi AI".into() }
pub fn default_cohost_persona() -> String { "adi-ai".into() }
pub fn default_cohost_guru_visual() -> String { "klasik".into() }
pub fn default_cohost_persona_text() -> String {
    crate::cohost::DEFAULT_PERSONA_TEXT.into()
}
pub fn default_cohost_cooldown() -> u32 { 2 }
pub fn default_cohost_volume() -> f32 { 1.0 }
pub fn default_cohost_monitor() -> bool { true }
pub fn default_cohost_color() -> String { "orange".into() }
pub fn default_cohost_style() -> String { "head".into() }
pub fn default_cohost_voice() -> String { "ardi".into() }
pub fn default_cohost_gift_goal() -> u64 { 1000 }
pub fn default_live_feed_filter() -> String { "all".into() }
pub fn default_live_feed_font_px() -> f32 { 11.5 }
pub fn default_popout_opacity() -> f32 { 1.0 }
pub fn default_chatbox_message_limit() -> u32 { 30 }
pub fn default_hotkeys() -> std::collections::HashMap<String, String> {
    crate::extras::default_hotkey_map()
}
pub fn default_ui_scale_percent() -> u32 {
    100
}

pub fn default_record_format() -> String {
    "mp4".into()
}
pub fn default_encoder_pref() -> String {
    "auto".into()
}
pub fn default_reastream_identifier() -> String {
    "default".into()
}
pub fn default_remote_port() -> u16 {
    8765
}

impl Default for Profile {
    fn default() -> Self {
        let mut p = Self {
            orientation: Orientation::Landscape,
            scenes: vec![],
            active_scene: 0,
            mic_volume: 1.0,
            desktop_volume: 1.0,
            mic_muted: false,
            desktop_muted: false,
            mic_device: String::new(),
            desktop_device: String::new(),
            next_id: 1,
            transition: TransitionKind::Fade,
            transition_ms: 300,
            video_bitrate_kbps: 2500,
            audio_bitrate_kbps: 128,
            fps: 30,
            output_resolution: OutputResolution::P720,
            record_dir: String::new(),
            rtmp_url: String::new(),
            remember_stream_key: false,
            soundboard: default_soundboard(),
            dual_output: false,
            dual_rtmp_url: String::new(),
            desktop_app_pid: 0,
            desktop_app_name: String::new(),
            broadcast_title: String::new(),
            broadcast_category: String::new(),
            broadcast_topic: String::new(),
            alert_box: true,
            viewer_wishes: true,
            virtual_camera: false,
            record_format: default_record_format(),
            wizard_done: false,
            multitrack: false,
            replay_secs: 0,
            youtube_enabled: false,
            encoder_pref: default_encoder_pref(),
            pro_audio: crate::extras::ProAudio::default(),
            tts_enabled: false,
            web_remote_enabled: false,
            web_remote_port: default_remote_port(),
            auto_scene_enabled: false,
            auto_scene_rules: Vec::new(),
            reastream_enabled: false,
            reastream_identifier: default_reastream_identifier(),
            reastream_vst_path: String::new(),
            language_id: false,
            ui_scale_percent: 100,
            memory_guard_enabled: true,
            skipped_update_version: String::new(),
            auto_check_updates: true,
            qr_cooldown_until_unix: 0,
            ui_font_family: String::new(),
            hotkeys: default_hotkeys(),
            auto_adapt_enabled: false,
            live_feed_filter: default_live_feed_filter(),
            live_feed_font_px: default_live_feed_font_px(),
            live_feed_show_join: true,
            alert_sound_gift: String::new(),
            alert_sound_follow: String::new(),
            alert_custom_css: String::new(),
            tts_blocked_users: String::new(),
            popout_opacity: default_popout_opacity(),
            popout_always_on_top: true,
            popout_click_through: false,
            pin_join_bar: false,
            chatbox_message_limit: default_chatbox_message_limit(),
            cohost_enabled: false,
            cohost_name: default_cohost_name(),
            cohost_persona: default_cohost_persona(),
            cohost_guru_visual: default_cohost_guru_visual(),
            cohost_persona_text: default_cohost_persona_text(),
            cohost_topic: String::new(),
            cohost_banned: String::new(),
            cohost_cooldown_secs: default_cohost_cooldown(),
            cohost_approve: false,
            cohost_muted: false,
            cohost_template_fallback: false,
            cohost_volume: 1.0,
            cohost_monitor: true,
            cohost_color: default_cohost_color(),
            cohost_style: default_cohost_style(),
            cohost_voice: default_cohost_voice(),
            cohost_gift_goal: default_cohost_gift_goal(),
        };
        let mut main = Scene {
            name: "Main".into(),
            sources: vec![],
        };
        let mut bg = p.new_source(SourceKind::Color);
        bg.name = "Background".into();
        bg.color = [11, 14, 20];
        main.sources.push(bg);
        main.sources.push(p.new_source(SourceKind::DisplayCapture));
        let mut cam = p.new_source(SourceKind::Camera);
        cam.rounded_corners = 8.0;
        main.sources.push(cam);
        let mut title = p.new_source(SourceKind::Text);
        title.text = "Welcome to my LIVE".into();
        title.font_size = 36.0;
        title.x = 0.04;
        title.y = 0.88;
        title.w = 0.60;
        title.h = 0.08;
        main.sources.push(title);
        let mut brb = Scene {
            name: "Be Right Back".into(),
            sources: vec![],
        };
        let mut bg2 = p.new_source(SourceKind::Color);
        bg2.color = [24, 18, 44];
        brb.sources.push(bg2);
        let mut t2 = p.new_source(SourceKind::Text);
        t2.text = "Be right back".into();
        t2.y = 0.44;
        brb.sources.push(t2);
        p.scenes = vec![main, brb];
        p
    }
}

impl Profile {
    pub fn new_source(&mut self, kind: SourceKind) -> Source {
        let id = self.next_id;
        self.next_id += 1;
        Source::new(id, kind, id as usize)
    }
    pub fn scene(&self) -> &Scene {
        &self.scenes[self.active_scene.min(self.scenes.len().saturating_sub(1))]
    }

    /// Frame rate actually used for output (guards against a hand-edited
    /// or legacy profile value outside the supported range).
    pub fn effective_fps(&self) -> u32 {
        self.fps.clamp(1, 60)
    }
    /// Currently selected output preset (resolution class + fps).
    pub fn output_preset(&self) -> OutputPreset {
        OutputPreset::new(self.output_resolution, self.effective_fps())
    }
    /// Apply a preset from Settings. Takes effect the next time output
    /// starts; a running output is restarted by the engine. Does not
    /// change the user's bitrate (see
    /// `OutputPreset::recommended_video_bitrate_kbps` for a UI hint).
    pub fn set_output_preset(&mut self, preset: OutputPreset) {
        self.output_resolution = preset.resolution;
        self.fps = preset.fps.clamp(1, 60);
    }
    /// Snap a legacy fps value (e.g. 24 from the old FPS radio row) to the
    /// nearest preset fps so exactly one Settings preset is selected.
    /// Call once after loading a profile; output itself honors any fps
    /// in 1..=60 even without this.
    pub fn normalize_output_preset(&mut self) {
        self.fps = if self.fps > 45 { 60 } else { 30 };
        // 1.0.42: old profiles still store the pre-1.0.34
        // 4500 kbps default (Self-Test on Ximena's laptop:
        // video=4500kbps target=4628kbps at 720x1280@30). The
        // encode path already capped it silently, but Settings,
        // the status bar and diagnostics kept showing 4500/4628,
        // so nobody could tell what was really sent. Force the
        // stored value itself down to the safe rate for the
        // preset; the user can still raise it in Settings for
        // the next start, and safe_video_bitrate_kbps still
        // hard-caps whatever is stored.
        let preset = self.output_preset();
        let safe = preset.safe_video_bitrate_kbps(self.video_bitrate_kbps);
        if self.video_bitrate_kbps > safe {
            self.video_bitrate_kbps = if preset == OutputPreset::P720_30 {
                preset.recommended_video_bitrate_kbps()
            } else {
                safe
            };
        }
    }
    /// Canvas size for the profile's orientation at the selected class.
    pub fn canvas_size(&self) -> (u32, u32) {
        self.canvas_size_for(self.orientation)
    }
    /// Canvas size for one orientation at the selected class. Dual output
    /// uses this for both orientations, so both follow the chosen class.
    pub fn canvas_size_for(&self, orientation: Orientation) -> (u32, u32) {
        self.output_resolution.canvas_size(orientation)
    }
    /// Readout for the canvas row, e.g. "1920 x 1080 | 60 FPS".
    pub fn output_readout(&self) -> String {
        self.output_preset().readout(self.orientation)
    }
    pub fn output_readout_for(&self, orientation: Orientation) -> String {
        self.output_preset().readout(orientation)
    }
    /// Load warning for the current preset + dual-output combination,
    /// for display in Settings; `None` at the light 720p30 default.
    pub fn output_load_warning(&self) -> Option<String> {
        self.output_preset().load_warning(self.dual_output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_canvas_sizes_both_orientations() {
        assert_eq!(
            OutputPreset::P720_30.canvas_size(Orientation::Landscape),
            (1280, 720)
        );
        assert_eq!(
            OutputPreset::P720_30.canvas_size(Orientation::Portrait),
            (720, 1280)
        );
        assert_eq!(
            OutputPreset::P1080_60.canvas_size(Orientation::Landscape),
            (1920, 1080)
        );
        assert_eq!(
            OutputPreset::P1080_60.canvas_size(Orientation::Portrait),
            (1080, 1920)
        );
        // intermediate presets share the same sizes, only fps differs
        assert_eq!(
            OutputPreset::P720_60.canvas_size(Orientation::Landscape),
            (1280, 720)
        );
        assert_eq!(
            OutputPreset::P1080_30.canvas_size(Orientation::Portrait),
            (1080, 1920)
        );
        assert_eq!(OutputPreset::DEFAULT, OutputPreset::P720_30);
        assert_eq!(OutputPreset::all().len(), 4);
    }

    #[test]
    fn profile_default_is_light_720p30_and_preset_round_trips() {
        let mut p = Profile::default();
        assert_eq!(p.output_preset(), OutputPreset::P720_30);
        assert_eq!(p.canvas_size(), (1280, 720));
        assert_eq!(p.canvas_size_for(Orientation::Portrait), (720, 1280));
        assert_eq!(p.output_readout(), "1280 x 720 | 30 FPS");
        assert_eq!(p.output_load_warning(), None);

        p.set_output_preset(OutputPreset::P1080_60);
        assert_eq!(p.output_resolution, OutputResolution::P1080);
        assert_eq!(p.fps, 60);
        assert_eq!(p.canvas_size(), (1920, 1080));
        // dual output's other orientation follows the same class
        assert_eq!(p.canvas_size_for(Orientation::Portrait), (1080, 1920));
        assert_eq!(p.output_readout(), "1920 x 1080 | 60 FPS");
        assert_eq!(
            p.output_readout_for(Orientation::Portrait),
            "1080 x 1920 | 60 FPS"
        );
        let warning = p.output_load_warning().expect("1080p60 must warn");
        assert!(warning.contains("4.5x"), "{warning}");
        p.dual_output = true;
        let warning = p.output_load_warning().expect("dual 1080p60 must warn");
        assert!(warning.contains("9.0x"), "{warning}");
        assert_eq!(p.output_preset().load(true), OutputLoad::VeryHeavy);
        // applying a preset must not clobber the user's bitrate
        assert_eq!(p.video_bitrate_kbps, 2500); // safe home-uplink default (1.0.34)
        assert_eq!(
            OutputPreset::P1080_60.recommended_video_bitrate_kbps(),
            6000
        );
        // Old 4500 kbps default is capped to the safe uplink rate.
        assert_eq!(OutputPreset::P720_30.safe_video_bitrate_kbps(4500), 2500);
        assert_eq!(OutputPreset::P720_30.safe_video_bitrate_kbps(2000), 2000);
        // 1.0.42: a stored legacy 4500 kbps at 720p30 is forced
        // down to the safe 2500 in the profile itself, so
        // Settings/status/diagnostics stop showing 4500/4628.
        let mut legacy = Profile::default();
        legacy.video_bitrate_kbps = 4500;
        legacy.normalize_output_preset();
        assert_eq!(legacy.video_bitrate_kbps, 2500);
        // A deliberately lower rate is left alone.
        let mut low = Profile::default();
        low.video_bitrate_kbps = 1800;
        low.normalize_output_preset();
        assert_eq!(low.video_bitrate_kbps, 1800);
    }

    #[test]
    fn legacy_profile_json_without_resolution_loads_as_720p() {
        // Serialize a current profile, strip the new field, reload: this is
        // exactly the shape of profiles saved before presets existed.
        let mut p = Profile::default();
        p.fps = 60;
        let mut value = serde_json::to_value(&p).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("output_resolution")
            .expect("field present in new JSON");
        let loaded: Profile = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.output_resolution, OutputResolution::P720);
        // the legacy fps value is preserved, so 720p60 is selected
        assert_eq!(loaded.output_preset(), OutputPreset::P720_60);

        // legacy 24 fps still loads and outputs; normalize snaps to a preset
        let mut p24 = Profile::default();
        p24.fps = 24;
        let mut value = serde_json::to_value(&p24).unwrap();
        value.as_object_mut().unwrap().remove("output_resolution");
        let mut loaded: Profile = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.effective_fps(), 24);
        loaded.normalize_output_preset();
        assert_eq!(loaded.output_preset(), OutputPreset::P720_30);
    }

    #[test]
    fn preset_parse_and_labels() {
        assert_eq!(OutputPreset::parse("1080p60"), Some(OutputPreset::P1080_60));
        assert_eq!(OutputPreset::parse("720p@30"), Some(OutputPreset::P720_30));
        assert_eq!(
            OutputPreset::parse(" 1080P30 "),
            Some(OutputPreset::P1080_30)
        );
        assert_eq!(OutputPreset::parse("4k60"), None);
        assert_eq!(
            OutputPreset::P1080_60.label(Orientation::Portrait),
            "1080 x 1920 @ 60 FPS (1080p60)"
        );
        // legacy wrapper unchanged
        assert_eq!(Orientation::Landscape.canvas_size(), (1280, 720));
        assert_eq!(Orientation::Portrait.canvas_size(), (720, 1280));
    }

    #[test]
    fn iphone_usb_is_a_capture_source() {
        // Regression: without this, sync_providers never spawns
        // iphone::run_iphone_usb and the source stays black forever.
        assert!(SourceKind::IphoneUsb.is_capture());
        for kind in [
            SourceKind::DisplayCapture,
            SourceKind::WindowCapture,
            SourceKind::GameCapture,
            SourceKind::Camera,
            SourceKind::Media,
            SourceKind::MobileCast,
            SourceKind::Browser,
            SourceKind::Guest,
            SourceKind::PluginOverlay,
            SourceKind::AiCohost,
        ] {
            assert!(kind.is_capture(), "{kind:?}");
        }
        for kind in [
            SourceKind::Color,
            SourceKind::Text,
            SourceKind::Image,
            SourceKind::ImageSlideshow,
            SourceKind::Group,
            SourceKind::NestedScene,
            SourceKind::Chatbox,
            SourceKind::Counter,
        ] {
            assert!(!kind.is_capture(), "{kind:?}");
        }
    }

    #[test]
    fn source_kind_labels_bilingual_all_19() {
        assert_eq!(SourceKind::all().len(), 19);
        for kind in SourceKind::all() {
            assert!(!kind.label().trim().is_empty(), "{kind:?} EN label");
            assert!(!kind.label_id().trim().is_empty(), "{kind:?} ID label");
            assert_eq!(kind.label_for(false), kind.label());
            assert_eq!(kind.label_for(true), kind.label_id());
        }
        // Plain Indonesian for the capture kinds users pick most.
        assert_eq!(SourceKind::DisplayCapture.label_id(), "Tangkap Layar");
        assert_eq!(SourceKind::WindowCapture.label_id(), "Tangkap Jendela");
        assert_eq!(SourceKind::GameCapture.label_id(), "Tangkap Game");
        assert_eq!(SourceKind::Camera.label_id(), "Kamera");
        // English labels unchanged (saved source names rely on them).
        assert_eq!(SourceKind::Camera.label(), "Camera");
        assert_eq!(SourceKind::DisplayCapture.label(), "Display Capture");
    }
}
