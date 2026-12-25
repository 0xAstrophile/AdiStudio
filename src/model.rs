use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Orientation {
    Portrait,
    Landscape,
}
impl Orientation {
    pub fn canvas_size(self) -> (u32, u32) {
        match self {
            Orientation::Portrait => (720, 1280),
            Orientation::Landscape => (1280, 720),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Orientation::Portrait => "Portrait",
            Orientation::Landscape => "Landscape",
        }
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
}
impl SourceKind {
    pub fn label(&self) -> &'static str {
        match self {
            SourceKind::Color => "Color Source",
            SourceKind::Text => "Text",
            SourceKind::Image => "Image",
            SourceKind::DisplayCapture => "Display Capture",
            SourceKind::WindowCapture => "Window Capture",
            SourceKind::Camera => "Video Capture Device",
            SourceKind::GameCapture => "Game Capture",
            SourceKind::ImageSlideshow => "Image Slideshow",
            SourceKind::Media => "Media Source",
            SourceKind::MobileCast => "Mobile Cast",
            SourceKind::Group => "Group",
            SourceKind::NestedScene => "Scene",
            SourceKind::Browser => "Browser Source",
        }
    }
    pub fn all() -> [SourceKind; 13] {
        [
            SourceKind::DisplayCapture,
            SourceKind::WindowCapture,
            SourceKind::GameCapture,
            SourceKind::Camera,
            SourceKind::Image,
            SourceKind::ImageSlideshow,
            SourceKind::Media,
            SourceKind::MobileCast,
            SourceKind::Group,
            SourceKind::NestedScene,
            SourceKind::Browser,
            SourceKind::Text,
            SourceKind::Color,
        ]
    }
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
}

pub fn default_true() -> bool { true }
pub fn default_one() -> f32 { 1.0 }
pub fn default_chroma_color() -> [u8; 3] { [0, 255, 0] }
pub fn default_similarity() -> f32 { 0.35 }
pub fn default_smoothness() -> f32 { 0.10 }

impl Source {
    pub fn new(id: u64, kind: SourceKind, n: usize) -> Self {
        let (x, y, w, h) = match kind {
            SourceKind::Color => (0.0, 0.0, 1.0, 1.0),
            SourceKind::Text => (0.08, 0.80, 0.84, 0.10),
            SourceKind::Image => (0.15, 0.15, 0.7, 0.45),
            SourceKind::Camera => (0.60, 0.64, 0.36, 0.30),
            _ => (0.0, 0.0, 1.0, 0.78),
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
}
impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Cut => "Cut",
            TransitionKind::Fade => "Fade",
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
    (1..=4)
        .map(|i| SoundPad {
            name: format!("Pad {i}"),
            path: String::new(),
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
            video_bitrate_kbps: 4500,
            audio_bitrate_kbps: 128,
            fps: 30,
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
        };
        let mut main = Scene {
            name: "Main".into(),
            sources: vec![],
        };
        let mut bg = p.new_source(SourceKind::Color);
        bg.name = "Background".into();
        main.sources.push(bg);
        main.sources.push(p.new_source(SourceKind::DisplayCapture));
        main.sources.push(p.new_source(SourceKind::Camera));
        let mut title = p.new_source(SourceKind::Text);
        title.text = "Welcome to my LIVE".into();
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
}
