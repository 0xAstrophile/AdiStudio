//! AdiStudio - lightweight native Rust live studio.
//! Layout follows the reference studio workspace: menu bar, canvas +
//! Live Feed, source toolbar, five bottom docks, status bar.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod browser;
mod browser_login;
mod capture;
mod cohost;
#[cfg(not(windows))]
mod capture_linux;
#[cfg(windows)]
mod capture_windows;
mod compose;
mod diagnostics;
mod encode;
mod engine;
mod extras;
mod i18n;
mod ingest;
mod iphone;
mod livecore;
mod media;
mod memguard;
mod mfenc;
mod model;
mod mp4;
mod mux;
mod perf;
mod platform;
mod probe;
mod rtmp;
mod ui;
mod update;
mod vcam;
mod webremote;

use capture::Providers;
use compose::ImageCache;
use engine::{Engine, EngineCmd};
use model::{Orientation, OutputPreset, Profile, Source, SourceKind, TransitionKind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

enum QrEvent {
    Qr(String),
    Status(String),
    Done(platform::Session),
    /// Failure message + QR lockout seconds to persist.
    Error(String, u64),
}

enum AutoEvent {
    Status(String),
    Found(String, platform::Session),
    Error(String),
}

const BG: egui::Color32 = egui::Color32::from_rgb(13, 16, 23);
const PANEL: egui::Color32 = egui::Color32::from_rgb(22, 27, 38);
const PANEL2: egui::Color32 = egui::Color32::from_rgb(28, 34, 48);
const BORDER: egui::Color32 = egui::Color32::from_rgb(50, 61, 85);
const TEXT: egui::Color32 = egui::Color32::from_rgb(226, 232, 240);
const DIM: egui::Color32 = egui::Color32::from_rgb(148, 163, 184);
const BLUE: egui::Color32 = egui::Color32::from_rgb(37, 99, 235);
const RED: egui::Color32 = egui::Color32::from_rgb(220, 38, 38);
const GREEN: egui::Color32 = egui::Color32::from_rgb(34, 197, 94);
const AMBER: egui::Color32 = egui::Color32::from_rgb(245, 158, 11);
/// Readable blue for text/links on dark panels (BLUE fill is too dark
/// for small text: 4.19:1). Fills keep BLUE with white text.
const BLUE_TEXT: egui::Color32 = egui::Color32::from_rgb(110, 168, 254);
const ON_AMBER: egui::Color32 = egui::Color32::from_rgb(26, 18, 5);
/// Calm selected-row tint instead of a full saturated blue fill.
const SELECT_TINT: egui::Color32 = egui::Color32::from_rgb(30, 46, 82);

fn profile_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(base).join("AdiStudio").join("profile.json")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
        PathBuf::from(base).join("adistudio").join("profile.json")
    }
}

fn default_record_dir() -> String {
    #[cfg(windows)]
    {
        let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
        PathBuf::from(base)
            .join("Videos")
            .join("AdiStudio")
            .display()
            .to_string()
    }
    #[cfg(not(windows))]
    {
        format!(
            "{}/Videos/AdiStudio",
            std::env::var("HOME").unwrap_or_default()
        )
    }
}

fn load_profile() -> Profile {
    let path = profile_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(mut p) = serde_json::from_str::<Profile>(&text) {
            if p.scenes.is_empty() {
                p = Profile::default();
            }
            if p.record_dir.is_empty() {
                p.record_dir = default_record_dir();
            }
            // Bot renamed Adi AI (1.0.22): migrate old stored name.
            if p.cohost_name.trim().eq_ignore_ascii_case("jarvis") {
                p.cohost_name = "Adi AI".into();
            }
            if p.cohost_persona == "jarvis" {
                p.cohost_persona = "adi-ai".into();
            }
            p.active_scene = p.active_scene.min(p.scenes.len() - 1);
            p.normalize_output_preset();
            return p;
        }
    }
    let mut p = Profile::default();
    p.record_dir = default_record_dir();
    p
}

fn save_profile(profile: &Profile) {
    let path = profile_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(profile) {
        let _ = std::fs::write(path, text);
    }
}

fn demo_profile() -> Profile {
    let mut p = Profile::default();
    p.record_dir = default_record_dir();
    for scene in p.scenes.iter_mut() {
        for src in scene.sources.iter_mut() {
            if src.kind.is_capture() {
                src.kind = SourceKind::Color;
                src.color = if src.name.contains("Camera") {
                    [37, 99, 235]
                } else {
                    [23, 37, 66]
                };
            }
        }
    }
    p
}

#[derive(Clone, Copy, PartialEq)]
enum SettingsTab {
    General,
    Stream,
    Output,
    Audio,
    Video,
    Adaptive,
    Hotkeys,
    Updates,
    About,
}

#[derive(Clone, Copy, PartialEq)]
enum DragMode {
    Move,
    Resize,
}

struct AdiStudio {
    profile: Profile,
    program_scene: usize,
    studio_mode: bool,
    pause_live: bool,
    providers: Providers,
    audio_state: audio::SharedAudio,
    audio_capture: Option<audio::AudioCapture>,
    engine: Engine,
    images: ImageCache,
    selected_source: Option<u64>,
    preview_texture: Option<egui::TextureHandle>,
    program_texture: Option<egui::TextureHandle>,
    zoom: f32,
    show_live_feed: bool,
    show_settings: bool,
    settings_tab: SettingsTab,
    show_add_source: bool,
    add_kind: SourceKind,
    add_name: String,
    add_device_id: String,
    add_visible: bool,
    show_properties: bool,
    show_filters: bool,
    show_about: bool,
    double_layout: bool,
    show_soundboard: bool,
    live_feed_popout: bool,
    show_shortcuts: bool,
    show_import: bool,
    import_path: String,
    rename_scene: Option<String>,
    stream_key: String,
    notice: Option<String>,
    probe: Option<probe::Probe>,
    drag: Option<(u64, DragMode, egui::Vec2)>,
    mic_peak_display: f32,
    desktop_peak_display: f32,
    last_save: Instant,
    demo: bool,
    // platform (own account, unofficial-lawful)
    session: Option<platform::Session>,
    live: platform::LiveFeed,
    show_signin: bool,
    show_prelive: bool,
    prelive_net_ok: bool,
    prelive_net_rx: Option<mpsc::Receiver<bool>>,
    prelive_confirmed: bool,
    snap_guides: (Option<f32>, Option<f32>),
    show_manage_broadcast: bool,
    /// 1.0.41: Create Room succeeded; persistent (non-expiring)
    /// "Room siap" status in Manage + dock until LIVE starts.
    /// Session-only, like the stream key it belongs to.
    room_ready: bool,
    /// 1.0.44: when the current room/key was created and whether
    /// the key came from Create Room (vs typed manually). A room
    /// key dies on Stop (room finished) and on its expire time;
    /// reusing it made LIVE never appear while bitrate flowed.
    room_created_at: Option<Instant>,
    key_from_room: bool,
    show_boost: bool,
    show_account: bool,
    chat_input: String,
    cookie_paste: String,
    qr_texture: Option<egui::TextureHandle>,
    qr_status: String,
    qr_rx: Option<mpsc::Receiver<QrEvent>>,
    qr_cancel: Arc<AtomicBool>,
    auto_rx: Option<mpsc::Receiver<AutoEvent>>,
    auto_cancel: Arc<AtomicBool>,
    auto_status: String,
    auto_consent: bool,
    pending_session: Option<(String, platform::Session)>,
    account_status: String,
    boost_status: String,
    boost_budget: String,
    boost_duration_min: u32,
    boost_use_pack: bool,
    boost_confirm: String,
    boost_handoff: String,
    show_welcome: bool,
    show_tutorial: bool,
    show_goody_bag: bool,
    show_live_summary: bool,
    goody_winner: String,
    ui_scale: f32,
    language_id: bool,
    source_search: String,
    group_child_kind: SourceKind,
    // 1.0.3 extras
    show_extras: bool,
    live_extras: extras::LiveExtras,
    tts: Option<extras::TtsQueue>,
    web_remote: Option<webremote::WebRemote>,
    reastream_rx: Option<extras::ReaStreamReceiver>,
    vst_host: Option<extras::VstHostProcess>,
    vst_status: String,
    counter_value: i64,
    timer_started: Option<Instant>,
    last_event_seq: u64,
    alert_seen: Option<(u64, Instant, String)>,
    /// 1.0.39: engine config sync throttle (profile clone cost).
    last_cfg_sync: Instant,
    last_cfg_scene: usize,
    last_cfg_pause: bool,
    youtube_key: String,
    cast_addr: String,
    auto_rule_window: String,
    auto_rule_scene: String,
    last_auto_check: Instant,
    extras_status: String,
    // 1.0.4: LIVE Goal + LIVE Studio panel handoff
    goal_description: String,
    goal_gift_id: String,
    goal_target: u32,
    goal_status: String,
    goal_state: Option<platform::LiveGoalState>,
    studio_panel_status: String,
    show_selftest: bool,
    selftest_checks: Vec<diagnostics::Check>,
    selftest_manual: Vec<bool>,
    selftest_status: String,
    update_status: String,
    update_info: Option<update::ReleaseInfo>,
    mem_snapshot: memguard::MemSnapshot,
    guard_state: memguard::GuardState,
    last_engine_warning: Option<String>,
    last_mem_check: Instant,
    undo_stack: Vec<Profile>,
    redo_stack: Vec<Profile>,
    binding_action: Option<String>,
    // 1.0.7 exactness: Extension Hub / Camera & Devices / phone popups /
    // Live Feed settings / diagnostics samples
    show_extension_hub: bool,
    show_camera_devices: bool,
    phone_popup: Option<extras::CastKind>,
    show_live_feed_settings: bool,
    cast_child: Option<std::process::Child>,
    cast_status: String,
    cast_camera_back: bool,
    cast_rotation: u32,
    cast_mic: bool,
    hub_facts: Option<extras::ExtensionFacts>,
    bonjour_cache: Option<(bool, String)>,
    diag_ring: diagnostics::SampleRing,
    diag_started: Instant,
    // 1.0.8: detached Studio Preview + floating host notices
    detached_preview: bool,
    detached_program: bool,
    detached_texture: Option<egui::TextureHandle>,
    notice_seen: Option<(String, Instant)>,
    iphone_usb_status: String,
    last_diag_sample: Instant,
    eco_mode: bool,
    last_dropped: u64,
    last_adapt_check: Instant,
    // 1.0.17: dock visibility (Docks menu really toggles panels),
    // profile dirty-check, preview render cache, startup one-shots.
    show_dock_scenes: bool,
    show_dock_sources: bool,
    show_dock_mixer: bool,
    show_dock_transitions: bool,
    show_dock_controls: bool,
    last_profile_hash: u64,
    preview_cache: [Option<u64>; 3],
    startup_applied: bool,
    auto_update_checked: bool,
    device_enum_cache: Option<(Instant, Vec<String>, Vec<String>)>,
    update_rx: Option<mpsc::Receiver<Result<update::ReleaseInfo, String>>>,
    // 1.0.18: measured preview pacing (real fps in status bar)
    preview_fps: f32,
    preview_last_upload: Option<Instant>,
    preview_compose_ms: f32,
    show_cohost: bool,
    cohost_queue: cohost::Queue,
    cohost_brain: Option<cohost::Brain>,
    cohost_status: String,
    cohost_brain_label: String,
    cohost_test_user: String,
    cohost_test_text: String,
    cohost_pending: Option<(cohost::Event, String)>,
    cohost_gemini_input: String,
    cohost_reader_rx: Option<mpsc::Receiver<cohost::Event>>,
    cohost_reader_stop: Arc<AtomicBool>,
    cohost_reader_last_try: Instant,
    cohost_reader_status: Arc<std::sync::Mutex<String>>,
    cohost_gemini_rx: Option<mpsc::Receiver<(u64, Result<(String, String, usize, usize), String>)>>,
    cohost_brain_detail: String,
    cohost_gemini_answers: u64,
    cohost_key_test_rx: Option<mpsc::Receiver<String>>,
    cohost_gemini_event: Option<cohost::Event>,
    cohost_last_speak: Instant,
    cohost_last_event: Instant,
    cohost_speaking_until: Instant,
    /// Tracked TTS utterances not yet finished/failed (1.0.45):
    /// the next comment never starts while speech is pending,
    /// so a card can never be replaced mid-read.
    cohost_tts_pending:
        std::collections::BTreeMap<u64, (cohost::TtsRole, Instant)>,
    /// Pak Guru card generation counter (stale-event guard).
    cohost_board_gen: u64,
    cohost_gift_coins: u64,
    /// Last LiveFeed seq already fed to Adi AI (chat/gift/like/share).
    cohost_feed_seq: u64,
    /// Aggregated like burst awaiting one thanks (never spam).
    cohost_like_burst: u64,
    cohost_like_user: String,
    cohost_like_since: Instant,
    cohost_last_social_thanks: Instant,
    /// 1.0.49 Method 2: LIVE runs in official TikTok LIVE Studio
    /// via AdiStudio virtual camera (no stream key). Comments
    /// from Adi's own room are accepted exactly as while RTMP
    /// streaming; turning it off stops Pak Guru cleanly.
    external_live: bool,
    /// 1.0.51 LIVE core engine component status line shown in
    /// Manage Broadcast; empty until first check.
    livecore_status: String,
    livecore_rx: Option<mpsc::Receiver<Result<livecore::Report, String>>>,
}


impl AdiStudio {
    fn new(demo: bool) -> Self {
        let profile = if demo { demo_profile() } else { load_profile() };
        let program_scene = profile.active_scene;
        let mut providers = Providers::new();
        let audio_state = audio::new_shared();
        providers.set_audio(audio_state.clone());
        let audio_capture = Some(audio::AudioCapture::start_with_app(
            audio_state.clone(),
            &profile.mic_device,
            &profile.desktop_device,
            profile.desktop_app_pid,
        ));
        let engine = Engine::start(profile.clone(), audio_state.clone(), providers.registry());
        let mut app = Self {
            profile,
            program_scene,
            studio_mode: false,
            pause_live: false,
            providers,
            audio_state,
            audio_capture,
            engine,
            images: ImageCache::new(),
            selected_source: None,
            preview_texture: None,
            program_texture: None,
            zoom: 1.0,
            show_live_feed: true,
            show_settings: false,
            settings_tab: SettingsTab::General,
            show_add_source: false,
            add_kind: SourceKind::DisplayCapture,
            add_name: String::new(),
            add_device_id: String::new(),
            add_visible: true,
            show_properties: false,
            show_filters: false,
            show_about: false,
            double_layout: false,
            show_soundboard: false,
            live_feed_popout: false,
            show_shortcuts: false,
            show_import: false,
            import_path: String::new(),
            rename_scene: None,
            stream_key: String::new(),
            notice: None,
            probe: None,
            drag: None,
            mic_peak_display: 0.0,
            desktop_peak_display: 0.0,
            last_save: Instant::now(),
            demo,
            session: if demo {
                None
            } else {
                let (accounts, active) = platform::list_accounts();
                if !active.is_empty() {
                    browser_login::set_current_profile(&active);
                }
                accounts
                    .into_iter()
                    .find(|a| a.id == active)
                    .map(|a| a.session)
                    .or_else(platform::load_session)
            },
            live: platform::LiveFeed::new(),
            show_signin: false,
            show_prelive: false,
            prelive_net_ok: false,
            prelive_net_rx: None,
            prelive_confirmed: false,
            livecore_status: String::new(),
            livecore_rx: None,
            snap_guides: (None, None),
            show_manage_broadcast: false,
            room_ready: false,
            room_created_at: None,
            key_from_room: false,
            show_boost: false,
            show_account: false,
            chat_input: String::new(),
            cookie_paste: String::new(),
            qr_texture: None,
            qr_status: String::new(),
            qr_rx: None,
            qr_cancel: Arc::new(AtomicBool::new(false)),
            auto_rx: None,
            auto_cancel: Arc::new(AtomicBool::new(false)),
            auto_status: String::new(),
            auto_consent: false,
            pending_session: None,
            account_status: String::new(),
            boost_status: String::new(),
            boost_budget: String::new(),
            boost_duration_min: 60,
            boost_use_pack: true,
            boost_confirm: String::new(),
            boost_handoff: String::new(),
            show_welcome: false,
            show_tutorial: false,
            show_goody_bag: false,
            show_live_summary: false,
            goody_winner: String::new(),
            ui_scale: 1.0,
            language_id: false,
            source_search: String::new(),
            group_child_kind: SourceKind::Text,
            show_extras: false,
            live_extras: extras::LiveExtras::default(),
            tts: None,
            web_remote: None,
            reastream_rx: None,
            vst_host: None,
            vst_status: String::new(),
            counter_value: 0,
            timer_started: None,
            last_event_seq: 0,
            alert_seen: None,
            last_cfg_sync: Instant::now() - Duration::from_secs(1),
            last_cfg_scene: usize::MAX,
            last_cfg_pause: false,
            youtube_key: String::new(),
            cast_addr: String::new(),
            auto_rule_window: String::new(),
            auto_rule_scene: String::new(),
            last_auto_check: Instant::now(),
            extras_status: String::new(),
            goal_description: String::new(),
            goal_gift_id: String::new(),
            goal_target: 10,
            goal_status: String::new(),
            goal_state: None,
            studio_panel_status: String::new(),
            show_selftest: false,
            selftest_checks: Vec::new(),
            selftest_manual: Vec::new(),
            selftest_status: String::new(),
            update_status: String::new(),
            update_info: None,
            mem_snapshot: memguard::snapshot(),
            guard_state: memguard::GuardState::new(),
            last_engine_warning: None,
            last_mem_check: Instant::now(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            binding_action: None,
            show_extension_hub: false,
            show_camera_devices: false,
            phone_popup: None,
            show_live_feed_settings: false,
            cast_child: None,
            cast_status: String::new(),
            cast_camera_back: true,
            cast_rotation: 0,
            cast_mic: false,
            hub_facts: None,
            bonjour_cache: None,
            diag_ring: diagnostics::SampleRing::default(),
            diag_started: Instant::now(),
            detached_preview: false,
            detached_program: true,
            detached_texture: None,
            notice_seen: None,
            iphone_usb_status: String::new(),
            last_diag_sample: Instant::now(),
            eco_mode: false,
            last_dropped: 0,
            last_adapt_check: Instant::now(),
            show_dock_scenes: true,
            show_dock_sources: true,
            show_dock_mixer: true,
            show_dock_transitions: true,
            show_dock_controls: true,
            last_profile_hash: 0,
            preview_cache: [None; 3],
            startup_applied: false,
            auto_update_checked: false,
            device_enum_cache: None,
            update_rx: None,
            preview_fps: 0.0,
            preview_last_upload: None,
            preview_compose_ms: 0.0,
            show_cohost: false,
            cohost_queue: cohost::Queue::new(),
            cohost_brain: None,
            cohost_status: String::new(),
            cohost_brain_label: "Template".into(),
            cohost_test_user: "Rina".into(),
            cohost_test_text: "halo bang, lagi main apa?".into(),
            cohost_pending: None,
            cohost_gemini_input: String::new(),
            cohost_reader_rx: None,
            cohost_reader_stop: Arc::new(AtomicBool::new(true)),
            cohost_reader_last_try: Instant::now() - Duration::from_secs(60),
            cohost_reader_status: Arc::new(std::sync::Mutex::new(String::new())),
            cohost_gemini_rx: None,
            cohost_brain_detail: String::new(),
            cohost_gemini_answers: 0,
            cohost_key_test_rx: None,
            cohost_gemini_event: None,
            cohost_last_speak: Instant::now() - Duration::from_secs(60),
            cohost_last_event: Instant::now(),
            cohost_speaking_until: Instant::now(),
            cohost_tts_pending: std::collections::BTreeMap::new(),
            cohost_board_gen: 0,
            cohost_gift_coins: 0,
            cohost_feed_seq: 0,
            cohost_like_burst: 0,
            cohost_like_user: String::new(),
            cohost_like_since: Instant::now(),
            cohost_last_social_thanks: Instant::now() - Duration::from_secs(120),
            external_live: false,
        };
        app.language_id = app.profile.language_id;
        app.ui_scale = app.profile.ui_scale_percent.max(50) as f32 / 100.0;
        app.sync_providers();
        app
    }

    fn lang(&self) -> i18n::Lang {
        i18n::Lang::from_id(self.language_id)
    }
    fn tr(&self, key: &str) -> &'static str {
        i18n::t(self.lang(), key)
    }
    /// Inline bilingual string for dialog bodies (EN, ID).
    fn tr2(&self, en: &'static str, id: &'static str) -> &'static str {
        if self.language_id { id } else { en }
    }
    /// Human wording for audio error codes, in the UI language only
    /// (never raw cpal/OS text, never mixed EN/ID).
    fn human_audio_error(&self, code: &str, is_mic: bool) -> String {
        match code {
            "mic_not_found" => self.tr2("Mic not found", "Mic nggak ketemu").into(),
            "mic_config_error" => self
                .tr2("Mic cannot be opened", "Mic nggak bisa dibuka")
                .into(),
            "mic_stream_error" => self
                .tr2(
                    "Mic stopped - check Windows mic permission / another app using it",
                    "Mic berhenti - cek izin mic Windows / dipakai aplikasi lain",
                )
                .into(),
            "desktop_not_found" => self
                .tr2("Desktop sound not found", "Suara komputer nggak ketemu")
                .into(),
            _ if is_mic => self.tr2("Mic problem", "Mic bermasalah").into(),
            _ => self.tr2("Audio problem", "Audio bermasalah").into(),
        }
    }
    fn sync_providers(&mut self) {
        fn collect(
            src: &Source,
            wanted: &mut Vec<(u64, capture::ProviderConfig)>,
            cohost_head: bool,
            cohost_on: bool,
            cohost_persona: &str,
        ) {
            // AiCohost browser stage only in head style; ring is
            // native-drawn and must not burn a browser on the laptop.
            if src.kind.is_capture()
                && (src.kind != SourceKind::AiCohost || (cohost_head && cohost_on))
            {
                wanted.push((
                    src.id,
                    capture::ProviderConfig {
                        kind: src.kind,
                        device_id: src.device_id.clone(),
                        // AiCohost: media_path carries the persona
                        // key, so switching persona (Adi AI head
                        // <-> Pak Guru AI scene) restarts the stage
                        // browser with the right page automatically.
                        media_path: if src.kind == SourceKind::AiCohost {
                            cohost_persona.to_string()
                        } else {
                            src.media_path.clone()
                        },
                        media_playing: src.media_playing,
                        media_loop: src.media_loop,
                        media_volume: src.media_volume,
                    },
                ));
            }
            for child in &src.children {
                collect(child, wanted, cohost_head, cohost_on, cohost_persona);
            }
        }
        let mut wanted = Vec::new();
        let cohost_head = self.profile.cohost_style != "ring";
        // Head browser runs whenever AI Co-host is ON, including
        // offline preview before LIVE (1.0.28); OFF stops it.
        let cohost_on = self.profile.cohost_enabled;
        // Stage key = persona + Pak Guru visual option, so
        // switching visual restarts the stage with that page.
        let cohost_persona = cohost::stage_key(
            &self.profile.cohost_persona,
            &self.profile.cohost_guru_visual,
        );
        for scene in &self.profile.scenes {
            for src in &scene.sources {
                collect(src, &mut wanted, cohost_head, cohost_on, &cohost_persona);
            }
        }
        self.providers.sync_cfg(&wanted);
    }

    fn restart_audio(&mut self) {
        if let Some(cap) = self.audio_capture.take() {
            cap.stop();
        }
        self.audio_capture = Some(audio::AudioCapture::start_with_app(
            self.audio_state.clone(),
            &self.profile.mic_device,
            &self.profile.desktop_device,
            self.profile.desktop_app_pid,
        ));
    }

    fn active_scene(&self) -> &model::Scene {
        &self.profile.scenes[self.profile.active_scene]
    }
    fn active_scene_mut(&mut self) -> &mut model::Scene {
        let idx = self.profile.active_scene;
        &mut self.profile.scenes[idx]
    }
    // ---------- AI Co-host (Adi AI) ----------
    fn cohost_display_name(&self) -> String {
        cohost::display_name(
            cohost::Persona::from_str(&self.profile.cohost_persona),
            &self.profile.cohost_name,
        )
    }
    fn cohost_brain(&mut self) -> &mut cohost::Brain {
        if self.cohost_brain.is_none() {
            let mut brain = cohost::Brain::new(
                cohost::Persona::from_str(&self.profile.cohost_persona),
                &self.profile.cohost_name.clone(),
                &self.profile.cohost_topic.clone(),
                &self.profile.cohost_banned.clone(),
            );
            brain.set_persona_text(&self.profile.cohost_persona_text.clone());
            brain.load_learned();
            self.cohost_brain = Some(brain);
        }
        self.cohost_brain.as_mut().unwrap()
    }
    fn cohost_refresh_brain(&mut self) {
        // Settings edits must not wipe the bounded chat context.
        let (history, variation) = match self.cohost_brain.as_mut() {
            Some(b) => (b.take_history(), b.take_variation_state()),
            None => (Default::default(), Default::default()),
        };
        self.cohost_brain = None;
        let brain = self.cohost_brain();
        brain.restore_history(history);
        brain.restore_variation_state(variation);
    }
    fn cohost_ensure_hud(&mut self) {
        // Head style = the AI is the show: full-screen portrait host
        // stage. Ring style = small corner overlay. Switching style
        // resizes the HUD source to match.
        let head = self.profile.cohost_style != "ring";
        let (tx, ty, tw, th) = if head {
            (0.0, 0.0, 1.0, 1.0)
        } else {
            (0.68, 0.03, 0.29, 0.34)
        };
        let mut resized = false;
        for src in self.active_scene_mut().sources.iter_mut() {
            if src.kind == SourceKind::AiCohost {
                let wrong = if head {
                    src.w < 0.9 || src.h < 0.9
                } else {
                    src.w > 0.6 && src.h > 0.6
                };
                if wrong {
                    src.x = tx;
                    src.y = ty;
                    src.w = tw;
                    src.h = th;
                    resized = true;
                }
            }
        }
        if resized && head {
            self.notice = Some(
                self.tr2(
                    "AI host stage is full-screen now: your ai-host-manusia.html head is the show, you stay behind the screen.",
                    "Panggung AI host sekarang full-screen: kepala dari file ai-host-manusia.html kamu yang tampil, kamu di balik layar saja.",
                )
                .into(),
            );
        }
        let exists = self
            .active_scene()
            .sources
            .iter()
            .any(|s| s.kind == SourceKind::AiCohost);
        if !exists {
            let mut src = self.profile.new_source(SourceKind::AiCohost);
            src.name = format!("{} HUD", self.cohost_display_name());
            src.x = tx;
            src.y = ty;
            src.w = tw;
            src.h = th;
            let id = src.id;
            self.active_scene_mut().sources.push(src);
            self.selected_source = Some(id);
        }
        self.cohost_sync_hud_meta();
        self.sync_providers();
    }
    /// Push colour/style/reader state into the shared
    /// HUD state the compositor reads, preserving caption/speech.
    fn cohost_sync_hud_meta(&self) {
        let mut hud = cohost::hud();
        // CRITICAL (1.0.32): hud.enabled drives the stage accessories
        // (HUD rings, collar, gift menu, idle narration strip). It
        // used to be set only inside cohost_speak, so when the
        // opening greeting failed (Gemini busy/no key) the real app
        // showed a bare head with an empty bottom half while the
        // server render (enabled:true) looked complete. The stage
        // must be complete whenever AI Co-host is ON, speaking or not.
        hud.enabled = self.profile.cohost_enabled;
        hud.persona = self.profile.cohost_persona.clone();
        hud.guru_visual = self.profile.cohost_guru_visual.clone();
        hud.color = self.profile.cohost_color.clone();
        hud.style = self.profile.cohost_style.clone();
        hud.name = self.cohost_display_name();
        hud.gift_goal_current = self.cohost_gift_coins;
        hud.gift_goal_target = self.profile.cohost_gift_goal;
        // Head-browser status: her file's frame arriving = empty;
        // otherwise the exact reason, shown on stage + panel.
        hud.head_status = {
            let head_src = self
                .profile
                .scenes
                .iter()
                .flat_map(|sc| sc.sources.iter())
                .find(|x| x.kind == SourceKind::AiCohost);
            match head_src.and_then(|x| self.providers.state(x.id)) {
                Some(state) => {
                    let st = state.lock().unwrap();
                    if st.frame.is_some() {
                        String::new()
                    } else if let Some(e) = &st.error {
                        e.clone()
                    } else if let Some(status) = &st.status {
                        status.clone()
                    } else {
                        self.tr2(
                            "Starting the head browser (Edge)…",
                            "Menyalakan browser kepala (Edge)…",
                        )
                        .into()
                    }
                }
                None => self
                    .tr2(
                        "Head browser not started yet.",
                        "Browser kepala belum jalan.",
                    )
                    .into(),
            }
        };
        hud.reader_live = self.cohost_reader_rx.is_some()
            && self
                .cohost_reader_status
                .lock()
                .map(|s| s.contains("terhubung"))
                .unwrap_or(false);
        cohost::set_hud(hud);
    }
    /// Enqueue tracked speech; its real Started/Finished/Failed
    /// events (polled in cohost_tick) drive card + subtitle.
    fn cohost_tts_speak(&mut self, text: &str, role: cohost::TtsRole) -> u64 {
        if self.tts.is_none() {
            self.tts = Some(extras::TtsQueue::start(self.audio_state.clone()));
        }
        let Some(tts) = &self.tts else { return 0 };
        *tts.volume.lock().unwrap() = self.profile.cohost_volume;
        *tts.voice.lock().unwrap() = self.profile.cohost_voice.clone();
        let id = tts.speak(text);
        if id != 0 {
            self.cohost_tts_pending.insert(id, (role, Instant::now()));
        }
        id
    }

    /// Apply real TTS lifecycle events to the Pak Guru card and
    /// subtitle (1.0.45). This is the ONLY path that flips the
    /// question card to the answer or lets it leave: question
    /// audio finished -> flip; answer audio finished -> brief
    /// hold -> next comment. Failure keeps the card readable.
    fn cohost_poll_tts(&mut self) {
        let mut events = match &self.tts {
            Some(tts) => tts.poll_events(),
            None => Vec::new(),
        };
        // Watchdog: an utterance with no event for 120 s is
        // treated as failed so the queue can never wedge forever.
        let stale: Vec<u64> = self
            .cohost_tts_pending
            .iter()
            .filter(|(_, (_, since))| since.elapsed() > Duration::from_secs(120))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            events.push(extras::TtsEvent::Failed {
                id,
                error: "suara tidak ada kabar 120 detik".into(),
            });
        }
        for event in events {
            let now = Instant::now();
            match event {
                extras::TtsEvent::Started { id, duration } => {
                    let Some((role, _)) = self.cohost_tts_pending.get(&id).cloned()
                    else {
                        continue;
                    };
                    let mut hud = cohost::hud();
                    hud.speak_started = Some(now);
                    hud.speak_dur = duration;
                    hud.speaking_until = Some(now + duration);
                    match &role {
                        cohost::TtsRole::Question { display, .. } => {
                            hud.subtitle_begin(id, display, now, duration);
                        }
                        cohost::TtsRole::Answer { generation, display } => {
                            hud.board_answer_started(*generation);
                            hud.subtitle_begin(id, display, now, duration);
                        }
                        cohost::TtsRole::Subtitle { display } => {
                            hud.subtitle_begin(id, display, now, duration);
                        }
                        cohost::TtsRole::Plain => {}
                    }
                    cohost::set_hud(hud);
                    if now + duration > self.cohost_speaking_until {
                        self.cohost_speaking_until = now + duration;
                    }
                }
                extras::TtsEvent::Finished { id } => {
                    let Some((role, _)) = self.cohost_tts_pending.remove(&id)
                    else {
                        continue;
                    };
                    let mut hud = cohost::hud();
                    hud.subtitle_finish(id, now);
                    match &role {
                        cohost::TtsRole::Question { generation, .. } => {
                            hud.board_question_finished(*generation, now);
                        }
                        cohost::TtsRole::Answer { generation, .. } => {
                            hud.board_answer_finished(*generation, now);
                            self.cohost_speaking_until = now + cohost::BOARD_HOLD;
                        }
                        cohost::TtsRole::Subtitle { .. } => {
                            self.cohost_speaking_until = now + cohost::SUBTITLE_HOLD;
                        }
                        cohost::TtsRole::Plain => {
                            self.cohost_speaking_until = now;
                        }
                    }
                    hud.speaking_until = Some(self.cohost_speaking_until);
                    cohost::set_hud(hud);
                }
                extras::TtsEvent::Failed { id, error: _ } => {
                    let Some((role, _)) = self.cohost_tts_pending.remove(&id)
                    else {
                        continue;
                    };
                    let mut hud = cohost::hud();
                    hud.subtitle_fail(id);
                    match &role {
                        cohost::TtsRole::Question { generation, .. } => {
                            // Card stays up; flip when answer lands.
                            hud.board_question_failed(*generation, now);
                        }
                        cohost::TtsRole::Answer { generation, .. } => {
                            hud.board_answer_failed(*generation, now);
                            self.cohost_speaking_until =
                                now + cohost::BOARD_FAILED_HOLD;
                        }
                        cohost::TtsRole::Subtitle { .. }
                        | cohost::TtsRole::Plain => {
                            self.cohost_speaking_until = now;
                        }
                    }
                    hud.speaking_until = Some(self.cohost_speaking_until);
                    cohost::set_hud(hud);
                }
            }
        }
    }

    fn cohost_speak(&mut self, ev: &cohost::Event, reply: String) {
        // Narration-box flow: Adi AI reads the viewer's comment/gift
        // aloud first (box shows it), then speaks the answer (box
        // swaps to the answer). Idle/opening = answer only.
        self.cohost_ensure_hud();
        let read_text = match ev.priority {
            cohost::Priority::Comment => ev.text.trim().to_string(),
            cohost::Priority::Gift => {
                let g = if ev.gift_name.trim().is_empty() { "gift" } else { ev.gift_name.trim() };
                format!("{} kirim {g}", cohost::safe_name(&ev.user))
            }
            _ => String::new(),
        };
        let guru = self.profile.cohost_persona == "guru";
        let guru_question = guru
            && ev.priority == cohost::Priority::Comment
            && cohost::classify_comment(&ev.text).is_question();
        // Pak Guru question (1.0.45): question and answer are two
        // separate tracked utterances, so the card flip is bound
        // to the question audio really finishing. Other speech
        // keeps the single-utterance narration flow.
        let spoken = if guru_question || ev.preread || read_text.is_empty() {
            reply.clone()
        } else if ev.priority == cohost::Priority::Gift {
            format!("{read_text}. {reply}")
        } else {
            format!("Komentar dari {}: {read_text}. {reply}", cohost::safe_name(&ev.user))
        };
        let read_frac = if read_text.is_empty() {
            0.0
        } else {
            (spoken.len() - reply.len()) as f32 / spoken.len().max(1) as f32
        };
        // Estimate only as a fallback gate; real Started/Finished
        // events and the pending set govern the card (1.0.45).
        let dur = if guru_question && !ev.preread {
            cohost::speak_duration(&read_text) + cohost::speak_duration(&reply)
        } else {
            cohost::speak_duration(&spoken)
        };
        let prev = cohost::hud();
        cohost::set_hud(cohost::HudState {
            enabled: true,
            name: self.cohost_display_name(),
            caption: reply.clone(),
            viewer: cohost::safe_name(&ev.user),
            speaking_until: Some(Instant::now() + dur),
            gift_until: if ev.priority == cohost::Priority::Gift {
                Some(Instant::now() + Duration::from_secs(6))
            } else {
                prev.gift_until
            },
            brain: self.cohost_brain_label.clone(),
            question_user: if ev.user.trim().is_empty() {
                String::new()
            } else {
                cohost::safe_name(&ev.user)
            },
            question_text: if ev.priority == cohost::Priority::Gift {
                let gift = if ev.gift_name.trim().is_empty() {
                    "gift".to_string()
                } else {
                    ev.gift_name.trim().to_string()
                };
                format!("Sent {gift}")
            } else if ev.priority == cohost::Priority::Comment {
                ev.text.clone()
            } else {
                String::new()
            },
            gift_name: if ev.priority == cohost::Priority::Gift {
                ev.gift_name.clone()
            } else {
                String::new()
            },
            color: self.profile.cohost_color.clone(),
            style: self.profile.cohost_style.clone(),
            speak_started: Some(Instant::now()),
            speak_dur: dur,
            reader_live: prev.reader_live,
            question_avatar: ev.avatar_url.clone(),
            read_text,
            read_frac,
            gift_effect: if ev.priority == cohost::Priority::Gift {
                cohost::gift_effect_for(&ev.gift_name, ev.gift_coins).to_string()
            } else {
                prev.gift_effect.clone()
            },
            gift_goal_current: self.cohost_gift_coins,
            gift_goal_target: self.profile.cohost_gift_goal,
            persona: self.profile.cohost_persona.clone(),
            guru_visual: self.profile.cohost_guru_visual.clone(),
            // Her Guru scene's own reaction keys (REAKSI in her
            // file): join q, comment t, gifts 1..6 by effect.
            reaction: match ev.priority {
                cohost::Priority::Gift => match cohost::gift_effect_for(&ev.gift_name, ev.gift_coins) {
                    "crown" => "6",
                    "plasma" => "4",
                    "donut" => "5",
                    "heart" => "2",
                    _ => "1",
                }
                .to_string(),
                // Her REAKSI keys are q/w/e/r/1..6; there is
                // no "t" pose, and mulaiAksi('t') threw in
                // the bridge on every comment (1.0.53).
                cohost::Priority::Comment => String::new(),
                cohost::Priority::NewViewer => "q".to_string(),
                _ => String::new(),
            },
            speak_seq: prev.speak_seq + 1,
            // Card state is owned by the audio-bound transitions
            // below (1.0.45); carry the previous card through
            // this HUD rebuild so a preread question never blinks.
            board_text: prev.board_text.clone(),
            board_question: prev.board_question.clone(),
            board_question_since: prev.board_question_since,
            board_generation: prev.board_generation,
            board_phase: prev.board_phase,
            board_question_done: prev.board_question_done,
            board_flip_at: prev.board_flip_at,
            board_hold_until: prev.board_hold_until,
            subtitle_tts: prev.subtitle_tts,
            subtitle_source: prev.subtitle_source.clone(),
            subtitle_started: prev.subtitle_started,
            subtitle_dur: prev.subtitle_dur,
            subtitle_hold_until: prev.subtitle_hold_until,
            head_status: prev.head_status.clone(),
        });
        let now = Instant::now();
        if guru_question {
            let generation = if ev.board_gen != 0 {
                ev.board_gen
            } else {
                self.cohost_board_gen += 1;
                self.cohost_board_gen
            };
            if ev.board_gen == 0 {
                let mut hud = cohost::hud();
                hud.board_begin_question(generation, &ev.text, now);
                cohost::set_hud(hud);
            }
            if self.profile.cohost_muted {
                // No audio to bind to: estimate flip/hold only.
                let mut hud = cohost::hud();
                hud.board_muted_answer(generation, &reply, now);
                cohost::set_hud(hud);
            } else {
                if !ev.preread {
                    let q = ev.text.trim();
                    let end = if q.ends_with(['?', '!', '.']) { "" } else { "." };
                    let phrase = format!(
                        "Komentar dari {}: {q}{end}",
                        cohost::safe_name(&ev.user)
                    );
                    self.cohost_tts_speak(
                        &phrase,
                        cohost::TtsRole::Question {
                            generation,
                            display: q.to_string(),
                        },
                    );
                }
                self.cohost_tts_speak(
                    &reply,
                    cohost::TtsRole::Answer {
                        generation,
                        display: reply.clone(),
                    },
                );
                let mut hud = cohost::hud();
                hud.board_set_answer(generation, &reply, now);
                cohost::set_hud(hud);
            }
        } else {
            // Chatter/greeting/gift/idle: no question card, and a
            // fresh generation makes late card events no-ops.
            self.cohost_board_gen += 1;
            let generation = self.cohost_board_gen;
            let mut hud = cohost::hud();
            hud.board_clear(generation);
            cohost::set_hud(hud);
            if !self.profile.cohost_muted {
                let role = if guru {
                    cohost::TtsRole::Subtitle { display: spoken.clone() }
                } else {
                    cohost::TtsRole::Plain
                };
                self.cohost_tts_speak(&spoken, role);
            }
        }
        self.cohost_last_speak = Instant::now();
        self.cohost_speaking_until = Instant::now() + dur + cohost::BOARD_HOLD;
        self.cohost_status = format!("{}: {reply}", self.cohost_display_name());
    }
    fn cohost_start_reader(&mut self) {
        if self.cohost_reader_rx.is_some() {
            return;
        }
        let username = self
            .session
            .as_ref()
            .map(|s| s.username.clone())
            .unwrap_or_default();
        if username.trim().is_empty() {
            self.cohost_status = self
                .tr2(
                    "Adi AI on (template brain). Sign in first so Adi AI can read your LIVE comments; manual test below works now.",
                    "Adi AI nyala (otak template). Masuk dulu supaya Adi AI bisa baca komentar LIVE kamu; tes manual di bawah langsung jalan.",
                )
                .into();
            return;
        }
        let url = format!("https://www.tiktok.com/@{}/live", username.trim_start_matches('@'));
        match browser_login::open_isolated_window(&url) {
            Ok(_) => {
                self.cohost_status = self
                    .tr2(
                        "Adi AI on. Reading comments from your LIVE page in the isolated window.",
                        "Adi AI nyala. Membaca komentar dari halaman LIVE kamu di jendela terisolasi.",
                    )
                    .into();
            }
            Err(e) => {
                self.cohost_status = format!("Adi AI nyala (template). Jendela LIVE gagal dibuka: {e}");
                return;
            }
        }
        let (tx, rx) = mpsc::channel::<cohost::Event>();
        let stop = Arc::new(AtomicBool::new(false));
        self.cohost_reader_stop = stop.clone();
        self.cohost_reader_rx = Some(rx);
        let reader_status = self.cohost_reader_status.clone();
        let url = url.clone();
        let own_username = username.clone();
        *reader_status.lock().unwrap() =
            "Pembaca komentar: membuka halaman LIVE di jendela terisolasi...".into();
        std::thread::spawn(move || {
            // 1.0.46: DOM polls return the same visible rows every
            // 3 s; send each comment once, not forever.
            let mut seen: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut foreign_polls: u32 = 0;
            while !stop.load(Ordering::Relaxed) {
                match browser_login::isolated_evaluate(cohost::DOM_JS) {
                    Ok(v) => {
                        if let Some(text) = v.as_str() {
                            let (events, stage) =
                                cohost::parse_dom_payload_for(text, &own_username);
                            *reader_status.lock().unwrap() =
                                format!("Pembaca komentar: {stage}.");
                            if stage.contains("room lain diabaikan") {
                                // Redirected to a recommended LIVE:
                                // navigate back to our own page so
                                // it lands when our LIVE appears.
                                foreign_polls += 1;
                                if foreign_polls % 4 == 0 {
                                    let _ = browser_login::open_isolated_window(&url);
                                }
                            } else {
                                foreign_polls = 0;
                            }
                            if seen.len() > 2000 {
                                seen.clear();
                            }
                            for ev in events {
                                let key = format!("{}|{}", ev.user, ev.text);
                                if seen.insert(key) {
                                    let _ = tx.send(ev);
                                }
                            }
                        } else {
                            *reader_status.lock().unwrap() =
                                "Pembaca komentar: CDP terhubung, hasil DOM kosong.".into();
                        }
                    }
                    Err(_e) => {
                        // LIVE page/window not open yet is normal
                        // before going LIVE: calm waiting status,
                        // keep retrying, reopen window occasionally.
                        *reader_status.lock().unwrap() =
                            "Pembaca komentar: menunggu halaman LIVE terbuka… (otomatis jalan saat LIVE)".into();
                        static RETRIES: std::sync::atomic::AtomicUsize =
                            std::sync::atomic::AtomicUsize::new(0);
                        if RETRIES.fetch_add(1, Ordering::Relaxed) % 10 == 9 {
                            let _ = browser_login::open_isolated_window(&url);
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        });
    }
    /// 1.0.46 clean stop: reader off, queue/pending/Gemini/TTS
    /// dropped, card cleared. Pak Guru goes silent now, not
    /// after draining everything another room sent.
    fn cohost_stop_clean(&mut self) {
        cohost::gemini_generation_invalidate();
        self.cohost_gemini_rx = None;
        self.cohost_gemini_event = None;
        self.cohost_reader_stop.store(true, Ordering::Relaxed);
        self.cohost_reader_rx = None;
        self.cohost_queue.clear();
        self.cohost_pending = None;
        self.cohost_tts_pending.clear();
        if let Some(tts) = &self.tts {
            tts.cancel();
        }
        self.cohost_speaking_until = Instant::now();
        self.cohost_board_gen += 1;
        let mut hud = cohost::hud();
        hud.question_user.clear();
        hud.question_text.clear();
        hud.caption.clear();
        hud.viewer.clear();
        hud.read_text.clear();
        hud.board_clear(self.cohost_board_gen);
        hud.subtitle_source.clear();
        hud.subtitle_tts = 0;
        hud.subtitle_started = None;
        hud.subtitle_hold_until = None;
        hud.board_flip_at = None;
        hud.board_hold_until = None;
        hud.speaking_until = None;
        hud.speak_started = None;
        cohost::set_hud(hud);
    }
    fn cohost_set_enabled(&mut self, on: bool) {
        self.profile.cohost_enabled = on;
        if on {
            self.cohost_ensure_hud();
            self.cohost_refresh_brain();
            self.cohost_brain_label = if cohost::load_gemini_key().is_some() {
                "Gemini".into()
            } else {
                "Template".into()
            };
            if self.engine.stats.lock().unwrap().streaming || self.external_live {
                self.cohost_start_reader();
            }
            // The AI opens the show by itself.
            let greet = cohost::Event::new("", "__opening__", cohost::Priority::Idle);
            self.cohost_queue.push(greet, "");
            self.cohost_last_event = Instant::now();
        } else {
            self.cohost_stop_clean();
            cohost::set_hud(cohost::HudState {
                enabled: false,
                name: self.cohost_display_name(),
                color: self.profile.cohost_color.clone(),
                style: self.profile.cohost_style.clone(),
                ..Default::default()
            });
            self.cohost_status = self.tr2("Adi AI off.", "Adi AI mati.").into();
            self.sync_providers();
        }
    }
    fn cohost_tick(&mut self) {
        // Real speech events first: they flip/hold the Pak Guru
        // card and free the queue exactly when audio ends.
        self.cohost_poll_tts();
        // 1.0.50: a card whose next event was lost clears to
        // idle so the Pak Guru camera returns to the opening
        // framing instead of sticking on the student.
        {
            let mut hud = cohost::hud();
            if hud.board_expire_stale(Instant::now()) {
                cohost::set_hud(hud);
            }
        }
        if !self.profile.cohost_enabled {
            return;
        }
        // 1.0.46 own-room only: external comments (DOM reader +
        // Live Feed) are accepted only while WE are streaming.
        // Before our LIVE appears / after Stop, anything arriving
        // is another room's and is discarded, never spoken.
        let streaming_now =
            self.engine.stats.lock().unwrap().streaming || self.external_live;
        // DOM comment reader is Adi AI's main chat path (the signed
        // im/fetch feed may be refused): auto-connect/retry while
        // Adi AI is on and signed in, e.g. right after Start Streaming.
        if streaming_now
            && self.cohost_reader_rx.is_none()
            && self.session.as_ref().map(|s| s.is_logged_in()).unwrap_or(false)
            && self.cohost_reader_last_try.elapsed() > Duration::from_secs(15)
        {
            self.cohost_reader_last_try = Instant::now();
            self.cohost_start_reader();
        }
        // LiveFeed events (Euler-signed webcast: chat/gift/like/
        // share/follow/join) feed Adi AI directly; DOM reader is
        // the backup path. Likes aggregate into one thanks.
        {
            let events: Vec<platform::LiveEvent> = {
                let st = self.live.state.lock().unwrap();
                st.events
                    .iter()
                    .filter(|e| e.seq > self.cohost_feed_seq && !e.history)
                    .cloned()
                    .collect()
            };
            for e in events {
                self.cohost_feed_seq = self.cohost_feed_seq.max(e.seq);
                if !streaming_now {
                    continue;
                }
                let banned = self.profile.cohost_banned.clone();
                match e.kind.as_str() {
                    "chat" => {
                        if self.cohost_queue.push(
                            cohost::Event {
                                avatar_url: e.avatar_url.clone(),
                                ..cohost::Event::new(&e.user, &e.text, cohost::Priority::Comment)
                            },
                            &banned,
                        ) {
                            self.cohost_last_event = Instant::now();
                        }
                    }
                    "gift" => {
                        self.cohost_gift_coins += e.goal_coins();
                        if self.cohost_queue.push(
                            cohost::Event {
                                gift_name: e.gift_name.clone(),
                                avatar_url: e.avatar_url.clone(),
                                gift_coins: e.diamond_count,
                                ..cohost::Event::new(&e.user, &e.text, cohost::Priority::Gift)
                            },
                            &banned,
                        ) {
                            self.cohost_last_event = Instant::now();
                        }
                    }
                    "share" | "follow" => {
                        if self.cohost_last_social_thanks.elapsed() > Duration::from_secs(20) {
                            self.cohost_last_social_thanks = Instant::now();
                            self.cohost_queue.push(
                                cohost::Event { gift_name: e.kind.clone(), avatar_url: e.avatar_url.clone(), ..cohost::Event::new(&e.user, "", cohost::Priority::Social) },
                                &banned,
                            );
                            self.cohost_last_event = Instant::now();
                        }
                    }
                    "like" => {
                        let n: u64 = e.text.parse().unwrap_or(1);
                        if self.cohost_like_burst == 0 {
                            self.cohost_like_since = Instant::now();
                        }
                        self.cohost_like_burst += n;
                        self.cohost_like_user = e.user.clone();
                    }
                    "join" => {
                        self.cohost_queue.push(
                            cohost::Event { avatar_url: e.avatar_url.clone(), ..cohost::Event::new(&e.user, "", cohost::Priority::NewViewer) },
                            &banned,
                        );
                    }
                    _ => {}
                }
            }
            // Flush aggregated likes: one thanks per burst / 30 s.
            if self.cohost_like_burst >= 15
                || (self.cohost_like_burst > 0
                    && self.cohost_like_since.elapsed() > Duration::from_secs(30))
            {
                if self.cohost_last_social_thanks.elapsed() > Duration::from_secs(20) {
                    self.cohost_last_social_thanks = Instant::now();
                    let user = std::mem::take(&mut self.cohost_like_user);
                    self.cohost_queue.push(
                        cohost::Event { gift_name: "like".into(), ..cohost::Event::new(&user, "", cohost::Priority::Social) },
                        "",
                    );
                    self.cohost_last_event = Instant::now();
                }
                self.cohost_like_burst = 0;
            }
        }
        let mut incoming: Vec<cohost::Event> = Vec::new();
        if let Some(rx) = &self.cohost_reader_rx {
            while let Ok(ev) = rx.try_recv() {
                incoming.push(ev);
            }
        }
        for ev in incoming {
            if !streaming_now {
                continue;
            }
            if ev.priority == cohost::Priority::Comment {
            }
            let banned = self.profile.cohost_banned.clone();
            if self.cohost_queue.push(ev, &banned) {
                self.cohost_last_event = Instant::now();
            }
        }
        self.cohost_sync_hud_meta();
        // Gemini async result (fallback to template on any failure).
        if let Some(rx) = &self.cohost_gemini_rx {
            if let Ok((gen, result)) = rx.try_recv() {
                self.cohost_gemini_rx = None;
                if !cohost::gemini_generation_is_current(gen) {
                    self.cohost_gemini_event = None;
                } else
                if let Some(ev) = self.cohost_gemini_event.take() {
                    match result {
                        Ok((reply, masked, n, total))
                            if !cohost::contains_bad(&reply, &self.profile.cohost_banned) =>
                        {
                            self.cohost_brain_label = "Gemini".into();
                            self.cohost_gemini_answers += 1;
                            // Local bank collects Gemini's own
                            // greeting phrasing (names blanked) so
                            // variation keeps growing over time.
                            self.cohost_brain().learn_from_gemini(&ev, &reply);
                            self.cohost_brain_detail = format!(
                                "Jawaban terakhir dari Gemini, key {n}/{total} ({masked}). Total {} jawaban Gemini sesi ini.",
                                self.cohost_gemini_answers
                            );
                            self.deliver_cohost_reply(ev, reply);
                        }
                        Ok(_) => {
                            // A question that was read aloud must
                            // still be answered (1.0.44).
                            if ev.priority == cohost::Priority::Comment
                                && cohost::classify_comment(&ev.text).is_question()
                            {
                                self.cohost_brain_detail =
                                    "Jawaban Gemini kena kata terlarang; pertanyaan tetap dijawab cadangan lokal.".into();
                                if let Some(reply) = self.cohost_brain().reply(&ev) {
                                    self.deliver_cohost_reply(ev, reply);
                                }
                            } else {
                                self.cohost_brain_detail =
                                    "Jawaban Gemini kena kata terlarang, Adi AI diam (template mati).".into();
                            }
                        }
                        Err(e) => {
                            // Local/template brain is OFF by default
                            // when a key exists: never answer from
                            // template silently. Only learned Gemini
                            // phrases may repeat, clearly labelled,
                            // unless she enabled template fallback.
                            if self.profile.cohost_template_fallback {
                                self.cohost_brain_label = "Template".into();
                                self.cohost_brain_detail = format!(
                                    "Semua key Gemini gagal ({e}); template cadangan yang kamu nyalakan menjawab."
                                );
                                if let Some(reply) = self.cohost_brain().reply(&ev) {
                                    self.deliver_cohost_reply(ev, reply);
                                }
                            } else if ev.priority == cohost::Priority::Comment
                                && cohost::classify_comment(&ev.text).is_question()
                            {
                                // Read aloud = must be answered.
                                // Gemini down never leaves a Pak
                                // Guru question hanging (1.0.44);
                                // panel labels the fallback honestly.
                                self.cohost_brain_label = "Cadangan lokal".into();
                                self.cohost_brain_detail = format!(
                                    "Semua key Gemini gagal ({e}); pertanyaan tetap dijawab cadangan lokal, bukan dibiarkan menggantung."
                                );
                                if let Some(reply) = self.cohost_brain().reply(&ev) {
                                    self.deliver_cohost_reply(ev, reply);
                                }
                            } else if let Some(reply) = self.cohost_brain().learned_reply(&ev) {
                                self.cohost_brain_detail = format!(
                                    "Semua key Gemini gagal ({e}); memakai sapaan Gemini sebelumnya yang belum baru diucapkan (ingatan), bukan template."
                                );
                                self.deliver_cohost_reply(ev, reply);
                            } else {
                                self.cohost_brain_detail = format!(
                                    "Semua key Gemini gagal ({e}); Adi AI diam, template lokal mati."
                                );
                                self.cohost_status = self.cohost_brain_detail.clone();
                            }
                        }
                    }
                }
            }
        }
        let now = Instant::now();
        if now < self.cohost_speaking_until
            || !self.cohost_tts_pending.is_empty()
            || self.cohost_pending.is_some()
            || self.cohost_gemini_rx.is_some()
        {
            return;
        }
        // Latency (1.0.32): real comments/gifts never wait out the
        // cooldown; it only paces social greetings.
        let urgent = self.cohost_queue.peek_priority()
            .map(|p| p >= cohost::Priority::Comment)
            .unwrap_or(false);
        if !urgent
            && now.duration_since(self.cohost_last_speak)
                < Duration::from_secs(self.profile.cohost_cooldown_secs.max(1) as u64)
        {
            return;
        }
        // No idle talk (Ximena 02:55): quiet = silent + LISTENING.
        // Adi AI only speaks for join/comment/gift/follow/share/
        // like and the LIVE opening greeting.
        let Some(ev) = self.cohost_queue.pop() else {
            return;
        };
        if ev.priority == cohost::Priority::Comment
            && cohost::classify_comment(&ev.text) == cohost::CommentKind::Spam
        {
            return; // spam ignored: no preread, no Gemini, no reply
        }
        if ev.priority == cohost::Priority::Idle && ev.text != "__opening__" {
            return; // never monologue into an empty room
        }
        // Gemini for real comments/gifts, rotating over ALL saved
        // keys (previously only the first key was ever tried, so a
        // limited/dead first key silently meant template answers).
        if !cohost::load_gemini_keys().is_empty() {
            // Latency pipeline: read the comment/gift aloud NOW
            // (TTS synth+playback) while Gemini thinks, so the
            // reply follows with no dead air.
            let mut ev = ev;
            let guru_chatter = self.profile.cohost_persona == "guru"
                && ev.priority == cohost::Priority::Comment
                && !cohost::classify_comment(&ev.text).is_question();
            if !self.profile.cohost_muted
                && !guru_chatter
                && matches!(ev.priority, cohost::Priority::Comment | cohost::Priority::Gift)
            {
                let phrase = self.cohost_brain().preread_phrase(&ev);
                let guru_question = self.profile.cohost_persona == "guru"
                    && ev.priority == cohost::Priority::Comment
                    && cohost::classify_comment(&ev.text).is_question();
                let role = if guru_question {
                    self.cohost_board_gen += 1;
                    ev.board_gen = self.cohost_board_gen;
                    cohost::TtsRole::Question {
                        generation: ev.board_gen,
                        display: ev.text.trim().to_string(),
                    }
                } else if self.profile.cohost_persona == "guru" {
                    cohost::TtsRole::Subtitle { display: phrase.clone() }
                } else {
                    cohost::TtsRole::Plain
                };
                self.cohost_tts_speak(&phrase, role);
                ev.preread = true;
                self.cohost_last_speak = Instant::now();
                self.cohost_speaking_until =
                    Instant::now() + cohost::speak_duration(&phrase);
                // Card shows the full question from the moment it
                // is read aloud, through Gemini thinking, until
                // the question audio really finishes and the
                // answer flips it (1.0.45: no expiry timer).
                if guru_question {
                    let mut hud = cohost::hud();
                    hud.enabled = true;
                    hud.persona = self.profile.cohost_persona.clone();
                    hud.question_user = cohost::safe_name(&ev.user);
                    hud.question_text = ev.text.clone();
                    hud.board_begin_question(ev.board_gen, &ev.text, Instant::now());
                    hud.speaking_until =
                        Some(Instant::now() + cohost::speak_duration(&phrase));
                    cohost::set_hud(hud);
                }
            }
            let prompt = self.cohost_brain().gemini_prompt(&ev);
            let (_, max_chars, max_tokens) = self.cohost_brain().budget_for(&ev);
            let (tx, rx) = mpsc::channel();
            let gen = cohost::gemini_generation_next();
            self.cohost_gemini_rx = Some(rx);
            self.cohost_gemini_event = Some(ev);
            std::thread::spawn(move || {
                let _ = tx.send((gen, cohost::gemini_reply_rotating_budget(
                    &prompt, max_tokens, max_chars,
                )));
            });
            return;
        }
        self.cohost_brain_label = "Template".into();
        if ev.priority >= cohost::Priority::Comment {
            // No key saved: template is the only brain, labelled.
            self.cohost_brain_detail =
                "Belum ada API key Gemini, jawaban dari template.".into();
        }
        if let Some(reply) = self.cohost_brain().reply(&ev) {
            self.deliver_cohost_reply(ev, reply);
        }
    }
    fn deliver_cohost_reply(&mut self, ev: cohost::Event, reply: String) {
        let reply = cohost::speak_polish(&reply);
        // Bounded context for the next Gemini request.
        self.cohost_brain().remember(&ev, &reply);
        if self.profile.cohost_approve {
            self.cohost_pending = Some((ev, reply));
        } else {
            self.cohost_speak(&ev, reply);
        }
    }
    fn cohost_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("AI Co-host — Adi AI", "AI Co-host — Adi AI"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(460.0)
            .min_width(340.0)
            .max_width(560.0)
            .default_height(700.0)
            .default_pos(egui::pos2(24.0, 64.0))
            .constrain(true)
            .show(ctx, |ui| {
              egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_min_width(320.0);
                ui.label(self.tr2(
                    "Free, no API key needed. The AI is the show: full-screen wireframe head, it greets viewers and answers comments/gifts/follows - silent while nobody interacts, you stay behind the screen. Voice goes into your LIVE mix.",
                    "Gratis, tanpa API key. AI yang jadi tontonan: kepala wireframe full-screen, dia menyapa dan membalas komentar/gift/follow - diam saat tidak ada interaksi, kamu di balik layar saja. Suara masuk mix LIVE.",
                ));
                ui.add_space(6.0);
                let on = self.profile.cohost_enabled;
                let btn = egui::Button::new(
                    egui::RichText::new(if on {
                        self.tr2("Turn Adi AI OFF", "Matikan Adi AI")
                    } else {
                        self.tr2("Turn Adi AI ON", "Nyalakan Adi AI")
                    })
                    .color(egui::Color32::WHITE)
                    .strong(),
                )
                .fill(if on { RED } else { BLUE })
                .min_size(egui::vec2(ui.available_width(), 36.0));
                if ui.add(btn).clicked() {
                    self.cohost_set_enabled(!on);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{}: {}",
                        self.tr2("Brain", "Otak"),
                        self.cohost_brain_label
                    ));
                    let lbl_mute = self.tr2("Mute voice", "Bisukan suara");
                    ui.checkbox(&mut self.profile.cohost_muted, lbl_mute);
                    let lbl_appr = self.tr2("Approve first", "Setujui dulu");
                    ui.checkbox(&mut self.profile.cohost_approve, lbl_appr);
                });
                ui.horizontal_wrapped(|ui| {
                    let lbl_tpl = self.tr2(
                        "Template fallback (off = Gemini only)",
                        "Cadangan template (mati = Gemini saja)",
                    );
                    ui.checkbox(&mut self.profile.cohost_template_fallback, lbl_tpl);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Display", "Tampilan"));
                    let head = self.profile.cohost_style != "ring";
                    if ui
                        .selectable_label(head, self.tr2("Wireframe head (full-screen host)", "Kepala wireframe (host full-screen)"))
                        .clicked()
                        && !head
                    {
                        self.profile.cohost_style = "head".into();
                        self.cohost_ensure_hud();
                    }
                    if ui
                        .selectable_label(!head, self.tr2("Small ring", "Ring kecil"))
                        .clicked()
                        && head
                    {
                        self.profile.cohost_style = "ring".into();
                        self.cohost_ensure_hud();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Head colour", "Warna kepala"));
                    for (key, en, id) in [
                        ("orange", "Orange", "Oranye"),
                        ("blue", "Blue", "Biru"),
                        ("green", "Green", "Hijau"),
                        ("purple", "Purple", "Ungu"),
                    ] {
                        let active = self.profile.cohost_color == key;
                        if ui.selectable_label(active, self.tr2(en, id)).clicked() && !active {
                            self.profile.cohost_color = key.into();
                            self.cohost_sync_hud_meta();
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Voice", "Suara"));
                    for (key, en, id) in [
                        ("ardi", "Ardi (male, natural)", "Ardi (pria, natural)"),
                        ("gadis", "Gadis (female, natural)", "Gadis (wanita, natural)"),
                    ] {
                        let active = self.profile.cohost_voice == key;
                        if ui.selectable_label(active, self.tr2(en, id)).clicked() && !active {
                            self.profile.cohost_voice = key.into();
                            if let Some(tts) = &self.tts {
                                *tts.voice.lock().unwrap() = key.into();
                            }
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(self.tr2("Test voice", "Tes suara"))
                        .clicked()
                    {
                        if self.tts.is_none() {
                            self.tts = Some(extras::TtsQueue::start(self.audio_state.clone()));
                        }
                        if let Some(tts) = &self.tts {
                            *tts.volume.lock().unwrap() = self.profile.cohost_volume;
                            *tts.voice.lock().unwrap() = self.profile.cohost_voice.clone();
                            tts.speak("Halo, aku Adi AI. Suaraku harusnya terdengar sekarang.");
                        }
                    }
                    let lbl_vol = self.tr2("Adi AI volume", "Volume Adi AI");
                    ui.add(
                        egui::Slider::new(&mut self.profile.cohost_volume, 0.0..=1.5)
                            .text(lbl_vol),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Gift goal (coins, 0 = hide)", "Target gift goal (koin, 0 = sembunyikan)"));
                    ui.add(egui::DragValue::new(&mut self.profile.cohost_gift_goal).range(0..=1_000_000));
                });
                if let Some(tts) = &self.tts {
                    ui.label(
                        egui::RichText::new(tts.status())
                            .color(DIM)
                            .size(11.5),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(self.tr2(
                            "Voice: press Test voice - Adi AI speaks on your speaker and into the LIVE mix.",
                            "Suara: tekan Tes suara - Adi AI bicara di speaker kamu dan masuk mix LIVE.",
                        ))
                        .color(DIM)
                        .size(11.5),
                    );
                }
                if !self.cohost_status.is_empty() {
                    ui.label(egui::RichText::new(&self.cohost_status).color(DIM).size(11.5));
                }
                ui.label(
                    egui::RichText::new(format!(
                        "Antrean bicara: {} (gift > komentar > follow/share > join/like; join/like digabung, yang basi dibuang)",
                        self.cohost_queue.len()
                    ))
                    .color(DIM)
                    .size(11.5),
                );
                {
                    let hs = cohost::hud().head_status;
                    ui.label(
                        egui::RichText::new(if hs.is_empty() {
                            self.tr2(
                                "Head: your ai-host-manusia.html is on stage.",
                                "Kepala: file ai-host-manusia.html kamu yang tampil.",
                            )
                            .to_string()
                        } else {
                            format!("{}: {hs}", self.tr2("Head waiting", "Kepala menunggu"))
                        })
                        .color(DIM)
                        .size(11.5),
                    );
                }
                // Clear next steps so the HUD appearing is never a dead end.
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Next steps", "Langkah berikutnya")).strong());
                let has_capture = self.active_scene().sources.iter().any(|s| {
                    matches!(
                        s.kind,
                        SourceKind::DisplayCapture
                            | SourceKind::WindowCapture
                            | SourceKind::GameCapture
                            | SourceKind::Camera
                    )
                });
                ui.label(self.tr2(
                    "1. Try the manual test below - Adi AI should speak and the HUD caption should change.",
                    "1. Coba tes manual di bawah - Adi AI harus bersuara dan caption HUD berubah.",
                ));
                ui.horizontal_wrapped(|ui| {
                    ui.label(if self.profile.cohost_style != "ring" {
                        self.tr2("2. AI stage is full-screen; capture source optional.", "2. Panggung AI full-screen; source capture opsional.")
                    } else if has_capture {
                        self.tr2("2. Capture/game source: added.", "2. Source capture/game: sudah ada.")
                    } else {
                        self.tr2(
                            "2. Scene is still empty - add a capture/game source:",
                            "2. Scene masih kosong - tambah source capture/game:",
                        )
                    });
                    if ui
                        .button(self.tr2("Add source", "Tambah source"))
                        .clicked()
                    {
                        self.show_add_source = true;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2(
                        "3. Set title/category:",
                        "3. Atur judul/kategori:",
                    ));
                    if ui
                        .button(self.tr2("Manage Broadcast", "Atur Siaran"))
                        .clicked()
                    {
                        self.show_manage_broadcast = true;
                    }
                });
                ui.label(self.tr2(
                    "4. Press Start Streaming (red button, bottom right). Adi AI runs the show alone from there; this panel is only mute/stop.",
                    "4. Tekan Start Streaming (tombol merah kanan bawah). Adi AI jalan sendiri dari situ; panel ini cuma buat mute/stop.",
                ));
                let reader_stage = self.cohost_reader_status.lock().unwrap().clone();
                if !reader_stage.is_empty() {
                    ui.label(egui::RichText::new(reader_stage).color(DIM).size(11.5));
                }
                ui.label(
                    egui::RichText::new(if self.cohost_reader_rx.is_some() {
                        self.tr2(
                            "Comment reader: running (isolated LIVE window).",
                            "Pembaca komentar: jalan (jendela LIVE terisolasi).",
                        )
                    } else if self.session.is_none() {
                        self.tr2(
                            "Comment reader: sign in first, then turn Adi AI on.",
                            "Pembaca komentar: masuk dulu, lalu nyalakan Adi AI.",
                        )
                    } else {
                        self.tr2(
                            "Comment reader: starts when Adi AI is on and you go LIVE.",
                            "Pembaca komentar: mulai saat Adi AI nyala dan kamu LIVE.",
                        )
                    })
                    .color(DIM)
                    .size(11.5),
                );
                if let Some((ev, reply)) = self.cohost_pending.clone() {
                    ui.separator();
                    ui.label(format!("{}: {reply}", cohost::safe_name(&ev.user)));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(self.tr2("Speak it", "Bacakan")).clicked() {
                            self.cohost_pending = None;
                            self.cohost_speak(&ev, reply.clone());
                        }
                        if ui.button(self.tr2("Skip", "Lewati")).clicked() {
                            self.cohost_pending = None;
                        }
                    });
                }
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Manual test (works now, no LIVE needed)", "Tes manual (langsung jalan, tanpa LIVE)")).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Viewer", "Penonton"));
                    ui.text_edit_singleline(&mut self.cohost_test_user);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(self.tr2("Comment", "Komentar"));
                    ui.text_edit_singleline(&mut self.cohost_test_text);
                });
                if ui.button(self.tr2("Send test comment", "Kirim komentar tes")).clicked() {
                    if !self.profile.cohost_enabled {
                        self.cohost_set_enabled(true);
                    }
                    let ev = cohost::Event::new(
                        if self.cohost_test_user.trim().is_empty() { "Penonton" } else { self.cohost_test_user.trim() },
                        &self.cohost_test_text.clone(),
                        cohost::Priority::Comment,
                    );
                    let banned = self.profile.cohost_banned.clone();
                    match self.cohost_queue.push_manual(ev, &banned) {
                        Ok(()) => {
                            self.cohost_last_speak = Instant::now() - Duration::from_secs(60);
                            self.cohost_speaking_until = Instant::now();
                            self.cohost_status = self.tr2(
                                "Test comment sent - Adi AI is answering (voice + HUD caption).",
                                "Komentar tes terkirim - Adi AI menjawab (suara + caption HUD).",
                            ).into();
                        }
                        Err("empty") => {
                            self.cohost_status = self.tr2(
                                "Test comment is empty - type a comment first.",
                                "Komentar tes kosong - ketik komentar dulu.",
                            ).into();
                        }
                        Err(_) => {
                            self.cohost_status = self.tr2(
                                "Test comment contains a banned/profane word, so Adi AI skipped it.",
                                "Komentar tes mengandung kata terlarang/kasar, jadi Adi AI melewatinya.",
                            ).into();
                        }
                    }
                }
                ui.separator();
                egui::CollapsingHeader::new(self.tr2("Persona & settings", "Persona & pengaturan")).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(self.tr2("Name", "Nama"));
                        if ui.text_edit_singleline(&mut self.profile.cohost_name).changed() {
                            self.cohost_refresh_brain();
                        }
                    });
                    let current = cohost::Persona::from_str(&self.profile.cohost_persona);
                    egui::ComboBox::from_label(self.tr2("Persona", "Persona"))
                        .selected_text(current.label())
                        .show_ui(ui, |ui| {
                            for p in [
                                cohost::Persona::AdiAi,
                                cohost::Persona::Penyayang,
                                cohost::Persona::Penjilat,
                                cohost::Persona::Sarjana,
                                cohost::Persona::Peramal,
                                cohost::Persona::Guru,
                            ] {
                                if ui.selectable_label(current == p, p.label()).clicked() {
                                    self.profile.cohost_persona = p.as_str().into();
                                    // Fill the preset text only when
                                    // she has not edited it herself.
                                    if cohost::Persona::is_known_default_text(
                                        &self.profile.cohost_persona_text,
                                    ) {
                                        self.profile.cohost_persona_text =
                                            p.default_text().into();
                                    }
                                    self.cohost_refresh_brain();
                                    // Ganti persona = ganti
                                    // panggung otomatis (kepala
                                    // Adi AI <-> scene Pak Guru AI).
                                    self.cohost_sync_hud_meta();
                                    self.sync_providers();
                                }
                            }
                        });
                    // Pak Guru visual option (1.0.47): previous
                    // scene stays, Adi's newer student scene is
                    // an added choice. Only affects Guru stage.
                    if current == cohost::Persona::Guru {
                        let siswa = self.profile.cohost_guru_visual == "siswa";
                        egui::ComboBox::from_label(
                            self.tr2("Pak Guru visual", "Tampilan Pak Guru"),
                        )
                        .selected_text(if siswa {
                            self.tr2(
                                "Pak Guru + student (new)",
                                "Pak Guru + siswa (baru)",
                            )
                        } else {
                            self.tr2(
                                "Pak Guru classic (previous)",
                                "Pak Guru klasik (sebelumnya)",
                            )
                        })
                        .show_ui(ui, |ui| {
                            for (key, en, id) in [
                                ("klasik", "Pak Guru classic (previous)", "Pak Guru klasik (sebelumnya)"),
                                ("siswa", "Pak Guru + student (new)", "Pak Guru + siswa (baru)"),
                            ] {
                                if ui
                                    .selectable_label(
                                        self.profile.cohost_guru_visual == key,
                                        self.tr2(en, id),
                                    )
                                    .clicked()
                                {
                                    self.profile.cohost_guru_visual = key.into();
                                    self.cohost_sync_hud_meta();
                                    self.sync_providers();
                                }
                            }
                        });
                    }
                    ui.label(self.tr2(
                        "Persona text (how Adi AI talks; answers stay short, context = last 8 turns)",
                        "Teks persona (cara Adi AI ngobrol; jawaban tetap pendek, konteks 8 giliran terakhir)",
                    ));
                    if ui.add(
                        egui::TextEdit::multiline(&mut self.profile.cohost_persona_text)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY),
                    ).changed() {
                        self.cohost_refresh_brain();
                    }
                    if ui.button(self.tr2("Reset persona", "Reset persona")).clicked() {
                        self.profile.cohost_persona_text =
                            current.default_text().into();
                        self.cohost_refresh_brain();
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(self.tr2("LIVE topic", "Topik LIVE"));
                        if ui.text_edit_singleline(&mut self.profile.cohost_topic).changed() {
                            self.cohost_refresh_brain();
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(self.tr2("Banned words (comma)", "Kata terlarang (koma)"));
                        if ui.text_edit_singleline(&mut self.profile.cohost_banned).changed() {
                            self.cohost_refresh_brain();
                        }
                    });
                    let lbl_cd = self.tr2("Pause between replies (s)", "Jeda antar jawaban (detik)");
                    ui.add(egui::Slider::new(&mut self.profile.cohost_cooldown_secs, 2..=30).text(lbl_cd));
                    if ui.button(self.tr2("Add HUD to scene", "Pasang HUD ke scene")).clicked() {
                        self.cohost_ensure_hud();
                    }
                });
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Gemini API key (optional, free quota)", "Gemini API key (opsional, kuota gratis)")).strong());
                ui.label(egui::RichText::new(self.tr2(
                    "Adi AI works without a key. With your own free key from Google AI Studio (aistudio.google.com/apikey) replies get smarter; free quota is limited per day, and Adi AI falls back to template automatically. Key is stored DPAPI-local, never shown in full or logged.",
                    "Adi AI jalan tanpa key. Dengan key gratis milikmu dari Google AI Studio (aistudio.google.com/apikey) jawaban lebih pintar; kuota gratis terbatas per hari, dan Adi AI otomatis balik ke template. Key disimpan DPAPI lokal, tidak pernah ditampilkan utuh/di-log.",
                )).color(DIM).size(11.5));
                if !self.cohost_brain_detail.is_empty() {
                    ui.label(egui::RichText::new(&self.cohost_brain_detail).color(DIM).size(11.5));
                }
                ui.label(egui::RichText::new(format!(
                    "{}: {}",
                    self.tr2("Gemini model", "Model Gemini"),
                    {
                        let m = cohost::gemini_active_model();
                        if m.is_empty() {
                            self.tr2("(no proven reply yet)", "(belum ada jawaban terbukti)").to_string()
                        } else {
                            m
                        }
                    }
                )).color(DIM).size(11.5));
                {
                    let gs = cohost::gemini_status();
                    if !gs.is_empty() {
                        ui.label(egui::RichText::new(gs).color(DIM).size(11.5));
                    }
                }
                if let Some(rx) = &self.cohost_key_test_rx {
                    if let Ok(msg) = rx.try_recv() {
                        self.cohost_status = msg;
                        self.cohost_key_test_rx = None;
                    }
                }
                let keys = cohost::load_gemini_keys();
                if keys.is_empty() {
                    ui.label(self.tr2("No key saved - template brain.", "Belum ada key - otak template."));
                }
                for (i, key) in keys.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("Key {}/{}: {}", i + 1, keys.len(), cohost::masked_key(key)));
                        if ui.button(self.tr2("Test key", "Tes key")).clicked() {
                            let k = key.clone();
                            let masked = cohost::masked_key(key);
                            let (tx, rx) = mpsc::channel();
                            self.cohost_key_test_rx = Some(rx);
                            self.cohost_status = format!("Mengetes key {masked}...");
                            std::thread::spawn(move || {
                                let msg = match cohost::test_gemini_key(&k) {
                                    Ok(r) => format!("Key {masked} HIDUP, Gemini menjawab: {r}"),
                                    Err(e) => format!("Key {masked} GAGAL: {e}"),
                                };
                                let _ = tx.send(msg);
                            });
                        }
                        if ui.button(self.tr2("Delete", "Hapus")).clicked() {
                            let _ = cohost::remove_gemini_key(i);
                            if cohost::load_gemini_keys().is_empty() {
                                self.cohost_brain_label = "Template".into();
                            }
                        }
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.cohost_gemini_input).password(true)
                        .hint_text("AIza... (boleh banyak, pisah koma/baris)"));
                    if ui.button(self.tr2("Save key", "Simpan key")).clicked() {
                        let mut added = 0usize;
                        for part in self.cohost_gemini_input.split(|c| c == ',' || c == '\n' || c == ' ') {
                            let k = part.trim();
                            if k.len() >= 20 && cohost::add_gemini_key(k).is_ok() {
                                added += 1;
                            }
                        }
                        if added > 0 {
                            self.cohost_gemini_input.clear();
                            self.cohost_brain_label = "Gemini".into();
                            self.cohost_status = format!(
                                "{added} key tersimpan lokal. Total {} key, rotasi otomatis.",
                                cohost::load_gemini_keys().len()
                            );
                        } else {
                            self.cohost_status = self.tr2("Key looks too short.", "Key terlihat terlalu pendek.").into();
                        }
                    }
                });
              });
            });
        if !open {
            self.show_cohost = false;
        }
    }

    fn selected(&self) -> Option<&Source> {
        let id = self.selected_source?;
        self.active_scene().sources.iter().find(|s| s.id == id)
    }
    fn selected_mut(&mut self) -> Option<&mut Source> {
        let id = self.selected_source?;
        self.active_scene_mut()
            .sources
            .iter_mut()
            .find(|s| s.id == id)
    }

    fn switch_scene(&mut self, idx: usize) {
        if idx >= self.profile.scenes.len() {
            return;
        }
        self.profile.active_scene = idx;
        if !self.studio_mode {
            self.program_scene = idx;
        }
        self.selected_source = None;
    }

    fn transition(&mut self) {
        std::mem::swap(&mut self.profile.active_scene, &mut self.program_scene);
        self.selected_source = None;
    }

    fn start_recording(&mut self) {
        let dir = PathBuf::from(&self.profile.record_dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.notice = Some(format!("Could not create recording folder: {e}"));
            return;
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("AdiStudio-{secs}.{}", self.profile.record_format));
        self.engine.send(EngineCmd::StartRecord(path));
    }

    fn toggle_stream(&mut self) {
        let streaming = self.engine.stats.lock().unwrap().streaming;
        if streaming {
            // Stop NOW (Ximena 00:51): RTMP disconnect immediately,
            // UI Offline at once, platform room finish in parallel
            // with her own session. No waiting on platform timeout,
            // no hanging button.
            self.engine.send(EngineCmd::StopStream);
            {
                let mut st = self.engine.stats.lock().unwrap();
                st.streaming = false;
                st.dual_streaming = false;
            }
            self.pause_live = false;
            // Capture before disconnect (1.0.46 disconnect forgets
            // the room so it can never be rejoined stale).
            let stop_room_id = self.live.state.lock().unwrap().room_id.clone();
            self.live.disconnect();
            self.cohost_stop_clean();
            if let Some(sess) = self.session.clone() {
                if sess.is_logged_in() {
                    let room_id = stop_room_id;
                    if !room_id.is_empty() {
                        std::thread::spawn(move || {
                            let _ = platform::finish_broadcast(&sess, &room_id);
                        });
                    }
                }
            }
            if self.key_from_room {
                // The room is finished on the platform, so its
                // key is dead. Clear it; the next Start creates a
                // fresh room automatically instead of publishing
                // into a dead room that never shows on TikTok.
                self.stream_key.clear();
                self.room_ready = false;
                self.room_created_at = None;
                self.key_from_room = false;
            }
            self.notice = Some(self.tr2("LIVE stopped.", "LIVE dihentikan.").into());
        } else {
            // 1.0.41: pressing Go LIVE closes Manage Broadcast and
            // Settings wherever it was pressed (dock, Manage,
            // Settings > Stream, hotkey). The missing-key path
            // below reopens Manage/Sign In only as guidance.
            self.show_manage_broadcast = false;
            self.show_settings = false;
            // 1.0.44 one-click fresh room: signed in + title set +
            // (no key, or a room key that is stale/expired) creates
            // a fresh LIVE room right here, so Start always
            // publishes to a live room with a valid key.
            let key_stale = self.key_from_room
                && (self
                    .room_created_at
                    .map(|t| t.elapsed() > Duration::from_secs(600))
                    .unwrap_or(true)
                    || stream_key_expired(&self.stream_key));
            if self.session.as_ref().map(|s| s.is_logged_in()).unwrap_or(false)
                && !self.profile.broadcast_title.trim().is_empty()
                && (self.stream_key.trim().is_empty() || key_stale)
            {
                let sess = self.session.clone().unwrap();
                match platform::create_broadcast(
                    &sess,
                    &self.profile.broadcast_title,
                    &self.profile.broadcast_category,
                    &self.profile.broadcast_topic,
                ) {
                    Ok(info) => {
                        self.profile.rtmp_url = info.rtmp_url;
                        self.stream_key = info.stream_key;
                        self.live.state.lock().unwrap().room_id = info.room_id;
                        self.room_ready = true;
                        self.room_created_at = Some(Instant::now());
                        self.key_from_room = true;
                        self.notice = Some(format!(
                            "{} @{}",
                            self.tr2(
                                "Fresh LIVE room created for",
                                "Room LIVE baru dibuat untuk",
                            ),
                            sess.username
                        ));
                    }
                    Err(e) => {
                        self.show_manage_broadcast = true;
                        self.notice = Some(e);
                        return;
                    }
                }
            }
            if self.profile.rtmp_url.trim().is_empty() || self.stream_key.trim().is_empty() {
                // Account path first: a logged-in user never needs
                // to type a stream key. Manage Broadcast creates
                // the LIVE room from the session and fills URL+key.
                // Manual RTMP (Settings > Stream) is the alternative.
                if self
                    .session
                    .as_ref()
                    .map(|s| s.is_logged_in())
                    .unwrap_or(false)
                {
                    self.show_manage_broadcast = true;
                    self.notice = Some(self.tr2(
                        "You are signed in: set title/category in Manage Broadcast, press Create LIVE Room (URL + key fill in automatically from your account), then Start Streaming. No manual stream key needed.",
                        "Kamu sudah login: atur judul/kategori di Manage Broadcast, tekan Buat Room LIVE (URL + key terisi otomatis dari akunmu), lalu Start Streaming. Stream key manual tidak wajib.",
                    ).into());
                } else {
                    self.show_signin = true;
                    self.notice = Some(self.tr2(
                        "Sign in with your own account to go LIVE without a manual stream key, or enter RTMP manually in Settings > Stream (alternative path).",
                        "Login pakai akunmu untuk LIVE tanpa stream key manual, atau isi RTMP manual di Settings > Stream (jalur alternatif).",
                    ).into());
                }
                return;
            }
            if !self.prelive_confirmed {
                // Async: the TCP/DNS check used to block the UI
                // thread on the Start Streaming click.
                self.prelive_net_ok = false;
                let (tx, rx) = mpsc::channel();
                self.prelive_net_rx = Some(rx);
                let url = self.profile.rtmp_url.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(livecore::push_reachable(&url));
                });
                self.show_prelive = true;
                return;
            }
            self.prelive_confirmed = false;
            self.room_ready = false;
            let youtube = if self.profile.youtube_enabled {
                match extras::validate_youtube_key(&self.youtube_key) {
                    Ok(()) => Some((
                        extras::youtube_rtmp_url().to_string(),
                        self.youtube_key.clone(),
                    )),
                    Err(e) => {
                        self.notice = Some(e);
                        None
                    }
                }
            } else {
                None
            };
            self.engine.send(EngineCmd::StartStream {
                url: self.profile.rtmp_url.clone(),
                key: self.stream_key.clone(),
                youtube,
            });
            // Chat should just come along: connect Live Feed
            // automatically for the signed-in account/room.
            if let Some(sess) = self.session.clone() {
                if sess.is_logged_in()
                    && !self.live.state.lock().unwrap().connected
                {
                    self.live.connect(sess.clone(), sess.username.clone());
                }
            }
            // Adi AI DOM reader attaches to the LIVE page automatically.
            if self.profile.cohost_enabled {
                self.cohost_reader_last_try = Instant::now() - Duration::from_secs(60);
                self.cohost_start_reader();
            }
        }
    }

    fn remux_latest_mkv(&mut self) {
        let dir = if self.profile.record_dir.trim().is_empty() {
            ".".to_string()
        } else {
            self.profile.record_dir.clone()
        };
        let mut latest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.extension().map(|x| x.eq_ignore_ascii_case("mkv")).unwrap_or(false) {
                    if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
                        if latest.as_ref().map(|(t, _)| m > *t).unwrap_or(true) {
                            latest = Some((m, path));
                        }
                    }
                }
            }
        }
        let Some((_, mkv)) = latest else {
            self.notice = Some(self.tr2("No MKV recording found in the record folder.", "Tidak ada rekaman MKV di folder rekaman.").into());
            return;
        };
        let mp4 = mkv.with_extension("mp4");
        match std::process::Command::new("ffmpeg")
            .args(["-y", "-i"])
            .arg(&mkv)
            .args(["-c", "copy"])
            .arg(&mp4)
            .output()
        {
            Ok(out) if out.status.success() => {
                self.notice = Some(format!("{}: {}", self.tr2("Remuxed to", "Sudah diubah ke"), mp4.display()));
            }
            Ok(_) => {
                self.notice = Some(self.tr2("Remux failed (ffmpeg error). MKV file is untouched.", "Remux gagal (error ffmpeg). File MKV tidak diubah.").into());
            }
            Err(_) => {
                self.notice = Some(self.tr2("ffmpeg not found on PATH, so remux cannot run. Install ffmpeg or keep MKV.", "ffmpeg tidak ditemukan di PATH, remux tidak bisa jalan. Pasang ffmpeg atau tetap pakai MKV.").into());
            }
        }
    }

    fn toggle_record(&mut self) {
        let recording = self.engine.stats.lock().unwrap().recording;
        if recording {
            self.engine.send(EngineCmd::StopRecord);
        } else {
            self.start_recording();
        }
    }
}

fn fmt_duration(secs: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::same(6))
        .corner_radius(6)
}

fn dock_header(ui: &mut egui::Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(11.5).color(TEXT).strong());
    ui.add_space(3.0);
}

/// Section title inside dialogs: one hierarchy everywhere.
fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(title).size(12.5).color(TEXT).strong());
    ui.add_space(2.0);
}

/// Small secondary explanation text (max ~2 lines by convention).
fn hint_text(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(11.5).color(DIM));
}

/// Selected-state button: calm tint + white text (readable, not a
/// saturated full-blue block). Returns the response.
fn toggle_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let text = egui::RichText::new(label)
        .size(12.0)
        .color(if active { egui::Color32::WHITE } else { TEXT });
    let btn = egui::Button::new(text).fill(if active { SELECT_TINT } else { PANEL2 });
    let resp = ui.add(btn);
    if active {
        let r = resp.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(r.min, egui::vec2(2.5, r.height())),
            1.0,
            BLUE_TEXT,
        );
    }
    resp
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Plus,
    Trash,
    Gear,
    Up,
    Down,
}

/// Self-drawn pictogram button (no icon font, no copied assets).
fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), egui::Sense::click());
    let painter = ui.painter();
    let bg = if resp.hovered() {
        egui::Color32::from_rgb(38, 47, 66)
    } else {
        PANEL2
    };
    painter.rect_filled(rect, 4.0, bg);
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
    let color = if active { AMBER } else { TEXT };
    let stroke = egui::Stroke::new(1.7, color);
    let c = rect.center();
    match icon {
        Icon::Eye | Icon::EyeOff => {
            // almond outline + pupil; slash when hidden
            let pts: Vec<egui::Pos2> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0 * std::f32::consts::TAU;
                    egui::pos2(c.x + t.cos() * 8.0, c.y + t.sin() * 4.5)
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
            painter.circle_filled(c, 2.4, color);
            if icon == Icon::EyeOff {
                painter.line_segment(
                    [
                        egui::pos2(c.x - 8.0, c.y + 6.0),
                        egui::pos2(c.x + 8.0, c.y - 6.0),
                    ],
                    egui::Stroke::new(1.7, TEXT),
                );
            }
        }
        Icon::Lock | Icon::Unlock => {
            let body =
                egui::Rect::from_center_size(egui::pos2(c.x, c.y + 2.5), egui::vec2(11.0, 8.0));
            painter.rect_stroke(body, 1.5, stroke, egui::StrokeKind::Inside);
            painter.circle_filled(egui::pos2(c.x, c.y + 2.5), 1.8, color);
            let shackle: Vec<egui::Pos2> = (0..=10)
                .map(|i| {
                    let t = std::f32::consts::PI + i as f32 / 10.0 * std::f32::consts::PI;
                    let lift = if icon == Icon::Unlock && i > 5 {
                        -2.5
                    } else {
                        0.0
                    };
                    egui::pos2(c.x + t.cos() * 4.0, c.y - 1.5 + t.sin() * 4.0 + lift)
                })
                .collect();
            painter.add(egui::Shape::line(shackle, stroke));
        }
        Icon::Plus => {
            painter.line_segment(
                [egui::pos2(c.x - 5.0, c.y), egui::pos2(c.x + 5.0, c.y)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - 5.0), egui::pos2(c.x, c.y + 5.0)],
                stroke,
            );
        }
        Icon::Trash => {
            painter.line_segment(
                [
                    egui::pos2(c.x - 6.0, c.y - 4.0),
                    egui::pos2(c.x + 6.0, c.y - 4.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - 2.0, c.y - 7.0),
                    egui::pos2(c.x + 2.0, c.y - 7.0),
                ],
                stroke,
            );
            let body = egui::Rect::from_min_max(
                egui::pos2(c.x - 4.5, c.y - 3.0),
                egui::pos2(c.x + 4.5, c.y + 7.0),
            );
            painter.rect_stroke(body, 1.0, stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [egui::pos2(c.x, c.y - 1.0), egui::pos2(c.x, c.y + 5.0)],
                stroke,
            );
        }
        Icon::Gear => {
            painter.circle_stroke(c, 4.0, stroke);
            painter.circle_filled(c, 1.6, color);
            for i in 0..8 {
                let t = i as f32 / 8.0 * std::f32::consts::TAU;
                painter.line_segment(
                    [
                        egui::pos2(c.x + t.cos() * 5.0, c.y + t.sin() * 5.0),
                        egui::pos2(c.x + t.cos() * 7.5, c.y + t.sin() * 7.5),
                    ],
                    stroke,
                );
            }
        }
        Icon::Up | Icon::Down => {
            let dir = if icon == Icon::Up { -1.0 } else { 1.0 };
            let pts = vec![
                egui::pos2(c.x - 5.0, c.y - dir * 3.0),
                egui::pos2(c.x, c.y + dir * 3.5),
                egui::pos2(c.x + 5.0, c.y - dir * 3.0),
            ];
            painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, color)));
        }
    }
    resp.on_hover_text(tooltip)
}

impl AdiStudio {
    fn render_texture(
        &mut self,
        ctx: &egui::Context,
        scene_idx: usize,
        slot: u8,
        orient: Orientation,
    ) -> egui::TextureId {
        let (cw, ch) = orient.canvas_size();
        // Memory Guard really lowers preview detail under RAM
        // pressure (output is never degraded).
        let guard_scale = if self.profile.memory_guard_enabled {
            self.guard_state.preview_scale()
        } else {
            1.0
        };
        // 1.0.37: preview long side 480 (was 640): compose+texture
        // upload pixels -44% on the low-spec laptop; LIVE output
        // resolution is untouched.
        let preview_w = if self.preview_compose_ms > 26.0 { 320.0 } else { 360.0 }; // 1.0.38
        let scale = preview_w * guard_scale / cw.max(ch) as f32;
        let w = ((cw as f32 * scale) as u32).max(16);
        let h = ((ch as f32 * scale) as u32).max(16);
        let frames = self.providers.frames();
        let scene = self.profile.scenes[scene_idx].clone();
        // Dirty-check: static scene + same capture frames = reuse the
        // uploaded texture instead of compose+upload every repaint.
        // Animated source kinds bypass the cache.
        let dynamic = scene.sources.iter().any(|src| {
            src.visible
                && matches!(
                    src.kind,
                    SourceKind::Media
                        | SourceKind::ImageSlideshow
                        | SourceKind::Browser
                        | SourceKind::Chatbox
                        | SourceKind::Counter
                        | SourceKind::Guest
                        | SourceKind::PluginOverlay
                        | SourceKind::MobileCast
                        | SourceKind::AiCohost
                )
        });
        let cache_key = {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            scene_idx.hash(&mut hasher);
            (w, h).hash(&mut hasher);
// Cheap scene signature (was format!("{:?}") of the whole
            // scene every repaint).
            for src in &scene.sources {
                src.id.hash(&mut hasher);
                src.visible.hash(&mut hasher);
                ((src.x * 1000.0) as i32).hash(&mut hasher);
                ((src.y * 1000.0) as i32).hash(&mut hasher);
                ((src.w * 1000.0) as i32).hash(&mut hasher);
                ((src.h * 1000.0) as i32).hash(&mut hasher);
                src.text.hash(&mut hasher);
            }
            let mut ptrs: Vec<(u64, usize)> = frames
                .iter()
                .map(|(id, f)| (*id, Arc::as_ptr(f) as usize))
                .collect();
            ptrs.sort_unstable();
            ptrs.hash(&mut hasher);
            hasher.finish()
        };
        let slot_idx = (slot as usize).min(2);
        let has_texture = match slot {
            0 => self.preview_texture.is_some(),
            1 => self.program_texture.is_some(),
            _ => self.detached_texture.is_some(),
        };
        if !dynamic && has_texture && self.preview_cache[slot_idx] == Some(cache_key) {
            return match slot {
                0 => self.preview_texture.as_ref().unwrap().id(),
                1 => self.program_texture.as_ref().unwrap().id(),
                _ => self.detached_texture.as_ref().unwrap().id(),
            };
        }
        self.preview_cache[slot_idx] = Some(cache_key);
        let compose_t0 = Instant::now();
        let frame = compose::render_scene(
            &scene,
            w,
            h,
            &frames,
            &mut self.images,
            self.profile.chatbox_message_limit,
        );
        if slot == 0 {
            let ms = compose_t0.elapsed().as_secs_f32() * 1000.0;
            self.preview_compose_ms = if self.preview_compose_ms == 0.0 {
                ms
            } else {
                self.preview_compose_ms * 0.8 + ms * 0.2
            };
            let now = Instant::now();
            if let Some(prev) = self.preview_last_upload {
                let dt = now.duration_since(prev).as_secs_f32();
                if dt > 0.001 && dt < 2.0 {
                    let fps = 1.0 / dt;
                    self.preview_fps = if self.preview_fps == 0.0 {
                        fps
                    } else {
                        self.preview_fps * 0.8 + fps * 0.2
                    };
                }
            }
            self.preview_last_upload = Some(now);
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &frame.rgba);
        let handle_slot = match slot {
            0 => &mut self.preview_texture,
            1 => &mut self.program_texture,
            _ => &mut self.detached_texture,
        };
        match handle_slot {
            Some(handle) => {
                handle.set(image, egui::TextureOptions::LINEAR);
                handle.id()
            }
            None => {
                let handle =
                    ctx.load_texture(format!("canvas{slot}"), image, egui::TextureOptions::LINEAR);
                let id = handle.id();
                *handle_slot = Some(handle);
                id
            }
        }
    }

    /// Draw canvas for a scene inside `rect`. Interactive when editing.
    fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        scene_idx: usize,
        slot: u8,
        interactive: bool,
        orient: Orientation,
    ) {
        let (cw, ch) = orient.canvas_size();
        let aspect = cw as f32 / ch as f32;
        let mut size = rect.size();
        if size.x / size.y > aspect {
            size.x = size.y * aspect;
        } else {
            size.y = size.x / aspect;
        }
        if interactive {
            size *= self.zoom;
        }
        let canvas_rect = egui::Rect::from_center_size(rect.center(), size);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(5, 6, 10));
        let tex = self.render_texture(ui.ctx(), scene_idx, slot, orient);
        painter.image(
            tex,
            canvas_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        // safe-area guide
        let guide = canvas_rect.shrink(canvas_rect.width() * 0.035);
        painter.rect_stroke(
            guide,
            0.0,
            egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
            ),
            egui::StrokeKind::Inside,
        );
        // Honest status overlay on capture-like sources: a black
        // or waiting source explains itself on the canvas
        // (2026-12-26: Game + Display Capture black, no status).
        if interactive {
            let scene = self.profile.scenes[scene_idx].clone();
            for src in scene.sources.iter().filter(|s| s.visible) {
                if !matches!(
                    src.kind,
                    SourceKind::DisplayCapture
                        | SourceKind::WindowCapture
                        | SourceKind::GameCapture
                        | SourceKind::Camera
                ) {
                    continue;
                }
                let Some(state) = self.providers.state(src.id) else {
                    continue;
                };
                let text = {
                    let st = state.lock().unwrap();
                    let black = st
                        .frame
                        .as_ref()
                        .map(|f| capture::frame_is_black(f))
                        .unwrap_or(false);
                    capture::capture_status(
                        src.kind,
                        &src.device_id,
                        st.error.as_deref(),
                        st.status.as_deref(),
                        st.frames_received,
                        st.last_frame.map(|t| t.elapsed().as_secs_f32()),
                        black,
                    )
                };
                if let Some(text) = text {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(
                            canvas_rect.min.x + src.x * canvas_rect.width(),
                            canvas_rect.min.y + src.y * canvas_rect.height(),
                        ),
                        egui::vec2(
                            src.w * canvas_rect.width(),
                            src.h * canvas_rect.height(),
                        ),
                    );
                    let box_rect = egui::Rect::from_center_size(
                        r.center(),
                        egui::vec2((r.width() * 0.86).min(560.0), 64.0),
                    );
                    painter.rect_filled(
                        box_rect,
                        8.0,
                        egui::Color32::from_rgba_unmultiplied(10, 12, 18, 215),
                    );
                    painter.rect_stroke(
                        box_rect,
                        8.0,
                        egui::Stroke::new(1.0, AMBER),
                        egui::StrokeKind::Inside,
                    );
                    // simple word wrap ~64 chars/line
                    let mut lines: Vec<String> = Vec::new();
                    let mut cur = String::new();
                    for word in text.split_whitespace() {
                        if cur.len() + word.len() + 1 > 64 && !cur.is_empty() {
                            lines.push(std::mem::take(&mut cur));
                        }
                        if !cur.is_empty() {
                            cur.push(' ');
                        }
                        cur.push_str(word);
                    }
                    if !cur.is_empty() {
                        lines.push(cur);
                    }
                    let title = format!("{} — {}", src.name, src.kind.label());
                    painter.text(
                        egui::pos2(box_rect.center().x, box_rect.min.y + 8.0),
                        egui::Align2::CENTER_TOP,
                        title,
                        egui::FontId::proportional(12.5),
                        egui::Color32::WHITE,
                    );
                    for (i, line) in lines.iter().take(2).enumerate() {
                        painter.text(
                            egui::pos2(
                                box_rect.center().x,
                                box_rect.min.y + 28.0 + i as f32 * 15.0,
                            ),
                            egui::Align2::CENTER_TOP,
                            line,
                            egui::FontId::proportional(11.5),
                            AMBER,
                        );
                    }
                }
            }
        }
        if !interactive {
            return;
        }
        // interaction
        let response = ui.interact(rect, ui.id().with("canvas"), egui::Sense::click_and_drag());
        let to_norm = |pos: egui::Pos2| -> egui::Vec2 {
            egui::vec2(
                (pos.x - canvas_rect.min.x) / canvas_rect.width(),
                (pos.y - canvas_rect.min.y) / canvas_rect.height(),
            )
        };
        if response.drag_started() {
            if let Some(pos) = response.interact_pointer_pos() {
                let n = to_norm(pos);
                // resize handle of selected first
                let mut started = false;
                if let Some(src) = self.selected().cloned() {
                    let corner = egui::vec2(src.x + src.w, src.y + src.h);
                    if (n - corner).length() < 0.035 && !src.locked {
                        self.drag = Some((src.id, DragMode::Resize, n));
                        started = true;
                    }
                }
                if !started {
                    let scene = self.active_scene().clone();
                    for src in scene.sources.iter().rev() {
                        if !src.visible {
                            continue;
                        }
                        if n.x >= src.x
                            && n.x <= src.x + src.w
                            && n.y >= src.y
                            && n.y <= src.y + src.h
                        {
                            self.selected_source = Some(src.id);
                            if !src.locked {
                                self.drag =
                                    Some((src.id, DragMode::Move, n - egui::vec2(src.x, src.y)));
                            }
                            break;
                        }
                    }
                }
            }
        }
        if response.dragged() {
            if let (Some(pos), Some((id, mode, offset))) =
                (response.interact_pointer_pos(), self.drag)
            {
                let n = to_norm(pos);
                let mut guides = (None, None);
                if let Some(src) = self
                    .active_scene_mut()
                    .sources
                    .iter_mut()
                    .find(|s| s.id == id)
                {
                    match mode {
                        DragMode::Move => {
                            let mut nx = (n.x - offset.x).clamp(-0.5, 1.0);
                            let mut ny = (n.y - offset.y).clamp(-0.5, 1.0);
                            // Snap to edges/centre with guide lines.
                            let (mut gx, mut gy) = (None, None);
                            for target in [0.0, 0.5 - src.w / 2.0, 1.0 - src.w] {
                                if (nx - target).abs() < 0.012 {
                                    gx = Some(target + src.w / 2.0);
                                    nx = target;
                                }
                            }
                            for target in [0.0, 0.5 - src.h / 2.0, 1.0 - src.h] {
                                if (ny - target).abs() < 0.012 {
                                    gy = Some(target + src.h / 2.0);
                                    ny = target;
                                }
                            }
                            guides = (gx, gy);
                            src.x = nx;
                            src.y = ny;
                        }
                        DragMode::Resize => {
                            src.w = (n.x - src.x).clamp(0.03, 2.0);
                            src.h = (n.y - src.y).clamp(0.03, 2.0);
                        }
                    }
                }
                self.snap_guides = guides;
            }
        }
        if response.drag_stopped() {
            self.drag = None;
            self.snap_guides = (None, None);
        }
        if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let n = to_norm(pos);
                let scene = self.active_scene().clone();
                let mut hit = None;
                for src in scene.sources.iter().rev() {
                    if src.visible
                        && n.x >= src.x
                        && n.x <= src.x + src.w
                        && n.y >= src.y
                        && n.y <= src.y + src.h
                    {
                        hit = Some(src.id);
                        break;
                    }
                }
                self.selected_source = hit;
            }
        }
        if let Some(gx) = self.snap_guides.0 {
            let x = canvas_rect.min.x + gx * canvas_rect.width();
            painter.line_segment(
                [egui::pos2(x, canvas_rect.min.y), egui::pos2(x, canvas_rect.max.y)],
                egui::Stroke::new(1.0, BLUE_TEXT),
            );
        }
        if let Some(gy) = self.snap_guides.1 {
            let y = canvas_rect.min.y + gy * canvas_rect.height();
            painter.line_segment(
                [egui::pos2(canvas_rect.min.x, y), egui::pos2(canvas_rect.max.x, y)],
                egui::Stroke::new(1.0, BLUE_TEXT),
            );
        }
        // selection outline + handles + label
        if let Some(src) = self.selected().cloned() {
            let r = egui::Rect::from_min_size(
                egui::pos2(
                    canvas_rect.min.x + src.x * canvas_rect.width(),
                    canvas_rect.min.y + src.y * canvas_rect.height(),
                ),
                egui::vec2(src.w * canvas_rect.width(), src.h * canvas_rect.height()),
            );
            painter.rect_stroke(
                r,
                0.0,
                egui::Stroke::new(2.0, RED),
                egui::StrokeKind::Inside,
            );
            // Only the bottom-right corner resizes; draw only that
            // handle so the UI never promises what it cannot do.
            for corner in [r.max] {
                painter.rect_filled(
                    egui::Rect::from_center_size(corner, egui::vec2(9.0, 9.0)),
                    1.0,
                    egui::Color32::WHITE,
                );
                painter.rect_stroke(
                    egui::Rect::from_center_size(corner, egui::vec2(9.0, 9.0)),
                    1.0,
                    egui::Stroke::new(1.5, RED),
                    egui::StrokeKind::Inside,
                );
            }
            let (cw, ch) = orient.canvas_size();
            let label = format!(
                "{}  {}x{}",
                src.name,
                (src.w * cw as f32) as i32,
                (src.h * ch as f32) as i32
            );
            let label_pos = egui::pos2(r.min.x, (r.min.y - 18.0).max(rect.min.y + 2.0));
            let galley = painter.layout_no_wrap(
                label,
                egui::FontId::proportional(12.0),
                egui::Color32::WHITE,
            );
            let chip = egui::Rect::from_min_size(
                label_pos - egui::vec2(3.0, 1.0),
                galley.size() + egui::vec2(6.0, 2.0),
            );
            painter.rect_filled(chip, 3.0, egui::Color32::from_rgba_unmultiplied(10, 13, 20, 210));
            painter.galley(label_pos, galley, egui::Color32::WHITE);
        }
    }

    fn vu_meter(&self, ui: &mut egui::Ui, peak: f32, muted: bool) {
        let width = ui.available_width().max(60.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 12.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        let segments = 28;
        let db = if peak > 0.0001 {
            20.0 * peak.log10()
        } else {
            -60.0
        };
        let level = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        for i in 0..segments {
            let t = i as f32 / segments as f32;
            let x = rect.min.x + t * rect.width();
            let seg = egui::Rect::from_min_size(
                egui::pos2(x, rect.min.y),
                egui::vec2(rect.width() / segments as f32 - 1.5, rect.height()),
            );
            let lit = !muted && t <= level;
            let color = if t > 0.88 {
                RED
            } else if t > 0.72 {
                AMBER
            } else {
                GREEN
            };
            painter.rect_filled(
                seg,
                1.0,
                if lit {
                    color
                } else {
                    egui::Color32::from_rgb(38, 45, 60)
                },
            );
        }
    }

    fn mixer_channel(&mut self, ui: &mut egui::Ui, title: &str, is_mic: bool) {
        let (peak_raw, peak_age, device_name, error, running, no_signal) = {
            let st = self.audio_state.lock().unwrap();
            let ch = if is_mic { &st.mic } else { &st.desktop };
            let no_signal = crate::audio::no_signal_hint(
                ch.running,
                ch.error.is_some(),
                ch.started.map(|t| t.elapsed().as_secs_f32()),
                ch.last_signal.map(|t| t.elapsed().as_secs_f32()),
            );
            (
                ch.peak,
                ch.peak_at
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(f32::MAX),
                ch.device_name.clone(),
                ch.error.clone(),
                ch.running,
                no_signal,
            )
        };
        let (gain, muted) = if is_mic {
            (self.profile.mic_volume, self.profile.mic_muted)
        } else {
            (self.profile.desktop_volume, self.profile.desktop_muted)
        };
        // Decay by peak age: a silent desktop (no WASAPI
        // buffers) or dead stream must fall to zero, and the
        // meter can never contradict the no-signal hint.
        let peak = crate::audio::display_peak(peak_raw, peak_age, gain);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).size(12.0).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let db = if gain > 0.001 {
                    format!("{:.1} dB", 20.0 * gain.log10())
                } else {
                    "-inf dB".into()
                };
                ui.label(egui::RichText::new(db).size(11.0).color(DIM));
            });
        });
        if let Some(err) = error {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(self.human_audio_error(&err, is_mic))
                        .size(11.5)
                        .color(AMBER),
                );
                if is_mic
                    && ui
                        .small_button(self.tr2("Pick mic", "Pilih mic"))
                        .clicked()
                {
                    self.settings_tab = SettingsTab::Audio;
                    self.show_settings = true;
                }
            });
        } else if running && !device_name.is_empty() {
            ui.label(egui::RichText::new(device_name).size(10.5).color(DIM));
        }
        if no_signal {
            // One short line in the dock; the full checklist lives in
            // Settings > Audio where the device picker is.
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(self.tr2(
                        if is_mic { "No mic signal yet." } else { "No desktop sound yet." },
                        if is_mic { "Mic belum ada sinyal." } else { "Suara komputer belum ada." },
                    ))
                    .size(11.0)
                    .color(AMBER),
                );
                if ui
                    .small_button(self.tr2("Check", "Cek"))
                    .on_hover_text(self.tr2(
                        "Open Settings > Audio: device, mute, Windows mic permission",
                        "Buka Pengaturan > Audio: device, mute, izin mic Windows",
                    ))
                    .clicked()
                {
                    self.settings_tab = SettingsTab::Audio;
                    self.show_settings = true;
                }
            });
        }
        self.vu_meter(ui, peak, muted);
        ui.horizontal(|ui| {
            let mut g = gain;
            let slider = egui::Slider::new(&mut g, 0.0..=2.0)
                .show_value(false)
                .trailing_fill(true);
            if ui
                .add_sized([ui.available_width() - 64.0, 18.0], slider)
                .changed()
            {
                if is_mic {
                    self.profile.mic_volume = g;
                } else {
                    self.profile.desktop_volume = g;
                }
            }
            let label = if muted {
                self.tr2("Muted", "Senyap")
            } else {
                self.tr2("Mute", "Bisukan")
            };
            let btn = egui::Button::new(
                egui::RichText::new(label)
                    .size(11.0)
                    .color(if muted { egui::Color32::WHITE } else { TEXT }),
            )
            .fill(if muted { RED } else { PANEL2 });
            if ui.add(btn).clicked() {
                if is_mic {
                    self.profile.mic_muted = !self.profile.mic_muted;
                } else {
                    self.profile.desktop_muted = !self.profile.desktop_muted;
                }
            }
        });
    }
}

impl eframe::App for AdiStudio {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root_ui.ctx().clone();
        if !self.startup_applied {
            self.startup_applied = true;
            // Saved UI scale/font must survive restart.
            if (self.ui_scale - 1.0).abs() > 0.01 {
                ctx.set_pixels_per_point(self.ui_scale);
            }
            if !self.profile.ui_font_family.is_empty() {
                apply_named_font(ctx, &self.profile.ui_font_family.clone());
            }
            // "Check automatically" really checks once at startup,
            // on a thread so the UI never blocks on the network.
            if self.profile.auto_check_updates && !self.demo && !self.auto_update_checked {
                self.auto_update_checked = true;
                let (tx, rx) = mpsc::channel();
                self.update_rx = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(update::check_latest());
                });
            }
        }
        if let Some(rx) = &self.update_rx {
            if let Ok(Ok(info)) = rx.try_recv() {
                if update::is_newer(&info.version, update::CURRENT_VERSION)
                    && self.profile.skipped_update_version != info.version
                {
                    self.notice = Some(format!(
                        "{} {} - {}",
                        self.tr2("Update available:", "Pembaruan tersedia:"),
                        info.version,
                        self.tr2(
                            "Settings > Updates to install.",
                            "Pengaturan > Pembaruan untuk memasang."
                        )
                    ));
                    self.update_info = Some(info);
                }
                self.update_rx = None;
            }
        }
        // Adaptive repaint: 15fps while active, 2fps idle, 1fps eco.
        // Memory Guard caps preview repaint under RAM pressure.
        // Was unconditional 66ms even minimized/static.
        let active = {
            let st = self.engine.stats.lock().unwrap();
            st.streaming || st.recording
        } || self.live.state.lock().unwrap().connected;
        let guard_cap_ms = if self.profile.memory_guard_enabled {
            match self.guard_state.level() {
                memguard::GuardLevel::Eco => 500,
                memguard::GuardLevel::Reduced => 100,
                memguard::GuardLevel::Normal => 0,
            }
        } else {
            0
        };
        // A visible dynamic source (capture/camera/media) must pace
        // the preview at capture cadence even while Offline: the old
        // 500 ms idle repaint showed video at 2 fps, which reads as
        // "lag" although CPU/RAM were tiny. Static scenes stay 2 fps.
        let preview_dynamic = self
            .profile
            .scenes
            .get(self.profile.active_scene)
            .map(|sc| {
                sc.sources.iter().any(|src| {
                    src.visible
                        && matches!(
                            src.kind,
                            SourceKind::DisplayCapture
                                | SourceKind::WindowCapture
                                | SourceKind::GameCapture
                                | SourceKind::Camera
                                | SourceKind::Media
                                | SourceKind::MobileCast
                                | SourceKind::IphoneUsb
                                | SourceKind::Browser
                                | SourceKind::Guest
                                | SourceKind::PluginOverlay
                                | SourceKind::ImageSlideshow
                                | SourceKind::AiCohost
                        )
                })
            })
            .unwrap_or(false);
        let repaint_ms = if self.eco_mode && !active {
            1000
        } else if active {
            // 1.0.37: while LIVE/recording the engine already
            // composes the real output at full fps; the preview
            // pane + whole egui UI repaint at ~15 fps instead of
            // 30, halving UI/compose/upload load. Mouth frames in
            // the OUTPUT keep full priority (browser stage 30 fps
            // while speaking); only the local preview eases.
            let base = if self.preview_compose_ms > 26.0 { 200 } else { 100 }; // 1.0.38: ~10fps preview while LIVE
            // 1.0.52: governor sheds preview first, LIVE quality last.
            let perf_cap = match self.engine.stats.lock().unwrap().perf_level {
                0 => 0,
                1 => 200,
                2 => 333,
                _ => 500,
            };
            base.max(guard_cap_ms).max(perf_cap)
        } else if preview_dynamic {
            let base = if self.preview_compose_ms > 26.0 { 66 } else { 50 }; // 1.0.38
            base.max(guard_cap_ms)
        } else {
            500
        };
        ctx.request_repaint_after(Duration::from_millis(repaint_ms));
        self.cohost_sync_hud_meta();
        self.cohost_tick();
        if self.last_mem_check.elapsed() > Duration::from_secs(2) {
            self.mem_snapshot = memguard::snapshot();
            // Hysteresis: worsening applies at once, recovery needs
            // consecutive better snapshots (no preview flapping).
            if self.profile.memory_guard_enabled {
                self.guard_state.update(&self.mem_snapshot);
            }
            self.last_mem_check = Instant::now();
        }
        // Surface engine warnings (e.g. multitrack on MP4) once each.
        {
            let warning = self.engine.stats.lock().unwrap().warning.clone();
            if warning != self.last_engine_warning {
                if let Some(w) = &warning {
                    self.notice = Some(w.clone());
                }
                self.last_engine_warning = warning;
            }
        }
        if self.profile.auto_adapt_enabled
            && self.last_adapt_check.elapsed() > Duration::from_secs(5)
        {
            self.last_adapt_check = Instant::now();
            let (dropped, active) = {
                let st = self.engine.stats.lock().unwrap();
                (st.dropped_frames, st.streaming || st.recording)
            };
            if active && dropped > self.last_dropped + 30 {
                if let Some(next) = self.profile.output_preset().step_down() {
                    self.profile.set_output_preset(next);
                    self.notice = Some(format!(
                        "Auto-adapt: stepped down to {}",
                        next.short_label()
                    ));
                }
            }
            self.last_dropped = dropped;
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num0)) {
            self.ui_scale = 1.0;
            self.profile.ui_scale_percent = 100;
            ctx.set_pixels_per_point(1.0);
        }
        // sync engine config (1.0.39: profile clone throttled to
        // 4x/s; scene/pause changes sync immediately, alert text
        // rides the same rebuild. Was: full profile clone on
        // every UI repaint + full config clone every engine tick.)
        {
            let alert_text = if self.profile.alert_box {
                let latest = self
                    .live
                    .state
                    .lock()
                    .unwrap()
                    .events
                    .iter()
                    .rev()
                    .find(|e| e.kind == "gift" || e.kind == "follow")
                    .map(|e| (e.seq, format!("{} {}", e.user, e.text)));
                match latest {
                    Some((seq, text)) => {
                        let fresh = match &self.alert_seen {
                            Some((s, at, _)) if *s == seq => at.elapsed() < Duration::from_secs(6),
                            _ => {
                                self.alert_seen = Some((seq, Instant::now(), text.clone()));
                                true
                            }
                        };
                        if fresh {
                            text
                        } else {
                            String::new()
                        }
                    }
                    None => String::new(),
                }
            } else {
                String::new()
            };
            let urgent = self.program_scene != self.last_cfg_scene
                || self.pause_live != self.last_cfg_pause;
            if urgent || self.last_cfg_sync.elapsed() >= Duration::from_millis(250) {
                self.last_cfg_sync = Instant::now();
                self.last_cfg_scene = self.program_scene;
                self.last_cfg_pause = self.pause_live;
                *self.engine.config.lock().unwrap() =
                    std::sync::Arc::new(engine::EngineConfig {
                        profile: self.profile.clone(),
                        program_scene: self.program_scene,
                        pause_live: self.pause_live,
                        alert_text,
                    });
            }
        }
        if self.last_save.elapsed() > Duration::from_secs(5) && !self.demo {
            self.last_save = Instant::now();
            let hash = {
                use std::collections::hash_map::DefaultHasher;
                use std::hash::{Hash, Hasher};
                let mut h = DefaultHasher::new();
                format!("{:?}", self.profile).hash(&mut h);
                h.finish()
            };
            if hash != self.last_profile_hash {
                self.last_profile_hash = hash;
                save_profile(&self.profile);
            }
        }
        self.hotkeys(ctx);
        self.tick_extras();

        let stats = self.engine.stats.lock().unwrap().clone();
        if self.last_diag_sample.elapsed() >= Duration::from_secs(1) {
            self.last_diag_sample = Instant::now();
            let (w, h) = self.profile.canvas_size();
            self.diag_ring.push(diagnostics::DiagSample {
                at_secs: self.diag_started.elapsed().as_secs(),
                encoder_fps: stats.fps_actual,
                video_kbps: self.profile.video_bitrate_kbps,
                send_kbps: stats.stream_bitrate_kbps,
                dropped: stats.dropped_frames,
                cpu_pct: None,
                gpu_pct: None,
                target: format!(
                    "{}x{}@{} {}kbps",
                    w,
                    h,
                    self.profile.fps,
                    self.profile.video_bitrate_kbps + self.profile.audio_bitrate_kbps
                ),
                event: if stats.streaming {
                    "LIVE".into()
                } else if stats.recording {
                    "REC".into()
                } else {
                    String::new()
                },
            });
        }

        let narrow_window = root_ui.available_width() < 1180.0;
        // ---------- menu bar ----------
        egui::Panel::top("menubar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 3)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("AdiStudio")
                            .color(TEXT)
                            .strong()
                            .size(14.0),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.menu_button(self.tr("file"), |ui| {
                            if ui.button(self.tr("save_profile")).clicked() {
                                save_profile(&self.profile);
                                self.notice = Some("Profile saved.".into());
                                ui.close();
                            }
                            if ui.button(self.tr("export_profile")).clicked() {
                                let dir = PathBuf::from(&self.profile.record_dir);
                                let _ = std::fs::create_dir_all(&dir);
                                let stamp = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0);
                                let path = dir.join(format!("adistudio-profile-{stamp}.json"));
                                match serde_json::to_string_pretty(&self.profile)
                                    .map_err(|e| e.to_string())
                                    .and_then(|t| {
                                        std::fs::write(&path, t).map_err(|e| e.to_string())
                                    }) {
                                    Ok(_) => {
                                        self.notice =
                                            Some(format!("Profile exported to {}", path.display()))
                                    }
                                    Err(e) => self.notice = Some(format!("Export failed: {e}")),
                                }
                                ui.close();
                            }
                            if ui.button(self.tr("import_profile")).clicked() {
                                self.show_import = true;
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(self.tr("exit")).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                        ui.menu_button(self.tr("edit"), |ui| {
                            if ui.button(self.tr("add_scene")).clicked() {
                                self.add_scene();
                                ui.close();
                            }
                            if ui.button(self.tr("duplicate_scene")).clicked() {
                                self.duplicate_scene();
                                ui.close();
                            }
                            if ui.button(self.tr("rename_scene")).clicked() {
                                self.rename_scene = Some(self.active_scene().name.clone());
                                ui.close();
                            }
                            if ui.button(self.tr("delete_scene")).clicked() {
                                self.delete_scene();
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(self.tr("add_source")).clicked() {
                                self.open_add_source();
                                ui.close();
                            }
                            if ui.button(self.tr("duplicate_source")).clicked() {
                                self.duplicate_source();
                                ui.close();
                            }
                            if ui.button(self.tr("delete_source")).clicked() {
                                self.delete_source();
                                ui.close();
                            }
                            ui.separator();
                            // Reference menu bar is 6 menus
                            // (File/Edit/View/Docks/Tools/Help); scene
                            // switching and add-source kinds live here
                            // as submenus so no function is lost.
                            ui.menu_button(self.tr("scenes"), |ui| {
                                let names: Vec<String> = self
                                    .profile
                                    .scenes
                                    .iter()
                                    .map(|s| s.name.clone())
                                    .collect();
                                for (i, name) in names.iter().enumerate() {
                                    if ui.button(name).clicked() {
                                        self.switch_scene(i);
                                        ui.close();
                                    }
                                }
                            });
                            ui.menu_button(self.tr("sources"), |ui| {
                                for kind in SourceKind::all() {
                                    if ui.button(format!("Add {}", kind.label())).clicked() {
                                        self.add_kind = kind;
                                        self.open_add_source();
                                        ui.close();
                                    }
                                }
                            });
                        });
                        ui.menu_button(self.tr("view"), |ui| {
                            let lbl_studio_mode = self.tr("studio_mode");
                            if ui
                                .checkbox(&mut self.studio_mode, lbl_studio_mode)
                                .changed()
                            {
                                if !self.studio_mode {
                                    self.program_scene = self.profile.active_scene;
                                }
                            }
                            let lbl_live_feed = self.tr("live_feed");
                            if ui
                                .checkbox(&mut self.show_live_feed, lbl_live_feed)
                                .changed()
                            {}
                            let lbl_detached =
                                self.tr2("Detached Studio Preview", "Pratinjau Studio Terpisah");
                            ui.checkbox(&mut self.detached_preview, lbl_detached);
                            let lbl_detached_program =
                                self.tr2("Detached shows Program", "Jendela terpisah: Program");
                            ui.checkbox(&mut self.detached_program, lbl_detached_program);
                            if ui.button(self.tr("reset_zoom")).clicked() {
                                self.zoom = 1.0;
                                ui.close();
                            }
                        });
                        ui.menu_button(self.tr("docks"), |ui| {
                            // Really show/hide the bottom dock panels.
                            let (l1, l2, l3, l4, l5) = (
                                self.tr("scenes"),
                                self.tr("sources"),
                                self.tr("audio_mixer"),
                                self.tr("scene_transitions"),
                                self.tr("controls"),
                            );
                            ui.checkbox(&mut self.show_dock_scenes, l1);
                            ui.checkbox(&mut self.show_dock_sources, l2);
                            ui.checkbox(&mut self.show_dock_mixer, l3);
                            ui.checkbox(&mut self.show_dock_transitions, l4);
                            ui.checkbox(&mut self.show_dock_controls, l5);
                            ui.separator();
                            let lbl_live_feed = self.tr("live_feed");
                            ui.checkbox(&mut self.show_live_feed, lbl_live_feed);
                            let lbl_sb = self.tr("soundboard");
                            ui.checkbox(&mut self.show_soundboard, lbl_sb);
                        });
                        ui.menu_button(self.tr("tools"), |ui| {
                            if ui.button(self.tr("self_test")).clicked() {
                                self.show_selftest = true;
                                ui.close();
                            }
                            if ui.button(self.tr("hardware_probe")).clicked() {
                                self.probe = Some(probe::run());
                                self.settings_tab = SettingsTab::About;
                                self.show_settings = true;
                                ui.close();
                            }
                            if ui.button(self.tr("open_recordings")).clicked() {
                                open_folder(&self.profile.record_dir);
                                ui.close();
                            }
                            if ui.button(self.tr("refresh_devices")).clicked() {
                                self.refresh_devices();
                                ui.close();
                            }
                            if ui.button("Soundboard").clicked() {
                                self.show_soundboard = true;
                                ui.close();
                            }
                            let vw_label = format!(
                                "{} {}",
                                if self.profile.viewer_wishes { "[x]" } else { "[ ]" },
                                self.tr("viewer_wishes")
                            );
                            if ui.button(vw_label).clicked() {
                                self.profile.viewer_wishes = !self.profile.viewer_wishes;
                                self.notice = Some(
                                    if self.profile.viewer_wishes {
                                        self.tr2(
                                            "Viewer Wishes (local) on - standings from real gifts in Live Feed.",
                                            "Viewer Wishes (lokal) nyala - peringkat dari hadiah nyata di Live Feed.",
                                        )
                                    } else {
                                        self.tr2("Viewer Wishes off.", "Viewer Wishes mati.")
                                    }
                                    .into(),
                                );
                                ui.close();
                            }
                            if ui.button(self.tr("goody_bag")).clicked() {
                                self.show_goody_bag = true;
                                ui.close();
                            }
                            if ui.button(self.tr("live_summary")).clicked() {
                                self.show_live_summary = true;
                                ui.close();
                            }
                            if ui.button("AI Co-host").clicked() {
                                self.show_cohost = true;
                                ui.close();
                            }
                    if ui.button(self.tr("tutorial")).clicked() {
                                self.show_tutorial = true;
                                ui.close();
                            }
                            if ui.button(self.tr("extras")).clicked() {
                                self.show_extras = true;
                                ui.close();
                            }
                            if ui.button(self.tr("extension_hub")).clicked() {
                                self.show_extension_hub = true;
                                ui.close();
                            }
                            if ui.button(self.tr("camera_devices")).clicked() {
                                self.show_camera_devices = true;
                                ui.close();
                            }
                            if ui.button(self.tr2("Live Feed Settings", "Pengaturan Live Feed")).clicked() {
                                self.show_live_feed_settings = true;
                                ui.close();
                            }
                            if ui.button(self.tr("save_replay")).clicked() {
                                self.save_replay();
                                ui.close();
                            }
                            if ui.button(self.tr("welcome_lang_scale")).clicked() {
                                self.show_welcome = true;
                                ui.close();
                            }
                        });
                        ui.menu_button(self.tr("help"), |ui| {
                            if ui.button(self.tr("shortcuts")).clicked() {
                                self.show_shortcuts = true;
                                ui.close();
                            }
                            if ui.button(self.tr("about")).clicked() {
                                self.show_about = true;
                                ui.close();
                            }
                        });
                    });
                    // Narrow windows hide the quick bar; keep AI Co-host
                    // reachable from the menu bar there too.
                    if narrow_window {
                        let cohost_on = self.profile.cohost_enabled;
                        let cohost_btn = egui::Button::new(
                            egui::RichText::new("AI Co-host")
                                .color(egui::Color32::WHITE)
                                .strong(),
                        )
                        .fill(if cohost_on { GREEN } else { BLUE });
                        if ui.add(cohost_btn).clicked() {
                            self.show_cohost = true;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let name = self.profile.scenes[self.program_scene].name.clone();
                        ui.label(egui::RichText::new(name).color(DIM).size(12.0));
                        let (dot, label) = if stats.streaming {
                            (RED, "LIVE")
                        } else if stats.recording {
                            (AMBER, "REC")
                        } else {
                            (GREEN, self.tr2("Ready", "Siap"))
                        };
                        ui.label(egui::RichText::new(label).color(dot).size(12.0).strong());
                    });
                });
            });

        // ---------- quick bar (reference: Camera & Devices / Audio /
        // LIVE Widgets / Remote / Extension Hub / Tutorial / Docs) ----------
        if root_ui.available_width() >= 1180.0 {
        egui::Panel::top("quickbar")
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(6, 2)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    // AI Co-host first and highlighted: it must be findable
                    // at laptop widths, never buried in a menu.
                    let cohost_on = self.profile.cohost_enabled;
                    let cohost_btn = egui::Button::new(
                        egui::RichText::new(if cohost_on {
                            self.tr2("AI Co-host: ON", "AI Co-host: NYALA")
                        } else {
                            "AI Co-host"
                        })
                        .color(egui::Color32::WHITE)
                        .strong(),
                    )
                    .fill(if cohost_on { GREEN } else { BLUE });
                    if ui.add(cohost_btn).clicked() {
                        self.show_cohost = true;
                    }
                    if ui.button(self.tr("camera_devices")).clicked() {
                        self.show_camera_devices = true;
                    }
                    if ui.button(self.tr("audio")).clicked() {
                        self.settings_tab = SettingsTab::Audio;
                        self.show_settings = true;
                    }
                    // Same name as the dialog it opens (1.0.41).
                    if ui.button(self.tr2("Live Feed Settings / LIVE Widgets", "Pengaturan Live Feed / Widget LIVE")).clicked() {
                        self.show_live_feed_settings = true;
                    }
                    if ui.button(self.tr2("Extras & Remote", "Tambahan & Remote")).clicked() {
                        self.show_extras = true;
                    }
                    if ui.button(self.tr("extension_hub")).clicked() {
                        self.show_extension_hub = true;
                    }
                    if ui.button(self.tr("tutorial")).clicked() {
                        self.show_tutorial = true;
                    }
                    if ui.button(self.tr2("Docs", "Panduan")).clicked() {
                        open_url("https://github.com/0xAstrophile/AdiStudio#readme");
                    }
                });
            });
        }

        // ---------- status bar ----------
        egui::Panel::bottom("statusbar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 3)),
            )
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    if stats.streaming {
                        ui.label(
                            egui::RichText::new(format!(
                                "LIVE {}",
                                fmt_duration(stats.stream_secs)
                            ))
                            .color(RED)
                            .strong()
                            .size(12.0),
                        );
                        if self.pause_live {
                            ui.label(
                                egui::RichText::new("PAUSED (local)")
                                    .color(AMBER)
                                    .size(12.0),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(self.tr("offline"))
                                .color(DIM)
                                .size(12.0),
                        );
                    }
                    if stats.recording {
                        ui.label(
                            egui::RichText::new(format!("REC {}", fmt_duration(stats.record_secs)))
                                .color(RED)
                                .size(12.0),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.profile.memory_guard_enabled
                            && self.guard_state.level() != memguard::GuardLevel::Normal
                        {
                            ui.label(
                                egui::RichText::new(self.tr2(
                                    "RAM tight - preview lowered",
                                    "RAM ketat - pratinjau diturunkan",
                                ))
                                .color(AMBER)
                                .size(11.0),
                            )
                            .on_hover_text(memguard::describe(&self.mem_snapshot));
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {:.0} fps",
                                self.tr2("Preview", "Pratinjau"),
                                self.preview_fps
                            ))
                            .color(DIM)
                            .size(12.5),
                        )
                        .on_hover_text(self.tr2(
                            "Measured preview frame rate and AdiStudio CPU/RAM. Low preview fps with low CPU means the source itself (browser/game) is slow.",
                            "FPS pratinjau terukur + CPU/RAM AdiStudio. FPS pratinjau rendah tapi CPU rendah berarti sumbernya (browser/game) yang lambat.",
                        ));
                        ui.label(
                            egui::RichText::new(format!(
                                "{}x{} - {} FPS - {} kbps - {} {}",
                                self.profile.canvas_size().0,
                                self.profile.canvas_size().1,
                                self.profile.fps,
                                self.profile.video_bitrate_kbps + self.profile.audio_bitrate_kbps,
                                self.tr2("dropped", "frame terbuang"),
                                stats.dropped_frames
                            ))
                            .color(DIM)
                            .size(12.5),
                        )
                        .on_hover_text(self.tr2(
                            "Encoder/CPU/RAM detail: Tools > Self-Test.",
                            "Detail encoder/CPU/RAM: Tools > Cek Mandiri.",
                        ));
                        if stats.perf_level > 0 {
                            ui.label(
                                egui::RichText::new(self.tr2(
                                    "CPU saver ON (preview/effects eased first, audio full)",
                                    "Hemat CPU aktif (preview/efek diringankan dulu, audio tetap penuh)",
                                ))
                                .color(AMBER)
                                .size(11.5),
                            )
                            .on_hover_text(self.tr2(
                                "AdiStudio measured the CPU saturating and is shedding video frames in steps so audio stays smooth and lag does not pile up. It recovers by itself when there is headroom. Closing heavy apps (browser tabs) helps it recover faster.",
                                "AdiStudio mengukur CPU jenuh dan membuang frame video bertahap supaya audio tetap lancar dan lag tidak menumpuk. Pulih sendiri saat CPU longgar. Menutup aplikasi berat (tab browser) membantu pulih lebih cepat.",
                            ));
                        }
                        if (stats.streaming || stats.recording)
                            && !stats.encoder_name.is_empty()
                        {
                            // 1.0.40: the encoder actually encoding,
                            // exact MFT name from the engine (never
                            // the Settings probe guess). Amber +
                            // hover reason when it is a fallback.
                            let is_hw =
                                stats.encoder_name.contains("Media Foundation hardware");
                            let color = if is_hw {
                                GREEN
                            } else if stats.encoder_fallback_reason.is_some() {
                                AMBER
                            } else {
                                DIM
                            };
                            let hover = match &stats.encoder_fallback_reason {
                                Some(reason) => format!(
                                    "{}: {reason}",
                                    self.tr2(
                                        "Software fallback because the hardware encoder could not be used",
                                        "Cadangan software karena encoder hardware tidak bisa dipakai",
                                    )
                                ),
                                None if is_hw => self
                                    .tr2(
                                        "Hardware encoder is encoding (GPU), CPU stays free for the stage.",
                                        "Encoder hardware yang encode (GPU), CPU bebas untuk stage.",
                                    )
                                    .to_string(),
                                None => self
                                    .tr2(
                                        "Software encoder chosen in Settings > Output.",
                                        "Encoder software dipilih di Pengaturan > Output.",
                                    )
                                    .to_string(),
                            };
                            ui.label(
                                egui::RichText::new(format!(
                                    "Encoder: {}",
                                    stats.encoder_name
                                ))
                                .color(color)
                                .size(11.5),
                            )
                            .on_hover_text(hover);
                        }
                        if stats.streaming {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} kbps - antre RTMP {} KB - video dibuang {} - audio putus {}",
                                    stats.stream_bitrate_kbps,
                                    stats.rtmp_queue_kb,
                                    stats.rtmp_dropped_video,
                                    stats.tts_underruns
                                ))
                                .color(GREEN)
                                .size(11.5),
                            )
                            .on_hover_text(self.tr2(
                                "Real send bitrate, RTMP queue backlog, video frames dropped to protect audio, and TTS audio underruns. Audio is digital (TTS to mixer to RTMP), no microphone needed.",
                                "Bitrate kirim asli, antrean RTMP, frame video yang dibuang demi audio, dan audio TTS yang putus. Audio digital (TTS ke mixer ke RTMP), tanpa mikrofon.",
                            ));
                        }
                    });
                });
            });

        // ---------- bottom docks ----------
        let dock_visible = [
            self.show_dock_scenes,
            self.show_dock_sources,
            self.show_dock_mixer,
            self.show_dock_transitions,
            self.show_dock_controls,
        ];
        if dock_visible.iter().any(|v| *v) {
        egui::Panel::bottom("docks")
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::same(4)),
            )
            .default_size(220.0)
            .size_range(180.0..=300.0)
            .resizable(true)
            .show(root_ui, |ui| {
                let area = ui.available_rect_before_wrap();
                let base = [0.16f32, 0.24, 0.26, 0.13, 0.21];
                let total: f32 = base
                    .iter()
                    .zip(dock_visible.iter())
                    .filter(|(_, v)| **v)
                    .map(|(f, _)| *f)
                    .sum();
                let gaps = dock_visible.iter().filter(|v| **v).count().saturating_sub(1) as f32 * 4.0;
                let usable = (area.width() - gaps).max(0.0);
                let mut x = area.min.x;
                for (i, frac) in base.iter().enumerate() {
                    if !dock_visible[i] {
                        continue;
                    }
                    let w = usable * frac / total;
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(x, area.min.y),
                        egui::vec2(w, area.height()),
                    );
                    x += w + 4.0;
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.set_clip_rect(rect);
                    panel_frame().show(&mut child, |ui| {
                        ui.set_max_width((w - 12.0).max(0.0));
                        // Scroll instead of clipping when content is
                        // taller than the dock (small laptop, warnings).
                        egui::ScrollArea::vertical()
                            .id_salt(("dock", i))
                            .auto_shrink([false, false])
                            .show(ui, |ui| match i {
                                0 => self.dock_scenes(ui),
                                1 => self.dock_sources(ui),
                                2 => self.dock_mixer(ui),
                                3 => self.dock_transitions(ui),
                                _ => self.dock_controls(ui, &stats),
                            });
                    });
                }
            });
        }

        // ---------- central ----------
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(root_ui, |ui| {
                let avail = ui.available_rect_before_wrap();
                let toolbar_h = if self.selected_source.is_some() { 56.0 } else { 30.0 };
                let main_rect = egui::Rect::from_min_size(
                    avail.min,
                    egui::vec2(avail.width(), avail.height() - toolbar_h),
                );
                let feed_w = if self.show_live_feed {
                    if main_rect.width() < 1150.0 { 240.0 } else { 288.0 }
                } else {
                    0.0
                };
                let canvas_area = egui::Rect::from_min_size(
                    main_rect.min,
                    egui::vec2(main_rect.width() - feed_w - 4.0, main_rect.height()),
                );
                if self.studio_mode {
                    let half = (canvas_area.width() - 70.0) / 2.0;
                    let preview_rect = egui::Rect::from_min_size(
                        canvas_area.min,
                        egui::vec2(half, canvas_area.height() - 22.0),
                    );
                    let program_rect = egui::Rect::from_min_size(
                        egui::pos2(canvas_area.min.x + half + 70.0, canvas_area.min.y),
                        egui::vec2(half, canvas_area.height() - 22.0),
                    );
                    ui.painter().text(
                        preview_rect.min + egui::vec2(4.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        "Preview",
                        egui::FontId::proportional(12.0),
                        DIM,
                    );
                    ui.painter().text(
                        program_rect.min + egui::vec2(4.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        "Program",
                        egui::FontId::proportional(12.0),
                        RED,
                    );
                    let preview_idx = self.profile.active_scene;
                    let program_idx = self.program_scene;
                    let orient = self.profile.orientation;
                    self.canvas(ui, preview_rect, preview_idx, 0, true, orient);
                    self.canvas(ui, program_rect, program_idx, 1, false, orient);
                    let btn_rect = egui::Rect::from_center_size(
                        egui::pos2(canvas_area.min.x + half + 35.0, canvas_area.center().y),
                        egui::vec2(64.0, 34.0),
                    );
                    if ui
                        .put(btn_rect, egui::Button::new("Transition").fill(BLUE))
                        .clicked()
                    {
                        self.transition();
                    }
                } else if self.double_layout {
                    // Double Layout: same scene previewed in landscape and
                    // portrait side by side. Output stays the selected
                    // orientation (see AUDIT.md deviation note).
                    let idx = self.profile.active_scene;
                    let land_w = canvas_area.width() * 0.62;
                    let land_rect = egui::Rect::from_min_size(
                        canvas_area.min,
                        egui::vec2(land_w, canvas_area.height() - 22.0),
                    );
                    let port_rect = egui::Rect::from_min_size(
                        egui::pos2(canvas_area.min.x + land_w + 6.0, canvas_area.min.y),
                        egui::vec2(
                            canvas_area.width() - land_w - 6.0,
                            canvas_area.height() - 22.0,
                        ),
                    );
                    self.canvas(ui, land_rect, idx, 0, true, Orientation::Landscape);
                    self.canvas(ui, port_rect, idx, 1, false, Orientation::Portrait);
                    ui.painter().text(
                        land_rect.min + egui::vec2(4.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        "Landscape",
                        egui::FontId::proportional(12.0),
                        DIM,
                    );
                    ui.painter().text(
                        port_rect.min + egui::vec2(4.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        "Portrait",
                        egui::FontId::proportional(12.0),
                        DIM,
                    );
                } else {
                    let idx = self.profile.active_scene;
                    let orient = self.profile.orientation;
                    self.canvas(ui, canvas_area, idx, 0, true, orient);
                }
                if self.show_live_feed {
                    let feed_rect = egui::Rect::from_min_size(
                        egui::pos2(main_rect.max.x - feed_w, main_rect.min.y),
                        egui::vec2(feed_w, main_rect.height()),
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(feed_rect), |ui| {
                        self.live_feed(ui, &stats);
                    });
                }
                // zoom + readout row + source toolbar
                let toolbar_rect = egui::Rect::from_min_size(
                    egui::pos2(avail.min.x, avail.max.y - toolbar_h),
                    egui::vec2(avail.width(), toolbar_h),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(toolbar_rect), |ui| {
                    self.source_toolbar(ui);
                });
            });

        self.dialogs(ctx, &stats);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.demo {
            save_profile(&self.profile);
        }
        self.providers.stop_all();
        if let Some(cap) = self.audio_capture.take() {
            cap.stop();
        }
    }
}

impl AdiStudio {
    fn push_undo(&mut self) {
        self.undo_stack.push(self.profile.clone());
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }
    fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.profile.clone());
            self.profile = prev;
            self.program_scene = self.profile.active_scene;
            self.sync_providers();
        }
    }
    fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.profile.clone());
            self.profile = next;
            self.program_scene = self.profile.active_scene;
            self.sync_providers();
        }
    }
    fn add_scene(&mut self) {
        self.push_undo();
        let n = self.profile.scenes.len() + 1;
        let mut scene = model::Scene {
            name: format!("Scene {n}"),
            sources: vec![],
        };
        let mut bg = self.profile.new_source(SourceKind::Color);
        bg.name = "Background".into();
        scene.sources.push(bg);
        self.profile.scenes.push(scene);
        let idx = self.profile.scenes.len() - 1;
        self.switch_scene(idx);
    }
    fn duplicate_scene(&mut self) {
        self.push_undo();
        let mut scene = self.active_scene().clone();
        scene.name = format!("{} Copy", scene.name);
        for src in scene.sources.iter_mut() {
            src.id = self.profile.next_id;
            self.profile.next_id += 1;
        }
        self.profile.scenes.push(scene);
        let idx = self.profile.scenes.len() - 1;
        self.switch_scene(idx);
        self.sync_providers();
    }
    fn delete_scene(&mut self) {
        self.push_undo();
        if self.profile.scenes.len() <= 1 {
            self.notice = Some("At least one scene is required.".into());
            return;
        }
        let idx = self.profile.active_scene;
        self.profile.scenes.remove(idx);
        let new_idx = idx.min(self.profile.scenes.len() - 1);
        self.program_scene = self.program_scene.min(self.profile.scenes.len() - 1);
        self.switch_scene(new_idx);
        self.sync_providers();
    }
    fn open_add_source(&mut self) {
        self.add_name = self.add_kind.label().to_string();
        self.add_device_id = match self.add_kind {
            SourceKind::DisplayCapture => capture::list_monitors()
                .first()
                .map(|d| d.id.clone())
                .unwrap_or_default(),
            SourceKind::WindowCapture | SourceKind::GameCapture => capture::list_windows()
                .first()
                .map(|d| d.id.clone())
                .unwrap_or_default(),
            SourceKind::Camera => capture::list_cameras()
                .first()
                .map(|d| d.id.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };
        self.show_add_source = true;
    }
    fn duplicate_source(&mut self) {
        if self.selected().is_none() {
            self.notice = Some(
                self.tr2("Pick a source first to duplicate it.", "Pilih sumber dulu untuk menduplikatnya.")
                    .into(),
            );
            return;
        }
        self.push_undo();
        if let Some(src) = self.selected().cloned() {
            let mut copy = src;
            copy.id = self.profile.next_id;
            self.profile.next_id += 1;
            copy.name = format!("{} Copy", copy.name);
            copy.x = (copy.x + 0.03).min(0.95);
            copy.y = (copy.y + 0.03).min(0.95);
            let id = copy.id;
            self.active_scene_mut().sources.push(copy);
            self.selected_source = Some(id);
            self.sync_providers();
        }
    }
    fn delete_source(&mut self) {
        if self.selected_source.is_none() {
            self.notice = Some(
                self.tr2("Pick a source first to delete it.", "Pilih sumber dulu untuk menghapusnya.")
                    .into(),
            );
            return;
        }
        self.push_undo();
        if let Some(id) = self.selected_source {
            self.active_scene_mut().sources.retain(|s| s.id != id);
            self.selected_source = None;
            self.sync_providers();
        }
    }
    fn refresh_devices(&mut self) {
        self.probe = Some(probe::run());
        self.sync_providers();
        self.restart_audio();
        self.notice = Some(self.tr2("Devices refreshed.", "Perangkat disegarkan.").into());
    }

    fn dock_scenes(&mut self, ui: &mut egui::Ui) {
        dock_header(ui, self.tr("scenes"));
        ui.horizontal(|ui| {
            for (orient, label) in [
                (Orientation::Landscape, self.tr2("Landscape 16:9", "Mendatar 16:9")),
                (Orientation::Portrait, self.tr2("Portrait 9:16", "Tegak 9:16")),
            ] {
                let active = self.profile.orientation == orient;
                let btn = egui::Button::new(
                    egui::RichText::new(label)
                        .size(11.5)
                        .color(if active { egui::Color32::WHITE } else { TEXT }),
                )
                .fill(if active { SELECT_TINT } else { PANEL2 });
                if ui.add(btn).clicked() {
                    self.profile.orientation = orient;
                }
            }
        });
        ui.add_space(2.0);
        let names: Vec<String> = self.profile.scenes.iter().map(|s| s.name.clone()).collect();
        egui::ScrollArea::vertical()
            .id_salt("scenes")
            .max_height(64.0)
            .show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    let is_preview = i == self.profile.active_scene;
                    let is_program = i == self.program_scene;
                    let label = if self.studio_mode && is_program {
                        format!("> {name}")
                    } else {
                        name.clone()
                    };
                    let btn = egui::Button::new(
                        egui::RichText::new(label)
                            .size(12.0)
                            .color(if is_preview { egui::Color32::WHITE } else { TEXT }),
                    )
                    .fill(if is_preview { SELECT_TINT } else { PANEL2 });
                    if ui.add_sized([ui.available_width(), 22.0], btn).clicked() {
                        self.switch_scene(i);
                    }
                }
            });
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Plus, self.tr2("Add scene", "Tambah scene"), false).clicked() {
                self.add_scene();
            }
            if icon_button(ui, Icon::Trash, self.tr2("Delete scene", "Hapus scene"), false).clicked() {
                self.delete_scene();
            }
            if icon_button(ui, Icon::Up, self.tr2("Move scene up", "Naikkan scene"), false).clicked() {
                let i = self.profile.active_scene;
                if i > 0 {
                    self.profile.scenes.swap(i, i - 1);
                    self.profile.active_scene = i - 1;
                    if self.program_scene == i {
                        self.program_scene = i - 1;
                    } else if self.program_scene == i - 1 {
                        self.program_scene = i;
                    }
                }
            }
            if icon_button(ui, Icon::Down, self.tr2("Move scene down", "Turunkan scene"), false).clicked() {
                let i = self.profile.active_scene;
                if i + 1 < self.profile.scenes.len() {
                    self.profile.scenes.swap(i, i + 1);
                    self.profile.active_scene = i + 1;
                    if self.program_scene == i {
                        self.program_scene = i + 1;
                    } else if self.program_scene == i + 1 {
                        self.program_scene = i;
                    }
                }
            }
            if ui
                .button(self.tr2("Import", "Impor"))
                .on_hover_text(self.tr2("Import profile / scene collection", "Impor profil / koleksi scene"))
                .clicked()
            {
                self.show_import = true;
            }
        });
        let dbl = egui::Button::new(
            egui::RichText::new(self.tr2("Double Layout 16:9 + 9:16", "Tampilan Ganda 16:9 + 9:16"))
                .size(11.5)
                .color(if self.double_layout {
                    egui::Color32::WHITE
                } else {
                    TEXT
                }),
        )
        .fill(if self.double_layout { SELECT_TINT } else { PANEL2 });
        if ui
            .add_sized([ui.available_width(), 22.0], dbl)
            .on_hover_text(self.tr2(
                "Preview both orientations; output stays the selected one (Dual Output in Settings > Output streams both).",
                "Pratinjau dua orientasi; output tetap yang dipilih (Output Ganda di Pengaturan > Output menyiarkan keduanya).",
            ))
            .clicked()
        {
            self.double_layout = !self.double_layout;
        }
        for (label, hover, portrait) in [
            (
                self.tr2("Template: Camera over Game", "Template: Kamera di Atas Game"),
                self.tr2(
                    "Replaces this scene: camera on top, gameplay below. Ctrl+Z undoes.",
                    "Mengganti scene ini: kamera di atas, gameplay di bawah. Ctrl+Z membatalkan.",
                ),
                true,
            ),
            (
                self.tr2("Template: Camera in Corner", "Template: Kamera di Pojok"),
                self.tr2(
                    "Replaces this scene: gameplay full, camera in corner. Ctrl+Z undoes.",
                    "Mengganti scene ini: gameplay penuh, kamera di pojok. Ctrl+Z membatalkan.",
                ),
                false,
            ),
        ] {
            let btn = egui::Button::new(egui::RichText::new(label).size(11.5));
            if ui
                .add_sized([ui.available_width(), 22.0], btn)
                .on_hover_text(hover)
                .clicked()
            {
                self.apply_template(portrait);
            }
        }
    }

    fn apply_template(&mut self, portrait: bool) {
        // Template replaces the scene: keep an undo point first.
        self.push_undo();
        self.profile.orientation = if portrait {
            Orientation::Portrait
        } else {
            Orientation::Landscape
        };
        let scene = self.active_scene_mut();
        let mut next_id = scene.sources.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let mut mk = |kind: SourceKind, name: &str, x: f32, y: f32, w: f32, h: f32| {
            let mut src = Source::new(next_id, kind, next_id as usize);
            next_id += 1;
            src.name = name.into();
            src.x = x;
            src.y = y;
            src.w = w;
            src.h = h;
            src
        };
        scene.sources = if portrait {
            vec![
                mk(SourceKind::GameCapture, "Gameplay", 0.0, 0.34, 1.0, 0.66),
                mk(SourceKind::Camera, "Camera", 0.0, 0.0, 1.0, 0.34),
            ]
        } else {
            vec![
                mk(SourceKind::GameCapture, "Gameplay", 0.0, 0.0, 1.0, 1.0),
                mk(SourceKind::Camera, "Camera", 0.72, 0.66, 0.28, 0.34),
            ]
        };
        self.selected_source = scene.sources.last().map(|s| s.id);
        self.sync_providers();
        self.notice =
            Some(
                self.tr2(
                    "Template applied. Pick the game window and camera in Properties. Ctrl+Z undoes.",
                    "Template dipakai. Pilih window game dan kamera di Properti. Ctrl+Z membatalkan.",
                )
                .into(),
            );
    }

    fn dock_sources(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            dock_header(ui, self.tr("sources"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(self.profile.orientation.label())
                        .size(10.5)
                        .color(DIM),
                );
            });
        });
        let search_hint = self.tr2("Search sources...", "Cari sumber...");
        ui.add(
            egui::TextEdit::singleline(&mut self.source_search)
                .hint_text(search_hint)
                .desired_width(ui.available_width()),
        );
        let query = self.source_search.to_lowercase();
        let sources: Vec<Source> = self
            .active_scene()
            .sources
            .iter()
            .filter(|src| query.is_empty() || src.name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("sources")
            .max_height(104.0)
            .show(ui, |ui| {
                for src in sources.iter().rev() {
                    ui.horizontal(|ui| {
                        if icon_button(
                            ui,
                            if src.visible { Icon::Eye } else { Icon::EyeOff },
                            self.tr2("Show/hide", "Tampil/sembunyi"),
                            !src.visible,
                        )
                        .clicked()
                        {
                            if let Some(s) = self
                                .active_scene_mut()
                                .sources
                                .iter_mut()
                                .find(|s| s.id == src.id)
                            {
                                s.visible = !s.visible;
                            }
                        }
                        if icon_button(
                            ui,
                            if src.locked { Icon::Lock } else { Icon::Unlock },
                            self.tr2("Lock/unlock position", "Kunci/buka posisi"),
                            src.locked,
                        )
                        .clicked()
                        {
                            if let Some(s) = self
                                .active_scene_mut()
                                .sources
                                .iter_mut()
                                .find(|s| s.id == src.id)
                            {
                                s.locked = !s.locked;
                            }
                        }
                        let selected = self.selected_source == Some(src.id);
                        let label = format!("{} {}", src.kind.icon(), src.name);
                        let btn = egui::Button::new(
                            egui::RichText::new(label)
                                .size(12.0)
                                .color(if selected { egui::Color32::WHITE } else { TEXT }),
                        )
                        .fill(if selected { SELECT_TINT } else { PANEL2 });
                        if ui.add_sized([ui.available_width(), 22.0], btn).clicked() {
                            self.selected_source = Some(src.id);
                        }
                    });
                }
            });
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Plus, self.tr2("Add source", "Tambah sumber"), false).clicked() {
                self.open_add_source();
            }
            if icon_button(ui, Icon::Trash, self.tr2("Delete source", "Hapus sumber"), false).clicked() {
                self.delete_source();
            }
            if icon_button(ui, Icon::Gear, self.tr2("Properties", "Properti"), false).clicked() {
                if self.selected_source.is_some() {
                    self.show_properties = true;
                } else {
                    self.notice = Some(
                        self.tr2(
                            "Pick a source first, then Properties.",
                            "Pilih sumber dulu, baru Properti.",
                        )
                        .into(),
                    );
                }
            }
            if icon_button(ui, Icon::Up, self.tr2("Bring forward", "Naikkan lapisan"), false).clicked() {
                self.move_source(1);
            }
            if icon_button(ui, Icon::Down, self.tr2("Send backward", "Turunkan lapisan"), false).clicked() {
                self.move_source(-1);
            }
        });
    }

    fn move_source(&mut self, dir: i32) {
        let Some(id) = self.selected_source else {
            return;
        };
        let scene = self.active_scene_mut();
        if let Some(pos) = scene.sources.iter().position(|s| s.id == id) {
            let new = pos as i32 + dir;
            if new >= 0 && (new as usize) < scene.sources.len() {
                scene.sources.swap(pos, new as usize);
            }
        }
    }

    fn dock_mixer(&mut self, ui: &mut egui::Ui) {
        dock_header(ui, self.tr("audio_mixer"));
        self.mixer_channel(ui, self.tr2("Desktop Audio", "Suara Komputer"), false);
        ui.add_space(4.0);
        self.mixer_channel(ui, self.tr2("Microphone", "Mikrofon"), true);
    }

    fn dock_transitions(&mut self, ui: &mut egui::Ui) {
        dock_header(ui, self.tr("scene_transitions"));
        egui::ComboBox::from_id_salt("transition")
            .selected_text(self.profile.transition.label())
            .show_ui(ui, |ui| {
                for t in TransitionKind::all() {
                    ui.selectable_value(&mut self.profile.transition, t, t.label());
                }
            });
        ui.add_space(4.0);
        ui.label(egui::RichText::new(self.tr2("Duration", "Durasi")).size(11.5).color(DIM));
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.profile.transition_ms)
                    .range(0..=2000)
                    .speed(10),
            );
            ui.label(egui::RichText::new("ms").size(11.5).color(DIM));
        });
        ui.add_space(6.0);
        hint_text(
            ui,
            self.tr2(
                "Felt in Studio Mode and on the LIVE output when switching scenes.",
                "Terasa di Mode Studio dan output LIVE saat ganti scene.",
            ),
        );
    }

    fn dock_controls(&mut self, ui: &mut egui::Ui, stats: &engine::EngineStats) {
        dock_header(ui, self.tr("controls"));
        let stream_label = if stats.stream_reconnecting {
            // Honest status, click still stops (streaming stays true).
            if stats.stream_stage.is_empty() {
                self.tr2("Reconnecting... (click to stop)", "Menyambung ulang... (klik untuk berhenti)").into()
            } else {
                stats.stream_stage.clone()
            }
        } else if stats.stream_connecting {
            if stats.stream_stage.is_empty() {
                self.tr2("Connecting...", "Menghubungkan...").into()
            } else {
                stats.stream_stage.clone()
            }
        } else if stats.streaming {
            format!(
                "{} {}",
                self.tr2("Stop Streaming", "Akhiri LIVE"),
                fmt_duration(stats.stream_secs)
            )
        } else {
            self.tr2("Start Streaming", "Mulai LIVE").into()
        };
        if ui
            .add_sized(
                [ui.available_width(), 38.0],
                egui::Button::new(
                    egui::RichText::new(stream_label)
                        .color(egui::Color32::WHITE)
                        .strong(),
                )
                .fill(RED),
            )
            .clicked()
        {
            self.toggle_stream();
        }
        if !stats.streaming {
            // One calm line, clickable: who you will go LIVE as.
            let (chip, go_signin) = match &self.session {
                Some(sess) if sess.is_logged_in() => (
                    format!(
                        "{}: @{}",
                        self.tr2("LIVE as", "LIVE sebagai"),
                        sess.username
                    ),
                    false,
                ),
                _ => (
                    self.tr2("Not signed in - click to sign in", "Belum login - klik untuk masuk")
                        .into(),
                    true,
                ),
            };
            if ui
                .add(
                    egui::Label::new(egui::RichText::new(chip).size(11.5).color(BLUE_TEXT))
                        .sense(egui::Sense::click()),
                )
                .on_hover_text(self.tr2(
                    "Title/category are set in Manage Broadcast; no manual stream key needed.",
                    "Judul/kategori diatur di Atur Siaran; tidak perlu stream key manual.",
                ))
                .clicked()
            {
                if go_signin {
                    self.show_signin = true;
                } else {
                    self.show_manage_broadcast = true;
                }
            }
        }
        if self.room_ready && !stats.streaming {
            ui.label(
                egui::RichText::new(self.tr2(
                    "✓ Room ready — press Go LIVE",
                    "✓ Room siap — tekan Mulai LIVE",
                ))
                .color(GREEN)
                .strong()
                .size(12.0),
            );
        }
        ui.horizontal(|ui| {
            if ui
                .add_sized(
                    [ui.available_width() * 0.58, 22.0],
                    egui::Button::new(self.tr2("Manage Broadcast", "Atur Siaran")),
                )
                .clicked()
            {
                self.show_manage_broadcast = true;
            }
            let pause_label = if self.pause_live {
                self.tr2("Resume", "Lanjutkan")
            } else {
                self.tr2("Pause Screen", "Jeda Tampilan")
            };
            let btn = egui::Button::new(
                egui::RichText::new(pause_label).color(if self.pause_live {
                    ON_AMBER
                } else {
                    TEXT
                }),
            )
            .fill(if self.pause_live { AMBER } else { PANEL2 });
            let resp = ui.add_enabled_ui(stats.streaming, |ui| {
                ui.add_sized([ui.available_width(), 22.0], btn)
            });
            if resp
                .inner
                .on_hover_text(self.tr2(
                    "Viewers see a pause screen; the LIVE itself keeps running. Only while LIVE.",
                    "Penonton lihat layar jeda; LIVE-nya tetap jalan. Hanya saat LIVE.",
                ))
                .clicked()
            {
                self.pause_live = !self.pause_live;
            }
        });
        let rec_label = if stats.recording {
            format!(
                "{} {}",
                self.tr2("Stop Recording", "Stop Rekaman"),
                fmt_duration(stats.record_secs)
            )
        } else {
            self.tr2("Start Recording", "Mulai Rekaman").into()
        };
        if ui
            .add_sized(
                [ui.available_width(), 32.0],
                egui::Button::new(egui::RichText::new(rec_label).strong().size(13.5)),
            )
            .clicked()
        {
            self.toggle_record();
        }
        ui.horizontal(|ui| {
            let studio_btn = egui::Button::new(
                egui::RichText::new(self.tr2("Studio Mode", "Mode Studio")).color(
                    if self.studio_mode {
                        egui::Color32::WHITE
                    } else {
                        TEXT
                    },
                ),
            )
            .fill(if self.studio_mode { SELECT_TINT } else { PANEL2 });
            if ui
                .add_sized([ui.available_width() * 0.52, 22.0], studio_btn)
                .clicked()
            {
                self.studio_mode = !self.studio_mode;
                if !self.studio_mode {
                    self.program_scene = self.profile.active_scene;
                }
            }
            if ui
                .add_sized([ui.available_width(), 22.0], egui::Button::new(self.tr("settings")))
                .clicked()
            {
                self.show_settings = true;
            }
        });
        ui.horizontal(|ui| {
            let account_label = match &self.session {
                Some(sess) if sess.is_logged_in() => {
                    if sess.username.is_empty() {
                        "Account".into()
                    } else {
                        format!("@{}", sess.username)
                    }
                }
                _ => self.tr2("Sign In", "Masuk").into(),
            };
            if ui
                .add_sized(
                    [ui.available_width() * 0.52, 22.0],
                    egui::Button::new(account_label),
                )
                .clicked()
            {
                if self
                    .session
                    .as_ref()
                    .map(|s| s.is_logged_in())
                    .unwrap_or(false)
                {
                    self.show_account = true;
                } else {
                    self.show_signin = true;
                }
            }
            if ui
                .add_sized([ui.available_width(), 22.0], egui::Button::new(self.tr2("Boost (Promote)", "Boost (Promosi)")))
                .clicked()
            {
                self.show_boost = true;
            }
        });
        ui.horizontal(|ui| {
            let vcam_label = if vcam::is_enabled() {
                self.tr2("Virtual Cam: Off", "Kamera Virtual: Matikan")
            } else {
                self.tr2("Virtual Cam: On", "Kamera Virtual: Nyalakan")
            };
            if ui
                .add_sized(
                    [ui.available_width() * 0.62, 22.0],
                    egui::Button::new(vcam_label),
                )
                .clicked()
            {
                if vcam::is_enabled() {
                    vcam::stop();
                    self.profile.virtual_camera = false;
                    self.notice = Some("Virtual camera stopped.".into());
                } else {
                    match vcam::start() {
                        Ok(msg) => {
                            self.profile.virtual_camera = true;
                            self.notice = Some(msg);
                        }
                        Err(e) => self.notice = Some(e),
                    }
                }
            }
            if ui
                .add_sized(
                    [ui.available_width(), 22.0],
                    egui::Button::new(self.tr2("Refresh", "Segarkan")),
                )
                .on_hover_text(self.tr2("Refresh devices", "Segarkan perangkat"))
                .clicked()
            {
                self.refresh_devices();
            }
        });
    }

    fn live_feed(&mut self, ui: &mut egui::Ui, stats: &engine::EngineStats) {
        panel_frame().show(ui, |ui| {
            ui.set_min_height(ui.available_height() - 12.0);
            ui.horizontal(|ui| {
                let dot = if stats.streaming { GREEN } else { DIM };
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.0, dot);
                ui.label(egui::RichText::new("Live Feed").color(TEXT).strong().size(14.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(self.tr("settings")).clicked() {
                        self.show_live_feed_settings = true;
                    }
                    if ui
                        .button(self.tr2("Stats Window", "Jendela Statistik"))
                        .on_hover_text(self.tr2(
                            "Separate window with stream stats (chat stays here)",
                            "Jendela terpisah berisi statistik stream (chat tetap di sini)",
                        ))
                        .clicked()
                    {
                        self.live_feed_popout = true;
                    }
                });
            });
            {
                // Counters on their own line: full words never truncate
                // against the Stats/Settings buttons.
                let st = self.live.state.lock().unwrap();
                let gifts = st.events.iter().filter(|e| e.kind == "gift").count();
                ui.label(
                    egui::RichText::new(format!(
                        "{} {} - {} {} - {} {}",
                        self.tr2("Viewers", "Penonton"),
                        st.viewers,
                        self.tr2("Likes", "Suka"),
                        st.likes,
                        self.tr2("Gifts", "Hadiah"),
                        gifts
                    ))
                    .size(11.5)
                    .color(DIM),
                );
            }
            ui.separator();
            let live_state = self.live.state.lock().unwrap();
            let connected = live_state.connected;
            let live_status = live_state.status.clone();
            let events: Vec<platform::LiveEvent> = live_state.events.clone();
            drop(live_state);
            // One status line only; detailed numbers live in the
            // header counters, status bar and Diagnostics.
            ui.horizontal(|ui| {
                let (txt, col) = if stats.streaming {
                    (
                        format!("LIVE {}", fmt_duration(stats.stream_secs)),
                        RED,
                    )
                } else if stats.recording {
                    (
                        format!(
                            "{} {}",
                            self.tr2("Recording", "Merekam"),
                            fmt_duration(stats.record_secs)
                        ),
                        AMBER,
                    )
                } else {
                    (self.tr2("Offline", "Belum LIVE").into(), DIM)
                };
                ui.label(egui::RichText::new(txt).size(12.0).color(col).strong());
                if stats.streaming {
                    ui.label(
                        egui::RichText::new(format!("{} kbps", stats.stream_bitrate_kbps))
                            .size(11.5)
                            .color(DIM),
                    );
                }
            });
            if let Some(err) = &stats.last_error {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(err).size(11.5).color(AMBER));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let lbl_alert = self.tr2("Gift/Follow Alerts", "Alert Hadiah/Follow");
                ui.checkbox(&mut self.profile.alert_box, lbl_alert);
                let lbl_vw = self.tr2("Viewer Wishes (local)", "Viewer Wishes (lokal)");
                ui.checkbox(&mut self.profile.viewer_wishes, lbl_vw);
            });
            ui.horizontal(|ui| {
                if connected {
                    if ui.button(self.tr2("Disconnect Chat & Gifts", "Putuskan Chat & Hadiah")).clicked() {
                        self.live.disconnect();
                    }
                } else if ui.button(self.tr2("Connect Chat & Gifts", "Sambungkan Chat & Hadiah")).clicked() {
                    match &self.session {
                        Some(sess) if sess.is_logged_in() => {
                            self.live.connect(sess.clone(), sess.username.clone());
                        }
                        _ => {
                            self.show_signin = true;
                            self.notice = Some(
                                "Sign in with your own account first to connect Live Feed.".into(),
                            );
                        }
                    }
                }
            });
            if !live_status.is_empty() {
                // Full width + wrapping: the exact cause must
                // never be truncated next to the button.
                ui.label(egui::RichText::new(&live_status).size(10.5).color(AMBER));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (value, label) in [
                    ("all", self.tr2("All", "Semua")),
                    ("chat", "Chat"),
                    ("gifts", self.tr2("Gifts", "Hadiah")),
                    ("activity", self.tr2("Activity", "Aktivitas")),
                ] {
                    if ui
                        .selectable_label(self.profile.live_feed_filter == value, label)
                        .clicked()
                    {
                        self.profile.live_feed_filter = value.to_string();
                    }
                }
            });
            ui.label(egui::RichText::new(self.tr2("Chat / gifts / follows", "Chat / hadiah / follow")).size(11.0).color(DIM).strong());
            egui::ScrollArea::vertical()
                .id_salt("live_events")
                .max_height((ui.available_height() - 92.0).max(80.0))
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if events.is_empty() && stats.events.is_empty() {
                        ui.label(
                            egui::RichText::new(self.tr2("No chat yet. Sign in, go LIVE, then Connect Chat & Gifts.", "Belum ada chat. Masuk, mulai LIVE, lalu Sambungkan Chat & Hadiah."))
                                .size(11.5)
                                .color(DIM),
                        );
                    }
                    for ev in &stats.events {
                        ui.label(egui::RichText::new(ev).size(11.0).color(DIM));
                    }
                    for ev in events.iter().filter(|ev| {
                        extras::live_feed_filter_matches(
                            &self.profile.live_feed_filter,
                            &ev.kind,
                            self.profile.live_feed_show_join,
                        )
                    }) {
                        let (color, prefix) = match ev.kind.as_str() {
                            "gift" => (AMBER, "Gift"),
                            "follow" => (GREEN, "Follow"),
                            "join" => (DIM, "Join"),
                            "system" => (DIM, "System"),
                            _ => (TEXT, "Chat"),
                        };
                        ui.label(
                            egui::RichText::new(format!("[{prefix}] {}: {}", ev.user, ev.text))
                                .size(self.profile.live_feed_font_px)
                                .color(color),
                        );
                    }
                    if self.profile.viewer_wishes {
                        // Local Viewer Wishes standings from real gift
                        // events (gift_id/count/diamonds from the wire).
                        // No public endpoint publishes the official
                        // viewer gift bar, so this is labelled local.
                        let mut options: Vec<platform::WishOption> = Vec::new();
                        for e in events.iter().filter(|e| e.kind == "gift" && e.gift_id != 0) {
                            if !options.iter().any(|o| o.gift_id == e.gift_id) && options.len() < 6 {
                                options.push(platform::WishOption {
                                    label: e.text.clone(),
                                    gift_id: e.gift_id,
                                    gift_name: e.text.clone(),
                                });
                            }
                        }
                        if options.len() >= 2 {
                            let layout = platform::recommended_wish_layout(
                                self.profile.orientation == Orientation::Landscape,
                                false,
                            );
                            if let Ok(wishes) =
                                platform::wishes_from_events(options, layout, &events)
                            {
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Viewer Wishes (local, from real gifts)")
                                        .size(11.0)
                                        .color(AMBER)
                                        .strong(),
                                );
                                for st in wishes.leaderboard() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} - {} pts ({} gifts)",
                                            st.label, st.points, st.gift_count
                                        ))
                                        .size(11.5)
                                        .color(TEXT),
                                    );
                                }
                            }
                        }
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let resp = ui.add_sized(
                    [ui.available_width() - 64.0, 24.0],
                    egui::TextEdit::singleline(&mut self.chat_input)
                        .hint_text(if self.language_id {
                            "Katakan sesuatu..."
                        } else {
                            "Say something..."
                        }),
                );
                let send = ui.button(self.tr2("Send", "Kirim")).clicked()
                    || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if send && !self.chat_input.trim().is_empty() {
                    let text = self.chat_input.trim().to_owned();
                    match &self.session {
                        Some(sess) if sess.is_logged_in() => {
                            let room_id = self.live.state.lock().unwrap().room_id.clone();
                            match platform::send_chat(sess, &room_id, &text) {
                                Ok(_) => {
                                    self.live.push("chat", &sess.username, &text);
                                    self.chat_input.clear();
                                }
                                Err(e) => self.notice = Some(e),
                            }
                        }
                        _ => {
                            self.show_signin = true;
                            self.notice =
                                Some("Sign in with your own account to send chat.".into());
                        }
                    }
                }
            });
            if self.profile.pin_join_bar {
                if let Some(join) = events.iter().rev().find(|e| e.kind == "join") {
                    ui.label(
                        egui::RichText::new(format!("Joined: {}", join.user))
                            .size(11.0)
                            .color(GREEN),
                    );
                }
            }
            ui.label(
                egui::RichText::new(self.tr2(
                    "Unofficial connection - account risk is yours.",
                    "Koneksi tidak resmi - risiko akun ditanggung sendiri.",
                ))
                .size(10.5)
                .color(DIM),
            )
            .on_hover_text(self.tr2(
                "AdiStudio connects to your own account unofficially. The platform may restrict unofficial clients; this is never claimed to be safe.",
                "AdiStudio terhubung ke akunmu secara tidak resmi. Platform bisa membatasi client tidak resmi; ini tidak pernah diklaim aman.",
            ));
        });
    }

    fn source_toolbar(&mut self, ui: &mut egui::Ui) {
        panel_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                if ui.button("-").clicked() {
                    self.zoom = (self.zoom - 0.1).max(0.4);
                }
                ui.label(
                    egui::RichText::new(format!("{}%", (self.zoom * 100.0) as i32))
                        .size(11.5)
                        .color(DIM),
                );
                if ui.button("+").clicked() {
                    self.zoom = (self.zoom + 0.1).min(2.0);
                }
                if ui.button(self.tr2("Fit Window", "Pas ke Jendela")).clicked() {
                    self.zoom = 1.0;
                }
                ui.label(
                    egui::RichText::new(self.profile.output_readout())
                        .size(11.5)
                        .color(DIM),
                );
            });
            ui.horizontal_wrapped(|ui| {
                let Some(src) = self.selected().cloned() else {
                    ui.label(
                        egui::RichText::new(
                            self.tr2("No source selected - click one in the canvas or list.", "Belum ada sumber dipilih - klik di canvas atau daftar."),
                        )
                        .size(11.5)
                        .color(DIM),
                    );
                    return;
                };
                ui.label(
                    egui::RichText::new(&src.name)
                        .size(12.0)
                        .color(TEXT)
                        .strong(),
                );
                if ui.button(self.tr2("Properties", "Properti")).clicked() {
                    self.show_properties = true;
                }
                if ui.button(self.tr2("Filters", "Filter")).clicked() {
                    self.show_filters = true;
                }
                let (cw, ch) = self.profile.orientation.canvas_size();
                let mut x = (src.x * cw as f32) as i32;
                let mut y = (src.y * ch as f32) as i32;
                let mut w = (src.w * cw as f32) as i32;
                let mut h = (src.h * ch as f32) as i32;
                ui.label(egui::RichText::new("X").size(11.0).color(DIM));
                let cx = ui
                    .add(egui::DragValue::new(&mut x).range(-2000..=4000))
                    .changed();
                ui.label(egui::RichText::new("Y").size(11.0).color(DIM));
                let cy = ui
                    .add(egui::DragValue::new(&mut y).range(-2000..=4000))
                    .changed();
                ui.label(egui::RichText::new("W").size(11.0).color(DIM));
                let cw_changed = ui
                    .add(egui::DragValue::new(&mut w).range(10..=4000))
                    .changed();
                ui.label(egui::RichText::new("H").size(11.0).color(DIM));
                let ch_changed = ui
                    .add(egui::DragValue::new(&mut h).range(10..=4000))
                    .changed();
                if cx || cy || cw_changed || ch_changed {
                    if let Some(s) = self.selected_mut() {
                        s.x = x as f32 / cw as f32;
                        s.y = y as f32 / ch as f32;
                        s.w = w as f32 / cw as f32;
                        s.h = h as f32 / ch as f32;
                    }
                }
                if ui.button(self.tr2("Fit", "Pas")).on_hover_text(self.tr2("Whole source visible, may leave bars", "Seluruh sumber terlihat, mungkin ada bar kosong")).clicked() {
                    self.fit_source(false);
                }
                if ui.button(self.tr2("Fill", "Penuhi")).on_hover_text(self.tr2("Fill the canvas, edges may crop", "Penuhi canvas, tepi mungkin terpotong")).clicked() {
                    self.fit_source(true);
                }
                if ui.button(self.tr2("Stretch", "Regangkan")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        s.x = 0.0;
                        s.y = 0.0;
                        s.w = 1.0;
                        s.h = 1.0;
                    }
                }
                if ui.button(self.tr2("Center", "Tengah")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        s.x = (1.0 - s.w) / 2.0;
                        s.y = (1.0 - s.h) / 2.0;
                    }
                }
                if ui.button(self.tr2("Flip H", "Balik H")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        s.flip_h = !s.flip_h;
                    }
                }
                if ui.button(self.tr2("Flip V", "Balik V")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        s.flip_v = !s.flip_v;
                    }
                }
                if ui.button(self.tr2("Reset", "Atur Ulang")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        let kind = s.kind;
                        let id = s.id;
                        let name = s.name.clone();
                        let device_id = s.device_id.clone();
                        *s = Source::new(id, kind, id as usize);
                        s.name = name;
                        s.device_id = device_id;
                    }
                }
            });
        });
    }

    fn fit_source(&mut self, fill: bool) {
        let Some(src) = self.selected().cloned() else {
            return;
        };
        // source intrinsic aspect from capture frame or image, else keep
        let aspect = if src.kind.is_capture() {
            self.providers
                .state(src.id)
                .and_then(|st| {
                    let st = st.lock().unwrap();
                    if st.width > 0 && st.height > 0 {
                        Some(st.width as f32 / st.height as f32)
                    } else {
                        None
                    }
                })
                .unwrap_or(16.0 / 9.0)
        } else if src.kind == SourceKind::Image {
            16.0 / 9.0
        } else {
            self.notice = Some(
                self.tr2(
                    "Fit/Fill needs a capture or image source; drag corners or use Stretch/Center for this one.",
                    "Pas/Penuhi untuk sumber capture/gambar; untuk yang ini seret sudutnya atau pakai Regangkan/Tengah.",
                )
                .into(),
            );
            return;
        };
        let (cw, ch) = self.profile.orientation.canvas_size();
        let canvas_aspect = cw as f32 / ch as f32;
        let (w, h) = if (aspect > canvas_aspect) != fill {
            (1.0, canvas_aspect / aspect)
        } else {
            (aspect / canvas_aspect, 1.0)
        };
        if let Some(s) = self.selected_mut() {
            s.w = w;
            s.h = h;
            s.x = (1.0 - w) / 2.0;
            s.y = (1.0 - h) / 2.0;
        }
    }

    fn run_hotkey_action(&mut self, action: &str) {
        match action {
            "toggle_stream" => self.toggle_stream(),
            "toggle_record" => self.toggle_record(),
            "toggle_replay_buffer" => {
                self.profile.replay_secs = if self.profile.replay_secs == 0 { 60 } else { 0 };
            }
            "save_replay_clip" => self.save_replay(),
            "toggle_studio_mode" => self.studio_mode = !self.studio_mode,
            "studio_transition" => self.transition(),
            "toggle_eco_mode" => self.eco_mode = !self.eco_mode,
            "toggle_preview" => self.show_live_feed = !self.show_live_feed,
            "toggle_mute_mic" => self.profile.mic_muted = !self.profile.mic_muted,
            "toggle_mute_desktop" => self.profile.desktop_muted = !self.profile.desktop_muted,
            "fill_source" => self.fit_source(true),
            "toggle_source_visible" => {
                if let Some(s) = self.selected_mut() {
                    s.visible = !s.visible;
                }
            }
            "toggle_source_lock" => {
                if let Some(s) = self.selected_mut() {
                    s.locked = !s.locked;
                }
            }
            "duplicate_source" => self.duplicate_source(),
            "remove_source" => self.delete_source(),
            "rename_scene" => self.rename_scene = Some(self.active_scene().name.clone()),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "toggle_live_feed_popout_lock" => self.live_feed_popout = !self.live_feed_popout,
            "counter_increment" => self.counter_value += 1,
            "counter_decrement" => self.counter_value -= 1,
            "counter_reset" => self.counter_value = 0,
            "timer_toggle" => {
                self.timer_started = if self.timer_started.is_some() {
                    None
                } else {
                    Some(Instant::now())
                };
            }
            "soundboard_stop_all" => audio::stop_soundboard(&self.audio_state),
            _ => {}
        }
    }

    fn hotkeys(&mut self, ctx: &egui::Context) {
        // click-to-bind capture: next key press becomes the binding
        if let Some(action) = self.binding_action.clone() {
            let captured = ctx.input(|i| {
                for ev in &i.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = ev
                    {
                        if *key == egui::Key::Escape {
                            return Some(String::new());
                        }
                        let mut parts = Vec::new();
                        if modifiers.ctrl {
                            parts.push("Ctrl".to_string());
                        }
                        if modifiers.alt {
                            parts.push("Alt".to_string());
                        }
                        if modifiers.shift {
                            parts.push("Shift".to_string());
                        }
                        parts.push(format!("{key:?}"));
                        return Some(parts.join("+"));
                    }
                }
                None
            });
            if let Some(binding) = captured {
                if !binding.is_empty() {
                    self.profile.hotkeys.insert(action, binding);
                }
                self.binding_action = None;
            }
            return;
        }
        // scene switch Ctrl+1..9 (fixed, like reference)
        let scene = ctx.input(|i| {
            if !i.modifiers.ctrl {
                return None;
            }
            [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8,
                egui::Key::Num9,
            ]
            .iter()
            .position(|k| i.key_pressed(*k))
        });
        if let Some(idx) = scene {
            self.switch_scene(idx);
        }
        // bindable actions
        let mut fired: Vec<String> = Vec::new();
        for (action, binding) in self.profile.hotkeys.clone() {
            let Some((ctrl, alt, shift, key_name)) = extras::parse_hotkey(&binding) else {
                continue;
            };
            let pressed = ctx.input(|i| {
                i.modifiers.ctrl == ctrl
                    && i.modifiers.alt == alt
                    && i.modifiers.shift == shift
                    && i.events.iter().any(|ev| {
                        matches!(ev,
                        egui::Event::Key { key, pressed: true, .. }
                        if format!("{key:?}").to_uppercase() == key_name)
                    })
            });
            if pressed {
                fired.push(action);
            }
        }
        for action in fired {
            self.run_hotkey_action(&action);
        }
    }
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn open_folder(path: &str) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

impl AdiStudio {
    fn dialogs(&mut self, ctx: &egui::Context, stats: &engine::EngineStats) {
        // ---------- detached Studio Preview (reference: separate
        // Program/Preview window, F11 fullscreen) ----------
        if self.detached_preview {
            let scene_idx = if self.detached_program {
                self.program_scene
            } else {
                self.profile.active_scene
            }
            .min(self.profile.scenes.len().saturating_sub(1));
            let orient = self.profile.orientation;
            let (cw, ch) = orient.canvas_size();
            let tex = self.render_texture(ctx, scene_idx, 2, orient);
            let title = if self.detached_program {
                self.tr2("AdiStudio - Studio Preview (Program)", "AdiStudio - Pratinjau Studio (Program)")
            } else {
                self.tr2("AdiStudio - Studio Preview", "AdiStudio - Pratinjau Studio")
            };
            let hint = self.tr2(
                "F11 fullscreen - close window to hide",
                "F11 layar penuh - tutup jendela untuk menyembunyikan",
            );
            let scene_name = self.profile.scenes[scene_idx].name.clone();
            let streaming = stats.streaming;
            let mut close = false;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("detached-studio-preview"),
                egui::ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([960.0, 600.0]),
                |ui, _class| {
                    if ui.ctx().input(|i| i.viewport().close_requested()) {
                        close = true;
                    }
                    if ui.ctx().input(|i| i.key_pressed(egui::Key::F11)) {
                        let fs = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                    }
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(egui::Color32::from_rgb(5, 6, 10))
                                .inner_margin(egui::Margin::same(4)),
                        )
                        .show_inside(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(&scene_name)
                                        .color(TEXT)
                                        .strong()
                                        .size(13.0),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{cw}x{ch}"))
                                        .color(DIM)
                                        .size(11.5),
                                );
                                if streaming {
                                    ui.label(
                                        egui::RichText::new("LIVE")
                                            .color(RED)
                                            .strong()
                                            .size(12.0),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(hint).color(DIM).size(11.0),
                                        );
                                    },
                                );
                            });
                            let avail = ui.available_size();
                            let aspect = cw as f32 / ch as f32;
                            let mut size = avail;
                            if size.x / size.y.max(1.0) > aspect {
                                size.x = size.y * aspect;
                            } else {
                                size.y = size.x / aspect;
                            }
                            let rect = egui::Rect::from_center_size(
                                ui.available_rect_before_wrap().center(),
                                size,
                            );
                            ui.painter().image(
                                tex,
                                rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        });
                },
            );
            if close {
                self.detached_preview = false;
            }
        }
        if self.live_feed_popout {
            let stats = stats.clone();
            let orient = self.profile.orientation;
            let fps = self.profile.fps;
            let popout_opacity = self.profile.popout_opacity.clamp(0.3, 1.0);
            let popout_top = self.profile.popout_always_on_top;
            let popout_click = self.profile.popout_click_through;
            let mut close = false;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("live-feed-popout"),
                egui::ViewportBuilder::default()
                    .with_title("AdiStudio - Live Feed")
                    .with_inner_size([340.0, 520.0])
                    .with_window_level(if popout_top {
                        egui::WindowLevel::AlwaysOnTop
                    } else {
                        egui::WindowLevel::Normal
                    })
                    .with_transparent(popout_opacity < 1.0),
                |ui, _class| {
                    if ui.ctx().input(|i| i.viewport().close_requested()) {
                        close = true;
                    }
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::MousePassthrough(popout_click));
                    let alpha = (popout_opacity * 255.0) as u8;
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(egui::Color32::from_rgba_unmultiplied(11, 14, 20, alpha))
                                .inner_margin(egui::Margin::same(8)),
                        )
                        .show_inside(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Live Feed")
                                .color(TEXT)
                                .strong()
                                .size(15.0),
                        );
                        ui.separator();
                        let rows = [
                            (
                                "Status",
                                if stats.streaming {
                                    format!("LIVE {}", fmt_duration(stats.stream_secs))
                                } else {
                                    "Offline".into()
                                },
                            ),
                            (
                                "Recording",
                                if stats.recording {
                                    fmt_duration(stats.record_secs)
                                } else {
                                    "Off".into()
                                },
                            ),
                            (
                                "Stream bitrate",
                                format!("{} kbps", stats.stream_bitrate_kbps),
                            ),
                            (
                                "Encoder",
                                if stats.encoder_name.is_empty() {
                                    "-".into()
                                } else {
                                    stats.encoder_name.clone()
                                },
                            ),
                            ("Encoded frames", stats.encoded_frames.to_string()),
                            ("Dropped frames", stats.dropped_frames.to_string()),
                            ("Canvas", format!("{} - {} FPS", orient.label(), fps)),
                        ];
                        for (k, v) in rows {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(k).size(12.0).color(DIM));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(egui::RichText::new(v).size(12.0).color(TEXT));
                                    },
                                );
                            });
                        }
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new("Session events")
                                .size(11.0)
                                .color(DIM)
                                .strong(),
                        );
                        if stats.events.is_empty() {
                            ui.label(
                                egui::RichText::new("No events yet. Start recording or streaming.")
                                    .size(11.5)
                                    .color(DIM),
                            );
                        } else {
                            for ev in stats.events.iter().rev().take(30) {
                                ui.label(egui::RichText::new(ev).size(11.5).color(TEXT));
                            }
                        }
                    });
                },
            );
            if close {
                self.live_feed_popout = false;
            }
        }
        if self.show_soundboard {
            self.soundboard_dialog(ctx);
        }
        if !self.profile.wizard_done {
            let mut done = false;
            egui::Window::new(self.tr2("Welcome to AdiStudio", "Selamat datang di AdiStudio"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(self.tr2("1. Canvas orientation", "1. Orientasi kanvas")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        if ui.radio(self.profile.orientation == Orientation::Portrait, self.tr2("Portrait (TikTok LIVE)", "Potret (TikTok LIVE)")).clicked() {
                            self.profile.orientation = Orientation::Portrait;
                        }
                        if ui.radio(self.profile.orientation == Orientation::Landscape, "Landscape").clicked() {
                            self.profile.orientation = Orientation::Landscape;
                        }
                    });
                    ui.label(egui::RichText::new(self.tr2("2. Camera + mic", "2. Kamera + mic")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        if ui.button(self.tr2("Pick mic", "Pilih mic")).clicked() {
                            self.settings_tab = SettingsTab::Audio;
                            self.show_settings = true;
                        }
                        if ui.button(self.tr2("Add camera source", "Tambah sumber kamera")).clicked() {
                            let mut src = self.profile.new_source(SourceKind::Camera);
                            src.name = self.tr2("Camera", "Kamera").into();
                            let id = src.id;
                            self.active_scene_mut().sources.push(src);
                            self.selected_source = Some(id);
                            self.sync_providers();
                        }
                    });
                    ui.label(egui::RichText::new(self.tr2("3. Template (optional)", "3. Template (opsional)")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        if ui.button(self.tr2("Camera over Game", "Kamera di Atas Game")).clicked() {
                            self.apply_template(true);
                        }
                        if ui.button(self.tr2("Camera in Corner", "Kamera di Pojok")).clicked() {
                            self.apply_template(false);
                        }
                    });
                    ui.add_space(8.0);
                    if ui.add_sized([160.0, 34.0], egui::Button::new(egui::RichText::new(self.tr2("Done", "Selesai")).strong())).clicked() {
                        done = true;
                    }
                });
            if done {
                self.profile.wizard_done = true;
            }
        }
        if self.show_prelive {
            if let Some(rx) = &self.prelive_net_rx {
                if let Ok(ok) = rx.try_recv() {
                    self.prelive_net_ok = ok;
                    self.prelive_net_rx = None;
                } else {
                    // Internet check still running: keep repainting
                    // so "Mengecek internet..." flips to its result.
                    ctx.request_repaint_after(Duration::from_millis(200));
                }
            }
            let (mic_running, mic_recent, mic_err) = {
                let st = self.audio_state.lock().unwrap();
                (
                    st.mic.running,
                    st.mic
                        .last_signal
                        .map(|t| t.elapsed() < Duration::from_secs(10))
                        .unwrap_or(false),
                    st.mic.error.clone(),
                )
            };
            let frames = self.providers.frames();
            let cam_ids: Vec<u64> = self
                .active_scene()
                .sources
                .iter()
                .filter(|x| x.kind == SourceKind::Camera)
                .map(|x| x.id)
                .collect();
            let checks = ui::prelive::checks(
                mic_running,
                mic_recent,
                mic_err.as_deref(),
                !cam_ids.is_empty(),
                cam_ids.iter().any(|id| frames.contains_key(id)),
                !self.stream_key.trim().is_empty()
                    || self
                        .session
                        .as_ref()
                        .map(|x| x.is_logged_in())
                        .unwrap_or(false),
                // None while the async check runs (pending, not \u{2717}).
                if self.prelive_net_rx.is_some() {
                    None
                } else {
                    Some(self.prelive_net_ok)
                },
            );
            let has_fail = checks.iter().any(|c| !c.ok && !c.pending);
            let mut go = false;
            let mut cancel = false;
            egui::Window::new(self.tr2("Before you go LIVE", "Cek sebelum LIVE"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    for c in &checks {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(if c.pending {
                                    "\u{2026}"
                                } else if c.ok {
                                    "\u{2713}"
                                } else {
                                    "\u{2717}"
                                })
                                .color(if c.pending {
                                    AMBER
                                } else if c.ok {
                                    GREEN
                                } else {
                                    RED
                                })
                                .strong()
                                .size(14.0),
                            );
                            ui.label(
                                egui::RichText::new(if self.language_id {
                                    c.label_id
                                } else {
                                    c.label_en
                                })
                                .size(13.0)
                                .color(TEXT),
                            );
                            ui.label(
                                egui::RichText::new(if self.language_id {
                                    c.detail_id
                                } else {
                                    c.detail.as_str()
                                })
                                .size(11.5)
                                .color(DIM),
                            );
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized(
                                [150.0, 34.0],
                                egui::Button::new(
                                    egui::RichText::new(if has_fail {
                                        self.tr2("Go LIVE anyway", "Tetap Mulai LIVE")
                                    } else {
                                        self.tr2("Go LIVE", "Mulai LIVE")
                                    })
                                    .color(egui::Color32::WHITE)
                                    .strong(),
                                )
                                .fill(RED),
                            )
                            .clicked()
                        {
                            go = true;
                        }
                        if ui
                            .add_sized(
                                [110.0, 34.0],
                                egui::Button::new(self.tr2("Cancel", "Batal")),
                            )
                            .clicked()
                        {
                            cancel = true;
                        }
                    });
                });
            if cancel {
                self.show_prelive = false;
                self.prelive_net_rx = None;
            }
            if go {
                self.show_prelive = false;
                self.prelive_net_rx = None;
                self.prelive_confirmed = true;
                self.toggle_stream();
            }
        }
        // Host notices float top-right (reference style), auto-expire
        // after 8s, dismissible; never block the canvas like a modal.
        if let Some(notice) = self.notice.clone() {
            let changed = self
                .notice_seen
                .as_ref()
                .map(|(t, _)| t != &notice)
                .unwrap_or(true);
            if changed {
                self.notice_seen = Some((notice.clone(), Instant::now()));
            }
            let age = self
                .notice_seen
                .as_ref()
                .map(|(_, t)| t.elapsed())
                .unwrap_or_default();
            if age >= Duration::from_secs(8) {
                self.notice = None;
                self.notice_seen = None;
            } else {
                // Slide-in from the right + fade (250ms), fade out in
                // the last 400ms. Repaint only while animating.
                let age_s = age.as_secs_f32();
                let fade_in = ease_out(age_s / 0.25);
                let fade_out = ease_out((8.0 - age_s) / 0.4);
                let alpha = fade_in.min(fade_out);
                if age_s < 0.3 || age_s > 7.5 {
                    ctx.request_repaint();
                }
                let slide = (1.0 - fade_in) * 24.0;
                let mut dismiss = false;
                egui::Area::new(egui::Id::new("host-notice"))
                    .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0 + slide, 64.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        ui.set_opacity(alpha);
                        egui::Frame::new()
                            .fill(PANEL)
                            .stroke(egui::Stroke::new(1.0, BLUE))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_max_width(340.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&notice).color(TEXT).size(12.5),
                                    );
                                    if ui.small_button("x").clicked() {
                                        dismiss = true;
                                    }
                                });
                            });
                    });
                if dismiss {
                    self.notice = None;
                    self.notice_seen = None;
                }
            }
        }
        if self.show_about {
            let mut open = true;
            egui::Window::new(self.tr2("About AdiStudio", "Tentang AdiStudio"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.heading(format!("AdiStudio {}", env!("CARGO_PKG_VERSION")));
                    ui.label(self.tr2("Lightweight native Rust live studio for Windows.", "Studio LIVE Rust native ringan untuk Windows."));
                    ui.label(self.tr2("Scenes, display/window/camera capture, audio mixer, MP4 recording and RTMP/RTMPS streaming with your own Server URL and stream key.", "Scene, capture layar/jendela/kamera, mixer audio, rekaman MP4 dan streaming RTMP/RTMPS dengan Server URL dan stream key milikmu."));
                    ui.add_space(6.0);
                    ui.label(self.tr2("AdiStudio is independent software. It is not affiliated with TikTok, ByteDance, or any streaming platform.", "AdiStudio software independen. Tidak berafiliasi dengan TikTok, ByteDance, atau platform streaming mana pun."));
                    ui.label(self.tr2("Open source under MIT OR Apache-2.0. Encoder: OpenH264 (BSD-2-Clause), AAC: soundkit-aac (MIT).", "Open source MIT OR Apache-2.0. Encoder: OpenH264 (BSD-2-Clause), AAC: soundkit-aac (MIT)."));
                });
            self.show_about = open;
        }
        if self.show_shortcuts {
            let mut open = true;
            egui::Window::new(self.tr2("Keyboard Shortcuts", "Pintasan Keyboard"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    for (k, v) in [
                        ("Ctrl+1-9", self.tr2("Switch scene", "Ganti scene")),
                        ("Ctrl+R", self.tr2("Start/stop recording", "Mulai/stop rekaman")),
                        ("Ctrl+Shift+L", self.tr2("Start/stop streaming", "Mulai/akhiri LIVE")),
                        ("Ctrl+D", self.tr2("Duplicate selected source", "Duplikat sumber terpilih")),
                        ("Delete", self.tr2("Delete selected source", "Hapus sumber terpilih")),
                        ("Ctrl+Z / Ctrl+Y", self.tr2("Undo / redo", "Batalkan / ulangi")),
                        ("Ctrl+0", self.tr2("Reset UI scale", "Atur ulang skala UI")),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(k).strong().color(TEXT));
                            ui.label(egui::RichText::new(v).color(DIM));
                        });
                    }
                    hint_text(
                        ui,
                        self.tr2(
                            "More actions (mute, pause screen, eco mode...) can be bound in Settings > Hotkeys.",
                            "Aksi lain (bisukan, jeda tampilan, mode hemat...) bisa diatur di Pengaturan > Hotkey.",
                        ),
                    );
                });
            self.show_shortcuts = open;
        }
        if self.show_import {
            let mut open = true;
            egui::Window::new(self.tr2("Import Profile", "Impor Profil"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label(self.tr2("Profile / OBS / Streamlabs / .ttls file path:", "Path file profil / OBS / Streamlabs / .ttls:"));
                    ui.text_edit_singleline(&mut self.import_path);
                    ui.horizontal(|ui| {
                        if ui.button(self.tr2("Import", "Impor")).clicked() {
                            match std::fs::read_to_string(self.import_path.trim())
                                .map_err(|e| e.to_string())
                                .and_then(|t| {
                                    serde_json::from_str::<Profile>(&t).map_err(|e| e.to_string())
                                })
                                .or_else(|_| {
                                    let mut next = self.profile.next_id;
                                    extras::import_collection(self.import_path.trim(), &mut next)
                                        .map(|(scenes, kind)| {
                                            let mut p = self.profile.clone();
                                            p.scenes = scenes;
                                            p.active_scene = 0;
                                            p.next_id = next;
                                            self.notice =
                                                Some(format!("Imported {kind} collection."));
                                            p
                                        })
                                }) {
                                Ok(mut p) => {
                                    if p.scenes.is_empty() {
                                        self.notice = Some("Profile has no scenes.".into());
                                    } else {
                                        if p.record_dir.is_empty() {
                                            p.record_dir = default_record_dir();
                                        }
                                        // Bot renamed Adi AI (1.0.22): migrate old stored name.
            if p.cohost_name.trim().eq_ignore_ascii_case("jarvis") {
                p.cohost_name = "Adi AI".into();
            }
            if p.cohost_persona == "jarvis" {
                p.cohost_persona = "adi-ai".into();
            }
            p.active_scene = p.active_scene.min(p.scenes.len() - 1);
                                        self.program_scene = p.active_scene;
                                        self.profile = p;
                                        self.selected_source = None;
                                        self.sync_providers();
                                        self.restart_audio();
                                        self.notice = Some("Profile imported.".into());
                                        self.show_import = false;
                                    }
                                }
                                Err(e) => self.notice = Some(format!("Import failed: {e}")),
                            }
                        }
                        if ui.button(self.tr2("Cancel", "Batal")).clicked() {
                            self.show_import = false;
                        }
                    });
                });
            if !open {
                self.show_import = false;
            }
        }
        if let Some(mut name) = self.rename_scene.clone() {
            let mut open = true;
            egui::Window::new(self.tr2("Rename Scene", "Ganti Nama Scene"))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.text_edit_singleline(&mut name);
                    ui.horizontal(|ui| {
                        if ui.button(self.tr2("Rename", "Ganti Nama")).clicked() {
                            if !name.trim().is_empty() {
                                self.active_scene_mut().name = name.trim().to_string();
                            }
                            self.rename_scene = None;
                        }
                        if ui.button(self.tr2("Cancel", "Batal")).clicked() {
                            self.rename_scene = None;
                        }
                    });
                });
            if self.rename_scene.is_some() {
                self.rename_scene = Some(name);
            }
            if !open {
                self.rename_scene = None;
            }
        }
        if self.show_add_source {
            self.add_source_dialog(ctx);
        }
        if self.show_properties {
            self.properties_dialog(ctx);
        }
        if self.show_filters {
            self.filters_dialog(ctx);
        }
        if self.show_settings {
            self.settings_dialog(ctx, stats);
        }
        if self.show_signin {
            self.signin_dialog(ctx);
        }
        if self.show_cohost {
            self.cohost_dialog(ctx);
        }
        if self.show_manage_broadcast {
            self.manage_broadcast_dialog(ctx);
        }
        if self.show_boost {
            self.boost_dialog(ctx);
        }
        if self.show_account {
            self.account_dialog(ctx);
        }
        if self.show_welcome {
            self.welcome_dialog(ctx);
        }
        if self.show_tutorial {
            self.tutorial_dialog(ctx);
        }
        if self.show_goody_bag {
            self.goody_bag_dialog(ctx);
        }
        if self.show_live_summary {
            self.live_summary_dialog(ctx);
        }
        if self.show_extras {
            self.extras_window(ctx);
        }
        if self.show_selftest {
            self.selftest_window(ctx);
        }
        if self.show_extension_hub {
            self.extension_hub_dialog(ctx);
        }
        if self.show_camera_devices {
            self.camera_devices_dialog(ctx);
        }
        if self.phone_popup.is_some() {
            self.phone_popup_dialog(ctx);
        }
        if self.show_live_feed_settings {
            self.live_feed_settings_dialog(ctx);
        }
    }

    fn run_selftest(&mut self) {
        let (connected, events) = {
            let st = self.live.state.lock().unwrap();
            (st.connected, st.events.len())
        };
        let stats = self.engine.stats.lock().unwrap().clone();
        let facts = diagnostics::AppFacts {
            signed_in: self.session.is_some(),
            live_connected: connected,
            live_events: events,
            streaming: stats.streaming,
            recording: stats.recording,
        };
        self.selftest_checks = diagnostics::run_hardware(facts, &self.profile.record_dir.clone());
        let manual = self
            .selftest_checks
            .iter()
            .filter(|c| c.status == diagnostics::Status::Manual)
            .count();
        if self.selftest_manual.len() != manual {
            self.selftest_manual = vec![false; manual];
        }
        self.selftest_status = "Self-test finished. Tick MANUAL items after testing them on this laptop/account, then Export Report and send the file.".into();
    }

    fn selftest_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_selftest;
        egui::Window::new(self.tr2("Self-Test / Diagnostics", "Tes Mandiri / Diagnostik"))
            .open(&mut open)
            .default_size([720.0, 560.0])
            .show(ctx, |ui| {
                ui.label(self.tr2("Hardware checks run locally. Account/LIVE items only your laptop/account can prove: test them, tick MANUAL items, export the report and send it. The report never contains your session or stream key.", "Cek hardware jalan lokal. Item akun/LIVE hanya laptop/akunmu yang bisa membuktikan: tes, centang item MANUAL, ekspor laporan lalu kirim. Laporan tidak pernah berisi session atau stream key."));
                ui.horizontal(|ui| {
                    if ui.button(self.tr2("Run Self-Test", "Jalankan Tes Mandiri")).clicked() {
                        self.run_selftest();
                    }
                    if ui.button(self.tr2("Export Report (.txt)", "Ekspor Laporan (.txt)")).clicked() {
                        if self.selftest_checks.is_empty() {
                            self.run_selftest();
                        }
                        let text = diagnostics::report_text(
                            &self.selftest_checks,
                            &self.selftest_manual,
                        ) + &self.diag_ring.report_section();
                        let dir = PathBuf::from(&self.profile.record_dir);
                        let _ = std::fs::create_dir_all(&dir);
                        let path = dir.join("AdiStudio-SelfTest.txt");
                        match std::fs::write(&path, text) {
                            Ok(()) => {
                                self.selftest_status =
                                    format!("Report saved: {}", path.display());
                            }
                            Err(e) => {
                                self.selftest_status = format!("Export failed: {e}");
                            }
                        }
                    }
                });
                if !self.selftest_status.is_empty() {
                    ui.label(egui::RichText::new(&self.selftest_status).color(DIM).size(11.5));
                }
                ui.separator();
                ui.label(
                    egui::RichText::new(format!(
                        "LIVE Diagnostics samples ({} recent / {} minute snapshots; CPU/GPU - = not read, never fake 0%)",
                        self.diag_ring.recent.len(),
                        self.diag_ring.minute.len()
                    ))
                    .strong()
                    .color(TEXT)
                    .size(12.0),
                );
                egui::ScrollArea::vertical()
                    .id_salt("diag_samples")
                    .max_height(120.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.diag_ring.recent.is_empty() {
                            ui.label(self.tr2("Samples appear once per second while AdiStudio runs.", "Sampel muncul tiap detik selama AdiStudio jalan."));
                        }
                        for sample in &self.diag_ring.recent {
                            ui.label(
                                egui::RichText::new(sample.row())
                                    .monospace()
                                    .size(10.5)
                                    .color(DIM),
                            );
                        }
                    });
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut manual_idx = 0usize;
                    let mut group = "";
                    for c in self.selftest_checks.clone() {
                        if c.group != group {
                            group = c.group;
                            ui.label(egui::RichText::new(group).strong().color(TEXT));
                        }
                        ui.horizontal(|ui| {
                            let color = match c.status {
                                diagnostics::Status::Pass => GREEN,
                                diagnostics::Status::Fail => RED,
                                diagnostics::Status::Warn => AMBER,
                                diagnostics::Status::Manual => DIM,
                            };
                            ui.label(
                                egui::RichText::new(c.status.label())
                                    .color(color)
                                    .monospace()
                                    .size(11.0),
                            );
                            if c.status == diagnostics::Status::Manual {
                                if let Some(done) = self.selftest_manual.get_mut(manual_idx) {
                                    ui.checkbox(done, "");
                                }
                                manual_idx += 1;
                            }
                            ui.label(format!("{} - {}", c.name, c.detail));
                        });
                    }
                });
            });
        self.show_selftest = open;
    }

    fn save_replay(&mut self) {
        let dir = PathBuf::from(&self.profile.record_dir);
        let _ = std::fs::create_dir_all(&dir);
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("AdiStudio-replay-{secs}.mp4"));
        let want = if self.profile.replay_secs == 0 {
            30
        } else {
            self.profile.replay_secs
        };
        self.engine.send(EngineCmd::SaveReplay { secs: want, path });
        self.notice = Some("Saving replay clip...".into());
    }

    fn tick_extras(&mut self) {
        // live snapshot for chatbox/counter sources + pin/viewer/TTS
        let (events, viewers, likes) = {
            let st = self.live.state.lock().unwrap();
            (st.events.clone(), st.viewers, st.likes)
        };
        // Cursor on monotonic seq: ring caps at 300 so length-based
        // cursor froze TTS/observe forever once full.
        for ev in events.iter().filter(|e| e.seq > self.last_event_seq && !e.history) {
            self.live_extras.observe(&ev.kind, &ev.user);
            // Per-event alert sound (built-in pad, into the mix)
            let pad = match ev.kind.as_str() {
                "gift" => &self.profile.alert_sound_gift,
                "follow" => &self.profile.alert_sound_follow,
                _ => "",
            };
            if !pad.is_empty() {
                let _ = audio::play_soundboard(
                    &self.audio_state,
                    &format!("builtin:{pad}"),
                    0.8,
                );
            }
            if self.profile.tts_enabled
                && matches!(ev.kind.as_str(), "gift" | "follow" | "chat")
                && !extras::tts_user_blocked(&self.profile.tts_blocked_users, &ev.user)
            {
                if self.tts.is_none() {
                    self.tts = Some(extras::TtsQueue::start(self.audio_state.clone()));
                }
                if let Some(tts) = &self.tts {
                    tts.speak(&format!("{} {}", ev.user, ev.text));
                }
            }
        }
        if let Some(last) = events.last() {
            self.last_event_seq = self.last_event_seq.max(last.seq);
        }
        let gifts = events.iter().filter(|e| e.kind == "gift").count() as u64;
        extras::set_live_snapshot(extras::LiveSnapshot {
            chat: events
                .iter()
                .filter(|e| e.kind == "chat" || e.kind == "gift" || e.kind == "follow")
                .map(|e| (e.user.clone(), e.text.clone()))
                .collect(),
            viewers,
            likes,
            gifts,
            pinned: self.live_extras.pinned.clone(),
            counter_value: self.counter_value,
            counter_label: "WINSTRIKE".into(),
            timer_started: self.timer_started,
            timer_label: "Timer".into(),
        });
        // auto-scene switcher (1s poll, Windows foreground window)
        if self.profile.auto_scene_enabled
            && self.last_auto_check.elapsed() > Duration::from_secs(1)
        {
            self.last_auto_check = Instant::now();
            let title = extras::foreground_window_title();
            if !title.is_empty() {
                if let Some(scene_name) =
                    extras::auto_scene_match(&self.profile.auto_scene_rules, &title)
                {
                    if let Some(idx) = self
                        .profile
                        .scenes
                        .iter()
                        .position(|s| s.name == scene_name)
                    {
                        if idx != self.profile.active_scene {
                            self.switch_scene(idx);
                        }
                    }
                }
            }
        }
        // web remote service lifecycle + actions
        if self.profile.web_remote_enabled && self.web_remote.is_none() {
            match webremote::WebRemote::start(self.profile.web_remote_port) {
                Ok(r) => {
                    self.extras_status = format!("Web Remote: {}", r.url());
                    self.web_remote = Some(r);
                }
                Err(e) => {
                    self.extras_status = e;
                    self.profile.web_remote_enabled = false;
                }
            }
        }
        if !self.profile.web_remote_enabled && self.web_remote.is_some() {
            if let Some(r) = self.web_remote.take() {
                r.stop();
            }
        }
        if let Some(remote) = &self.web_remote {
            {
                let stats = self.engine.stats.lock().unwrap();
                let mut st = remote.state.lock().unwrap();
                st.scenes = self.profile.scenes.iter().map(|s| s.name.clone()).collect();
                st.active_scene = self.profile.active_scene;
                st.streaming = stats.streaming;
                st.recording = stats.recording;
                st.mic_muted = self.profile.mic_muted;
                st.desktop_muted = self.profile.desktop_muted;
                st.viewers = viewers;
            }
            for action in remote.drain_actions() {
                match action {
                    webremote::RemoteAction::SwitchScene(i) => self.switch_scene(i),
                    webremote::RemoteAction::ToggleMicMute => {
                        self.profile.mic_muted = !self.profile.mic_muted
                    }
                    webremote::RemoteAction::ToggleDesktopMute => {
                        self.profile.desktop_muted = !self.profile.desktop_muted
                    }
                    webremote::RemoteAction::ToggleRecord => self.toggle_record(),
                    webremote::RemoteAction::ToggleStream => self.toggle_stream(),
                    webremote::RemoteAction::SaveReplay => self.save_replay(),
                    webremote::RemoteAction::Transition => self.transition(),
                    webremote::RemoteAction::TogglePauseLive => self.pause_live = !self.pause_live,
                    webremote::RemoteAction::ToggleStudioMode => {
                        self.studio_mode = !self.studio_mode
                    }
                    webremote::RemoteAction::SoundboardStopAll => {
                        audio::stop_soundboard(&self.audio_state)
                    }
                    webremote::RemoteAction::CounterIncrement => self.counter_value += 1,
                    webremote::RemoteAction::SoundPad(i) => {
                        if let Some(pad) = self.profile.soundboard.get(i).cloned() {
                            let _ =
                                audio::play_soundboard(&self.audio_state, &pad.path, pad.volume);
                        }
                    }
                }
            }
        }
        // ReaStream receiver lifecycle (restart when identifier changes)
        if let Some(rx) = &self.reastream_rx {
            if rx.identifier
                != extras::normalize_reastream_identifier(&self.profile.reastream_identifier)
            {
                if let Some(old) = self.reastream_rx.take() {
                    old.stop();
                }
            }
        }
        if self.profile.reastream_enabled && self.reastream_rx.is_none() {
            match extras::ReaStreamReceiver::start(
                extras::REASTREAM_PORT,
                self.profile.reastream_identifier.clone(),
                self.audio_state.clone(),
            ) {
                Ok(rx) => self.reastream_rx = Some(rx),
                Err(e) => {
                    self.extras_status = e;
                    self.profile.reastream_enabled = false;
                }
            }
        }
        if !self.profile.reastream_enabled && self.reastream_rx.is_some() {
            if let Some(rx) = self.reastream_rx.take() {
                rx.stop();
            }
        }
    }

    fn extras_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("Extras: Remote / Plugins / Cast / Guest", "Ekstra: Remote / Plugin / Cast / Tamu"))
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                    ui.label(egui::RichText::new(self.tr2("Web Remote (control from phone)", "Remote Web (kontrol dari HP)")).strong().color(TEXT));
                    hint_text(ui, self.tr2("Scan the QR with your phone (same Wi-Fi) to switch scenes/mute from the browser. The link carries a private token - do not share it.", "Scan QR pakai HP (Wi-Fi sama) untuk ganti scene/bisukan dari browser. Link-nya berisi token pribadi - jangan dibagikan."));
                    let lbl_wr = self.tr2("Enable Web Remote", "Nyalakan Remote Web");
                    ui.checkbox(&mut self.profile.web_remote_enabled, lbl_wr);
                    if let Some(remote) = &self.web_remote {
                        let url = remote.url();
                        ui.label(egui::RichText::new(&url).size(11.5).color(GREEN));
                        // Real QR of the token URL.
                        if let Ok(code) = qrcode::QrCode::new(url.as_bytes()) {
                            let w = code.width();
                            let modules = code.to_colors();
                            let cell = 4.0f32;
                            let size = w as f32 * cell;
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(size + 16.0, size + 16.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 4.0, egui::Color32::WHITE);
                            for y in 0..w {
                                for x in 0..w {
                                    if modules[y * w + x] == qrcode::Color::Dark {
                                        let r = egui::Rect::from_min_size(
                                            rect.min + egui::vec2(8.0 + x as f32 * cell, 8.0 + y as f32 * cell),
                                            egui::vec2(cell, cell),
                                        );
                                        ui.painter().rect_filled(r, 0.0, egui::Color32::BLACK);
                                    }
                                }
                            }
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Counter & Timer (for Counter source)", "Penghitung & Timer (untuk sumber Penghitung)")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        if ui.button("-1").clicked() { self.counter_value -= 1; }
                        ui.label(format!("WINSTRIKE {}", self.counter_value));
                        if ui.button("+1").clicked() { self.counter_value += 1; }
                        if ui.button(self.tr2("Reset", "Atur Ulang")).clicked() { self.counter_value = 0; }
                        if ui.button(if self.timer_started.is_some() { "Stop Timer" } else { "Start Timer" }).clicked() {
                            self.timer_started = if self.timer_started.is_some() { None } else { Some(Instant::now()) };
                        }
                    });
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Pin Comment + Viewers", "Pin Komentar + Penonton")).strong().color(TEXT));
                    if let Some((u, t)) = self.live_extras.pinned.clone() {
                        ui.label(format!("Pinned: {u}: {t}"));
                        if ui.button(self.tr2("Unpin", "Lepas pin")).clicked() { self.live_extras.unpin(); }
                    }
                    ui.label(egui::RichText::new(format!(
                        "Recent viewers ({}): {}",
                        self.live_extras.viewers_seen.len(),
                        self.live_extras.viewers_seen.join(", ")
                    )).size(11.5).color(DIM));
                    let last_chat = {
                        let st = self.live.state.lock().unwrap();
                        st.events.iter().rev().find(|e| e.kind == "chat").map(|e| (e.user.clone(), e.text.clone()))
                    };
                    if let Some((u, t)) = last_chat {
                        if ui.button(format!("Pin latest chat ({u})")).clicked() {
                            self.live_extras.pin(&u, &t);
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("LIVE Goal (official goal bar)", "Goal LIVE (bar goal resmi)")).strong().color(TEXT));
                    ui.label(egui::RichText::new("Creates/pins/cancels the official LIVE Goal for your own LIVE via unofficial endpoints (own account, session stays on this PC). The platform may refuse (signing/eligibility/region); refusals are shown, never faked. Unofficial-client risk applies.").size(11.0).color(AMBER));
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Description", "Deskripsi"));
                        ui.add(egui::TextEdit::singleline(&mut self.goal_description).desired_width(220.0).hint_text("e.g. 50 Roses = wheel spin"));
                    });
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Gift ID number", "Nomor ID hadiah"));
                        ui.add(egui::TextEdit::singleline(&mut self.goal_gift_id).desired_width(90.0).hint_text("e.g. 5655"));
                        ui.label(self.tr2("Target count", "Target jumlah"));
                        ui.add(egui::DragValue::new(&mut self.goal_target).range(1..=999999));
                    });
                    ui.label(egui::RichText::new("Gift id: use the id from a real gift event / gift catalog for your room. One subgoal here; platform allows up to 3.").size(11.0).color(DIM));
                    ui.horizontal(|ui| {
                        if ui.button(self.tr2("Create / Activate Goal", "Buat / Aktifkan Goal")).clicked() {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id = self.live.state.lock().unwrap().room_id.clone();
                                    let gift_id: u64 = self.goal_gift_id.trim().parse().unwrap_or(0);
                                    let subs = vec![platform::LiveGoalSubgoal {
                                        gift_id,
                                        kind: 1,
                                        target: self.goal_target as u64,
                                    }];
                                    let existing = self.goal_state.as_ref().map(|g| g.goal_id.clone());
                                    match platform::commit_live_goal(
                                        sess,
                                        &room_id,
                                        &self.goal_description.clone(),
                                        &subs,
                                        platform::LIVE_GOAL_STATUS_ACTIVE,
                                        existing.as_deref().filter(|g| !g.is_empty()),
                                    ) {
                                        Ok(state) => {
                                            self.goal_status = state.summary();
                                            self.goal_state = Some(state);
                                        }
                                        Err(e) => self.goal_status = e,
                                    }
                                }
                                _ => {
                                    self.show_signin = true;
                                    self.goal_status = "Sign in with your own account first.".into();
                                }
                            }
                        }
                        if ui.button(self.tr2("Refresh Goal", "Segarkan Goal")).clicked() {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id = self.live.state.lock().unwrap().room_id.clone();
                                    match platform::fetch_live_goal(sess, &room_id) {
                                        Ok(state) => {
                                            self.goal_status = state.summary();
                                            self.goal_state = Some(state);
                                        }
                                        Err(e) => self.goal_status = e,
                                    }
                                }
                                _ => self.show_signin = true,
                            }
                        }
                        if ui.button(self.tr2("Pin Goal", "Pin Goal")).clicked() {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id = self.live.state.lock().unwrap().room_id.clone();
                                    let (goal_id, sub_id) = match &self.goal_state {
                                        Some(g) => (
                                            g.goal_id.clone(),
                                            g.subgoals.first().map(|s| s.0.clone()),
                                        ),
                                        None => (String::new(), None),
                                    };
                                    match platform::pin_live_goal(
                                        sess,
                                        &room_id,
                                        &goal_id,
                                        sub_id.as_deref(),
                                    ) {
                                        Ok(state) => {
                                            self.goal_status = format!("Pinned. {}", state.summary());
                                            if !state.goal_id.is_empty() {
                                                self.goal_state = Some(state);
                                            }
                                        }
                                        Err(e) => self.goal_status = e,
                                    }
                                }
                                _ => self.show_signin = true,
                            }
                        }
                        if ui.button(self.tr2("Cancel Goal", "Batalkan Goal")).clicked() {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id = self.live.state.lock().unwrap().room_id.clone();
                                    let existing = self.goal_state.as_ref().map(|g| g.goal_id.clone());
                                    match platform::commit_live_goal(
                                        sess,
                                        &room_id,
                                        &self.goal_description.clone(),
                                        &[],
                                        platform::LIVE_GOAL_STATUS_CANCEL,
                                        existing.as_deref().filter(|g| !g.is_empty()),
                                    ) {
                                        Ok(state) => {
                                            self.goal_status = "LIVE Goal cancelled.".into();
                                            self.goal_state = Some(state);
                                        }
                                        Err(e) => self.goal_status = e,
                                    }
                                }
                                _ => self.show_signin = true,
                            }
                        }
                    });
                    if let Some(state) = &self.goal_state {
                        ui.label(egui::RichText::new(state.summary()).size(11.5).color(TEXT));
                    }
                    if !self.goal_status.is_empty() {
                        ui.label(egui::RichText::new(&self.goal_status).size(11.5).color(AMBER));
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Official LIVE Studio Panels (local handoff)", "Panel LIVE Studio Resmi (handoff lokal)")).strong().color(TEXT));
                    ui.label(egui::RichText::new("Opens the panel in your own running TikTok LIVE Studio via its localhost Stream Deck channel. Eligibility, payment and guest choice stay in the official app; nothing is sent to a third party. LIVE Studio must be running and signed in.").size(11.0).color(DIM));
                    ui.horizontal_wrapped(|ui| {
                        for panel in extras::StudioPanel::all() {
                            if ui.button(panel.label()).clicked() {
                                self.studio_panel_status = match extras::open_studio_panel(panel) {
                                    Ok(msg) => msg,
                                    Err(e) => e,
                                };
                            }
                        }
                    });
                    if !self.studio_panel_status.is_empty() {
                        ui.label(egui::RichText::new(&self.studio_panel_status).size(11.5).color(AMBER));
                    }
                    ui.label(egui::RichText::new(platform::SIGNING_POSTURE).size(11.0).color(DIM));
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Plugins (local, sandboxed)", "Plugin (lokal, sandboxed)")).strong().color(TEXT));
                    let plugins_dir = profile_path().parent().map(|p| p.join("plugins")).unwrap_or_else(|| PathBuf::from("plugins"));
                    ui.label(egui::RichText::new(format!("Folder: {}", plugins_dir.display())).size(11.0).color(DIM));
                    if ui.button(self.tr2("Install Example Clock Plugin", "Pasang Contoh Plugin Jam")).clicked() {
                        match extras::install_example_plugin(&plugins_dir) {
                            Ok(_) => self.extras_status = "Example plugin installed.".into(),
                            Err(e) => self.extras_status = e,
                        }
                    }
                    match extras::scan_plugins(&plugins_dir) {
                        Ok(plugins) => {
                            for plugin in plugins {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{} v{} ({})", plugin.manifest.name, plugin.manifest.version, plugin.manifest.kind));
                                    if ui.button(self.tr2("Add as Source", "Tambah sebagai Sumber")).clicked() {
                                        let mut src = self.profile.new_source(SourceKind::PluginOverlay);
                                        src.name = plugin.manifest.name.clone();
                                        src.media_path = plugin.entry_path.display().to_string();
                                        self.active_scene_mut().sources.push(src);
                                        self.sync_providers();
                                    }
                                    if ui
                                        .small_button(self.tr2("Remove", "Hapus"))
                                        .on_hover_text(self.tr2(
                                            "Deletes this plugin folder from disk",
                                            "Menghapus folder plugin ini dari disk",
                                        ))
                                        .clicked()
                                    {
                                        if let Some(dir) = plugin.entry_path.parent() {
                                            match std::fs::remove_dir_all(dir) {
                                                Ok(()) => {
                                                    self.extras_status = self
                                                        .tr2("Plugin removed.", "Plugin dihapus.")
                                                        .into()
                                                }
                                                Err(e) => {
                                                    self.extras_status = format!("{}: {e}", self.tr2("Remove failed", "Gagal menghapus"))
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                        }
                        Err(e) => { ui.label(egui::RichText::new(e).color(AMBER).size(11.5)); }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Phone Screen (scrcpy / AirPlay)", "Layar HP (scrcpy / AirPlay)")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Phone IP:port (Wi-Fi)", "IP:port HP (Wi-Fi)"));
                        ui.text_edit_singleline(&mut self.cast_addr);
                    });
                    ui.horizontal(|ui| {
                        for kind in [extras::CastKind::AndroidUsb, extras::CastKind::AndroidWifi, extras::CastKind::AndroidUsbWebcam, extras::CastKind::IphoneAirPlay, extras::CastKind::IphoneUsb] {
                            if ui.button(kind.label()).clicked() {
                                self.phone_popup = Some(kind);
                                self.bonjour_cache = None;
                            }
                        }
                    });
                    ui.label(egui::RichText::new("scrcpy is Apache-2.0 (install separately or place next to AdiStudio). AirPlay receivers are GPL and are only launched if you installed one yourself.").size(11.0).color(DIM));
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Guest Feed (RTMP)", "Feed Tamu (RTMP)")).strong().color(TEXT));
                    ui.label(egui::RichText::new(extras::guest_invite_text(&extras::local_ip())).size(11.5).color(DIM));
                    if ui.button(self.tr2("Add Guest Feed Source", "Tambah Sumber Feed Tamu")).clicked() {
                        let mut src = self.profile.new_source(SourceKind::Guest);
                        src.name = "Guest".into();
                        src.device_id = extras::GUEST_RTMP_PORT.to_string();
                        self.active_scene_mut().sources.push(src);
                        self.sync_providers();
                    }
                    ui.label(egui::RichText::new("Platform co-host invite has no verified lawful endpoint; guest feed above is real RTMP. Invite errors are shown honestly, never faked.").size(11.0).color(DIM));
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Auto-Scene Switcher", "Pengganti Scene Otomatis")).strong().color(TEXT));
                    let lbl_as = self.tr2("Switch scene by foreground window title", "Ganti scene mengikuti judul jendela aktif");
                    ui.checkbox(&mut self.profile.auto_scene_enabled, lbl_as);
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Window contains", "Jendela mengandung"));
                        ui.text_edit_singleline(&mut self.auto_rule_window);
                        ui.label(self.tr2("Scene name", "Nama scene"));
                        ui.text_edit_singleline(&mut self.auto_rule_scene);
                        if ui.button(self.tr2("Add Rule", "Tambah Aturan")).clicked() {
                            self.profile.auto_scene_rules.push(extras::AutoSceneRule {
                                window_contains: self.auto_rule_window.clone(),
                                scene_name: self.auto_rule_scene.clone(),
                            });
                        }
                    });
                    let mut delete_rule: Option<usize> = None;
                    for (i, rule) in self.profile.auto_scene_rules.clone().iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(format!("\"{}\" -> {}", rule.window_contains, rule.scene_name)).size(11.5).color(DIM));
                            if ui.small_button(self.tr2("Delete", "Hapus")).clicked() {
                                delete_rule = Some(i);
                            }
                        });
                    }
                    if let Some(i) = delete_rule {
                        self.profile.auto_scene_rules.remove(i);
                    }
                    if !self.extras_status.is_empty() {
                        ui.separator();
                        ui.label(egui::RichText::new(&self.extras_status).size(11.5).color(AMBER));
                    }
                });
            });
        if !open {
            self.show_extras = false;
        }
    }


    fn scrcpy_bundled_present(&self) -> bool {
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                for cand in [
                    dir.join("scrcpy").join("scrcpy.exe"),
                    dir.join("scrcpy.exe"),
                    dir.join("scrcpy").join("scrcpy"),
                    dir.join("scrcpy"),
                ] {
                    if cand.exists() {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn extension_hub_dialog(&mut self, ctx: &egui::Context) {
        if self.hub_facts.is_none() {
            let plugins_dir = profile_path()
                .parent()
                .map(|p| p.join("plugins"))
                .unwrap_or_else(|| PathBuf::from("plugins"));
            self.hub_facts = Some(extras::ExtensionFacts {
                scrcpy: self.scrcpy_bundled_present() || extras::scrcpy_available().is_some(),
                cameras: capture::list_cameras().len(),
                face_model: true, // YuNet model is embedded in the exe
                browser_engine: browser::browser_engine_available(),
                plugins: extras::scan_plugins(&plugins_dir)
                    .map(|v| v.len())
                    .unwrap_or(0),
                airplay_receiver: extras::airplay_receiver_available().is_some(),
                bonjour: extras::bonjour_status().0,
                virtual_camera: self.profile.virtual_camera,
            });
        }
        let facts = self.hub_facts.unwrap();
        let mut open = true;
        let mut action: Option<&str> = None;
        egui::Window::new(self.tr("extension_hub"))
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Components are bundled with AdiStudio or detected on this PC. \
                         Nothing is downloaded silently and no restart is needed.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                ui.separator();
                for comp in extras::extension_components(facts) {
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().circle_filled(
                            dot.center(),
                            4.0,
                            if comp.ready { GREEN } else { AMBER },
                        );
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(comp.name).strong().color(TEXT).size(12.5),
                            );
                            ui.label(egui::RichText::new(&comp.status).size(11.0).color(DIM));
                        });
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let label = match comp.name {
                                    n if n.starts_with("Mobile Casting") => Some(("Open", "camera")),
                                    n if n.starts_with("Direct USB") => Some(("Open", "webcam")),
                                    n if n.starts_with("iPhone AirPlay") => Some(("Open", "airplay")),
                                    n if n.starts_with("Camera") => Some(("Open", "camera")),
                                    n if n.starts_with("Viewer Wishes") => Some(("Settings", "livefeed")),
                                    n if n.starts_with("Plugins") => Some(("Manage", "extras")),
                                    _ => None,
                                };
                                if let Some((label, act)) = label {
                                    if ui.button(label).clicked() {
                                        action = Some(act);
                                    }
                                }
                            },
                        );
                    });
                    ui.separator();
                }
                if ui.button(self.tr2("Refresh status", "Segarkan status")).clicked() {
                    action = Some("refresh");
                }
            });
        match action {
            Some("refresh") => self.hub_facts = None,
            Some("camera") => self.show_camera_devices = true,
            Some("webcam") => self.phone_popup = Some(extras::CastKind::AndroidUsbWebcam),
            Some("airplay") => self.phone_popup = Some(extras::CastKind::IphoneAirPlay),
            Some("livefeed") => self.show_live_feed_settings = true,
            Some("extras") => self.show_extras = true,
            _ => {}
        }
        if !open {
            self.show_extension_hub = false;
            self.hub_facts = None;
        }
    }

    fn camera_devices_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut add_camera: Option<(String, String)> = None;
        let mut popup: Option<extras::CastKind> = None;
        let mut refresh = false;
        egui::Window::new(self.tr("camera_devices"))
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(self.tr2("Cameras / capture cards", "Kamera / capture card")).strong().color(TEXT),
                );
                let cameras = capture::list_cameras();
                if cameras.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No camera detected. Plug in a webcam/capture card, then Refresh.",
                        )
                        .size(11.5)
                        .color(AMBER),
                    );
                }
                for cam in &cameras {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&cam.name).size(12.0).color(TEXT));
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(self.tr2("Add as Source", "Tambah sebagai Sumber")).clicked() {
                                    add_camera = Some((cam.id.clone(), cam.name.clone()));
                                }
                            },
                        );
                    });
                }
                if ui.button(self.tr("refresh_devices")).clicked() {
                    refresh = true;
                }
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Phone cast", "Cast HP")).strong().color(TEXT));
                for kind in [
                    extras::CastKind::AndroidUsb,
                    extras::CastKind::AndroidWifi,
                    extras::CastKind::AndroidUsbWebcam,
                    extras::CastKind::IphoneUsb,
                    extras::CastKind::IphoneAirPlay,
                ] {
                    if ui.button(kind.label()).clicked() {
                        popup = Some(kind);
                    }
                }
                if !self.cast_status.is_empty() {
                    ui.label(egui::RichText::new(&self.cast_status).size(11.5).color(AMBER));
                }
            });
        if refresh {
            self.refresh_devices();
        }
        if let Some((id, name)) = add_camera {
            let mut src = self.profile.new_source(SourceKind::Camera);
            src.name = name;
            src.device_id = id;
            self.active_scene_mut().sources.push(src);
            self.sync_providers();
            self.notice = Some("Camera source added.".into());
        }
        if let Some(kind) = popup {
            self.phone_popup = Some(kind);
            self.bonjour_cache = None;
        }
        if !open {
            self.show_camera_devices = false;
        }
    }

    fn phone_popup_dialog(&mut self, ctx: &egui::Context) {
        let kind = match self.phone_popup {
            Some(k) => k,
            None => return,
        };
        if kind == extras::CastKind::IphoneAirPlay && self.bonjour_cache.is_none() {
            self.bonjour_cache = Some(extras::bonjour_status());
        }
        let mut open = true;
        let mut launch = false;
        let mut disconnect = false;
        let mut add_mobile_cast = false;
        let mut recheck_bonjour = false;
        let mut iphone_connect = false;
        let mut iphone_disconnect = false;
        egui::Window::new(kind.label())
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                match kind {
                    extras::CastKind::AndroidUsb => {
                        ui.label(self.tr2("1. Enable USB debugging on the Android phone.", "1. Aktifkan USB debugging di HP Android."));
                        ui.label(self.tr2("2. Connect the USB data cable and approve the prompt on the phone.", "2. Sambungkan kabel data USB dan setujui prompt di HP."));
                        ui.label(self.tr2("3. Start, then add the scrcpy window as Window/Game Capture.", "3. Mulai, lalu tambahkan jendela scrcpy sebagai Window/Game Capture."));
                    }
                    extras::CastKind::AndroidWifi => {
                        ui.label(self.tr2("Phone and PC must be on the same Wi-Fi. First connect once by USB and run adb tcpip, or use the phone's wireless debugging address.", "HP dan PC harus satu Wi-Fi. Sambungkan sekali via USB dan jalankan adb tcpip, atau pakai alamat wireless debugging HP."));
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Phone IP:port", "IP:port HP"));
                            ui.text_edit_singleline(&mut self.cast_addr);
                        });
                    }
                    extras::CastKind::AndroidUsbWebcam => {
                        ui.label(self.tr2("Android 14+: the phone camera becomes a webcam over USB (scrcpy camera source). Enable USB debugging and approve on the phone.", "Android 14+: kamera HP jadi webcam via USB (scrcpy camera source). Aktifkan USB debugging dan setujui di HP."));
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Lens", "Lensa"));
                            if ui.selectable_label(self.cast_camera_back, self.tr2("Back", "Belakang")).clicked() {
                                self.cast_camera_back = true;
                            }
                            if ui.selectable_label(!self.cast_camera_back, self.tr2("Front", "Depan")).clicked() {
                                self.cast_camera_back = false;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Rotation", "Rotasi"));
                            for rot in [0u32, 90, 180, 270] {
                                if ui
                                    .selectable_label(
                                        self.cast_rotation == rot,
                                        format!("{rot}"),
                                    )
                                    .clicked()
                                {
                                    self.cast_rotation = rot;
                                }
                            }
                        });
                        let lbl_mic = self.tr2("Phone microphone", "Mikrofon HP");
                        ui.checkbox(&mut self.cast_mic, lbl_mic);
                    }
                    extras::CastKind::IphoneUsb => {
                        ui.label(self.tr2(
                            "1. iOS 17.4+, Developer Mode on (Settings > Privacy & Security), Apple Devices/iTunes installed by you.",
                            "1. iOS 17.4+, Developer Mode nyala (Pengaturan > Privasi & Keamanan), Apple Devices/iTunes kamu pasang sendiri.",
                        ));
                        ui.label(self.tr2(
                            "2. Connect USB, unlock iPhone, tap Trust This Computer.",
                            "2. Sambungkan USB, buka kunci iPhone, ketuk Trust This Computer.",
                        ));
                        ui.label(self.tr2(
                            "3. Connect adds the iPhone USB source; status shows below and in source Properties.",
                            "3. Connect menambahkan sumber iPhone USB; status tampil di bawah dan di Properties sumber.",
                        ));
                        ui.horizontal(|ui| {
                            if ui.button(self.tr2("Connect", "Sambungkan")).clicked() {
                                iphone_connect = true;
                            }
                            if ui.button(self.tr2("Disconnect", "Putuskan")).clicked() {
                                iphone_disconnect = true;
                            }
                            if ui.button(self.tr2("Check Service", "Cek Service")).clicked() {
                                let (_ok, msg) = extras::iphone_usb_preflight();
                                self.iphone_usb_status = msg;
                            }
                        });
                        // Live status from the iPhone USB provider, if present.
                        let iphone_src = self
                            .profile
                            .scenes
                            .iter()
                            .flat_map(|sc| sc.sources.iter())
                            .find(|src| src.kind == SourceKind::IphoneUsb)
                            .map(|src| src.id);
                        if let Some(id) = iphone_src {
                            if let Some(state) = self.providers.state(id) {
                                let st = state.lock().unwrap();
                                if st.running {
                                    ui.label(egui::RichText::new(format!(
                                        "Live - {}x{} - {:.0} FPS",
                                        st.width, st.height, st.fps
                                    )).size(11.5).color(GREEN));
                                } else if let Some(err) = &st.error {
                                    ui.label(egui::RichText::new(err).size(11.5).color(AMBER));
                                }
                            }
                        } else if !self.iphone_usb_status.is_empty() {
                            ui.label(
                                egui::RichText::new(&self.iphone_usb_status)
                                    .size(11.5)
                                    .color(AMBER),
                            );
                        }
                        hint_text(ui, self.tr2("Alternative: Mobile Cast (RTMP) source is in Add Source if USB is not available.", "Alternatif: sumber Mobile Cast (RTMP) ada di Tambah Sumber kalau USB tidak tersedia."));
                    }
                    extras::CastKind::IphoneAirPlay => {
                        if let Some((running, status)) = &self.bonjour_cache {
                            ui.label(
                                egui::RichText::new(status)
                                    .size(12.0)
                                    .color(if *running { GREEN } else { AMBER }),
                            );
                        }
                        if ui.button(self.tr2("Re-check Bonjour", "Cek Ulang Bonjour")).clicked() {
                            recheck_bonjour = true;
                        }
                        ui.label(self.tr2("On iPhone: Control Center > Screen Mirroring > AdiStudio (same Wi-Fi). AirPlay receivers are GPL, so AdiStudio only launches one you installed yourself (e.g. UxPlay).", "Di iPhone: Control Center > Screen Mirroring > AdiStudio (Wi-Fi sama). Receiver AirPlay itu GPL, jadi AdiStudio hanya menjalankan yang kamu pasang sendiri (mis. UxPlay)."));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if kind != extras::CastKind::IphoneUsb
                        && ui.button(self.tr2("Start", "Mulai")).clicked()
                    {
                        launch = true;
                    }
                    if self.cast_child.is_some() && ui.button(self.tr2("Disconnect", "Putuskan")).clicked() {
                        disconnect = true;
                    }
                });
                if !self.cast_status.is_empty() {
                    ui.label(egui::RichText::new(&self.cast_status).size(11.5).color(DIM));
                }
            });
        if recheck_bonjour {
            self.bonjour_cache = None;
        }
        if iphone_connect {
            let exists = self
                .active_scene_mut()
                .sources
                .iter()
                .any(|src| src.kind == SourceKind::IphoneUsb);
            if !exists {
                let src = self.profile.new_source(SourceKind::IphoneUsb);
                self.active_scene_mut().sources.push(src);
            }
            self.sync_providers();
            self.iphone_usb_status =
                "iPhone USB source added. Follow the status in this popup / Properties.".into();
        }
        if iphone_disconnect {
            for scene in &mut self.profile.scenes {
                scene.sources.retain(|src| src.kind != SourceKind::IphoneUsb);
            }
            self.sync_providers();
            self.iphone_usb_status = "iPhone USB disconnected.".into();
        }
        if add_mobile_cast {
            let src = self.profile.new_source(SourceKind::MobileCast);
            self.active_scene_mut().sources.push(src);
            self.sync_providers();
            self.cast_status =
                "Mobile Cast source added. Publish RTMP from your phone app to this PC (see source Properties).".into();
        }
        if disconnect {
            if let Some(mut child) = self.cast_child.take() {
                let _ = child.kill();
                let _ = child.wait();
                self.cast_status = "Disconnected.".into();
            }
        }
        if launch {
            if let Some(mut old) = self.cast_child.take() {
                let _ = old.kill();
                let _ = old.wait();
            }
            let opts = extras::CastOptions {
                camera_back: self.cast_camera_back,
                rotation: self.cast_rotation,
                mic: self.cast_mic,
            };
            match extras::launch_cast_child(kind, &self.cast_addr.clone(), opts) {
                Ok((child, msg)) => {
                    self.cast_child = Some(child);
                    self.cast_status = msg;
                }
                Err(e) => self.cast_status = e,
            }
        }
        if !open {
            self.phone_popup = None;
        }
    }

    fn live_feed_settings_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("Live Feed Settings / LIVE Widgets", "Pengaturan Live Feed / Widget LIVE"))
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                    ui.label(egui::RichText::new(self.tr2("Event filter", "Filter event")).strong().color(TEXT));
                    ui.horizontal(|ui| {
                        for (value, label) in [
                            ("all", self.tr2("All", "Semua")),
                            ("chat", "Chat"),
                            ("gifts", self.tr2("Gifts", "Hadiah")),
                            ("activity", self.tr2("Activity", "Aktivitas")),
                        ] {
                            if ui
                                .selectable_label(self.profile.live_feed_filter == value, label)
                                .clicked()
                            {
                                self.profile.live_feed_filter = value.to_string();
                            }
                        }
                    });
                    let lbl_join = self.tr2("Show join events", "Tampilkan event bergabung");
                    ui.checkbox(&mut self.profile.live_feed_show_join, lbl_join);
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Event text size", "Ukuran teks event"));
                        ui.add(
                            egui::Slider::new(&mut self.profile.live_feed_font_px, 9.0..=20.0)
                                .suffix(" px"),
                        );
                    });
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("On-screen widgets", "Widget di layar")).strong().color(TEXT));
                    let lbl_alert = self.tr2("Gift/Follow Alerts", "Alert Hadiah/Follow");
                ui.checkbox(&mut self.profile.alert_box, lbl_alert);
                    let lbl_vw2 = self.tr2("Viewer Wishes (local standings from real gifts)", "Viewer Wishes (peringkat lokal dari hadiah nyata)");
                    ui.checkbox(&mut self.profile.viewer_wishes, lbl_vw2);
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Chatbox messages", "Pesan chatbox"));
                        ui.add(
                            egui::DragValue::new(&mut self.profile.chatbox_message_limit)
                                .range(1..=200),
                        );
                    });
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Alert sound per event", "Suara alert per event")).strong().color(TEXT));
                    for (label, field) in [
                        (self.tr2("Gift sound", "Suara hadiah"), 0usize),
                        (self.tr2("Follow sound", "Suara follow"), 1usize),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            let current = if field == 0 {
                                self.profile.alert_sound_gift.clone()
                            } else {
                                self.profile.alert_sound_follow.clone()
                            };
                            egui::ComboBox::from_id_salt(label)
                                .selected_text(if current.is_empty() {
                                    "Off".to_string()
                                } else {
                                    current.clone()
                                })
                                .show_ui(ui, |ui| {
                                    let mut pick = |ui: &mut egui::Ui, value: &str, text: &str| {
                                        if ui.selectable_label(current == value, text).clicked() {
                                            if field == 0 {
                                                self.profile.alert_sound_gift =
                                                    value.to_string();
                                            } else {
                                                self.profile.alert_sound_follow =
                                                    value.to_string();
                                            }
                                        }
                                    };
                                    pick(ui, "", "Off");
                                    for pad in audio::BUILTIN_PADS {
                                        pick(ui, pad, pad);
                                    }
                                });
                            let test_pad = if field == 0 {
                                self.profile.alert_sound_gift.clone()
                            } else {
                                self.profile.alert_sound_follow.clone()
                            };
                            if !test_pad.is_empty() && ui.button(self.tr2("Test", "Tes")).clicked() {
                                let _ = audio::play_soundboard(
                                    &self.audio_state,
                                    &format!("builtin:{test_pad}"),
                                    0.8,
                                );
                            }
                        });
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Text-to-Speech (read chat aloud)", "Text-to-Speech (bacakan chat)")).strong().color(TEXT));
                    let lbl_tts = self.tr2("Read chat/gift/follow aloud", "Bacakan chat/hadiah/follow");
                    ui.checkbox(&mut self.profile.tts_enabled, lbl_tts);
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Blocked users (comma separated)", "Pengguna diblokir (pisah koma)"));
                        ui.text_edit_singleline(&mut self.profile.tts_blocked_users);
                    });
                    ui.separator();
                    ui.label(egui::RichText::new(self.tr2("Pop-out window", "Jendela pop-out")).strong().color(TEXT));
                    let lbl_top = self.tr2("Always on top / pin", "Selalu di atas / pin");
                    ui.checkbox(&mut self.profile.popout_always_on_top, lbl_top);
                    let lbl_ct = self.tr2("Click-through (turn off here to unlock)", "Tembus klik (matikan di sini untuk membuka)");
                    ui.checkbox(&mut self.profile.popout_click_through, lbl_ct);
                    let lbl_pin = self.tr2("Pinned Join Bar", "Bar Bergabung Terpin");
                    ui.checkbox(&mut self.profile.pin_join_bar, lbl_pin);
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Opacity", "Opasitas"));
                        ui.add(
                            egui::Slider::new(&mut self.profile.popout_opacity, 0.3..=1.0),
                        );
                    });
                    if ui.button(self.tr2("Open Stats Window", "Buka Jendela Statistik")).clicked() {
                        self.live_feed_popout = true;
                    }
                });
            });
        if !open {
            self.show_live_feed_settings = false;
        }
    }

    fn welcome_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr("welcome"))
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Language / Bahasa")
                        .strong()
                        .color(TEXT),
                );
                ui.horizontal(|ui| {
                    if ui.radio(!self.language_id, "English").clicked() {
                        self.language_id = false;
                        self.profile.language_id = false;
                    }
                    if ui.radio(self.language_id, "Bahasa Indonesia").clicked() {
                        self.language_id = true;
                        self.profile.language_id = true;
                    }
                });
                ui.label(
                    egui::RichText::new(if self.language_id {
                        "Bahasa Indonesia aktif di seluruh label utama."
                    } else {
                        "English is active across the main labels."
                    })
                    .size(11.5)
                    .color(DIM),
                );
                ui.add_space(6.0);
                ui.add_space(6.0);
                ui.label(egui::RichText::new(self.tr2("First LIVE in 3 steps", "LIVE pertama dalam 3 langkah")).strong().color(TEXT));
                ui.label(self.tr2("1. Masuk (isolated TikTok window)  2. Add a capture source (+)  3. Atur Siaran, then Mulai LIVE", "1. Masuk (jendela TikTok terisolasi)  2. Tambah sumber capture (+)  3. Atur Siaran, lalu Mulai LIVE"));
                ui.add_space(6.0);
                ui.label(egui::RichText::new(self.tr2("UI scale", "Skala UI")).strong().color(TEXT));
                ui.horizontal(|ui| {
                    for scale in [1.0f32, 1.1, 1.25, 1.5] {
                        if ui
                            .radio(
                                (self.ui_scale - scale).abs() < 0.01,
                                format!("{}%", (scale * 100.0) as i32),
                            )
                            .clicked()
                        {
                            self.ui_scale = scale;
                            self.profile.ui_scale_percent = (scale * 100.0) as u32;
                            ctx.set_pixels_per_point(scale);
                        }
                    }
                });
                if ui.button(self.tr2("Reset scale 100% (Ctrl+0)", "Reset skala 100% (Ctrl+0)")).clicked() {
                    self.ui_scale = 1.0;
                    self.profile.ui_scale_percent = 100;
                    ctx.set_pixels_per_point(1.0);
                }
            });
        if !open {
            self.show_welcome = false;
        }
    }

    fn tutorial_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr("tutorial"))
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                for (i, step) in [
                    self.tr2("Sign in: Masuk button, then the isolated TikTok window (QR or password there).", "Masuk: tombol Masuk, lalu jendela TikTok terisolasi (QR atau kata sandi di sana)."),
                    self.tr2("Pick Landscape 16:9 or Portrait 9:16 in the Scenes dock.", "Pilih Mendatar 16:9 atau Tegak 9:16 di dock Scene."),
                    self.tr2("Add sources with + in Sources (Game/Window/Display Capture, Camera, Browser, Media).", "Tambah sumber pakai + di Sumber (Capture Game/Jendela/Layar, Kamera, Browser, Media)."),
                    self.tr2("Check Suara Komputer / Mikrofon levels in the mixer; red Muted means silent.", "Cek level Suara Komputer / Mikrofon di mixer; Senyap merah artinya bisu."),
                    self.tr2("Record a short test and play it back to check crop, overlay and sound.", "Rekam tes pendek lalu putar untuk cek crop, overlay, dan suara."),
                    self.tr2("Atur Siaran: set title/category, Create LIVE Room (URL + key fill automatically).", "Atur Siaran: isi judul/kategori, Buat Room LIVE (URL + key terisi otomatis)."),
                    self.tr2("Press Mulai LIVE. Chat/gifts appear in Live Feed if the platform returns them; Jeda Tampilan is local only.", "Tekan Mulai LIVE. Chat/hadiah tampil di Live Feed kalau platform mengembalikannya; Jeda Tampilan hanya lokal."),
                ]
                .iter()
                .enumerate()
                {
                    ui.label(format!("{}. {}", i + 1, step));
                }
            });
        if !open {
            self.show_tutorial = false;
        }
    }

    fn goody_bag_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("Goody Bag (Local)", "Goody Bag (Lokal)"))
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Local draw from unique chatters in this session. No coins, no platform API; the official Goody Bag depends on platform eligibility.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                let events = self.live.state.lock().unwrap().events.clone();
                let mut chatters: Vec<String> = Vec::new();
                for e in events.iter().filter(|e| e.kind == "chat") {
                    if !chatters.contains(&e.user) {
                        chatters.push(e.user.clone());
                    }
                }
                ui.label(format!("Unique chatters: {}", chatters.len()));
                if ui.button(self.tr2("Draw Winner", "Undi Pemenang")).clicked() {
                    if chatters.is_empty() {
                        self.goody_winner = "No chatters yet. Connect Live Feed first.".into();
                    } else {
                        let seed = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos() as usize)
                            .unwrap_or(0);
                        self.goody_winner = format!("Winner: {}", chatters[seed % chatters.len()]);
                    }
                }
                if !self.goody_winner.is_empty() {
                    ui.label(egui::RichText::new(&self.goody_winner).strong().color(AMBER));
                }
            });
        if !open {
            self.show_goody_bag = false;
        }
    }

    fn live_summary_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("LIVE Summary", "Ringkasan LIVE"))
            .open(&mut open)
            .collapsible(false)
            .default_width(480.0)
            .show(ctx, |ui| {
                let events = self.live.state.lock().unwrap().events.clone();
                let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
                ui.label(format!(
                    "Chats {} - Gifts {} - Follows {} - Joins {}",
                    count("chat"),
                    count("gift"),
                    count("follow"),
                    count("join")
                ));
                let mut gifters: Vec<(String, u64)> = Vec::new();
                for e in events.iter().filter(|e| e.kind == "gift") {
                    let pts = e.diamond_count * e.gift_count.max(1);
                    if let Some(g) = gifters.iter_mut().find(|g| g.0 == e.user) {
                        g.1 += pts;
                    } else {
                        gifters.push((e.user.clone(), pts));
                    }
                }
                gifters.sort_by(|a, b| b.1.cmp(&a.1));
                if !gifters.is_empty() {
                    ui.label(egui::RichText::new(self.tr2("Top Gifters", "Top Gifter")).strong().color(TEXT));
                    for (user, pts) in gifters.iter().take(10) {
                        ui.label(format!("{user} - {pts} pts"));
                    }
                }
                if ui.button(self.tr2("Copy Summary", "Salin Ringkasan")).clicked() {
                    let text = format!(
                        "AdiStudio LIVE Summary: chats {} gifts {} follows {} joins {}",
                        count("chat"),
                        count("gift"),
                        count("follow"),
                        count("join")
                    );
                    ui.ctx().copy_text(text);
                    self.notice = Some("Summary copied.".into());
                }
            });
        if !open {
            self.show_live_summary = false;
        }
    }

    fn start_qr_thread(&mut self) {
        // Legacy fallback only, gated: a persisted cooldown (set on
        // platform rate-limit / expiry) blocks new attempts even
        // after restarting the app.
        if let platform::QrGate::CoolingDown { remaining_secs } =
            platform::qr_gate(self.profile.qr_cooldown_until_unix, platform::now_unix())
        {
            self.qr_status = format!(
                "QR panel dikunci {} menit {} detik lagi (cooldown percobaan platform). Pakai cara utama: Login di Jendela TikTok.",
                remaining_secs / 60,
                remaining_secs % 60
            );
            return;
        }
        self.qr_cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.qr_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.qr_rx = Some(rx);
        self.qr_texture = None;
        self.qr_status = "Membuat satu kode QR...".into();
        std::thread::spawn(move || {
            // ONE QR per explicit click. No auto-refresh: an expired
            // or rate-limited QR stops here and locks behind a
            // cooldown instead of inviting repeated scans into the
            // platform's "Maximum number of attempts" refusal.
            let mut qr = match platform::qr_login_start() {
                Ok(qr) => qr,
                Err(e) => {
                    let _ = tx.send(QrEvent::Error(
                        format!("{e} Pakai cara utama: Login di Jendela TikTok."),
                        platform::QR_RETRY_COOLDOWN_SECS,
                    ));
                    return;
                }
            };
            if platform::qr_start_decision(qr.csrf_missing)
                == platform::QrStartDecision::AbortNoCsrf
            {
                // Proven 2026-12-26: without passport_csrf_token the
                // phone confirm is refused. Do not show or poll a
                // QR that cannot succeed; that only burns attempts.
                let _ = tx.send(QrEvent::Error(
                    format!(
                        "Platform tidak memberi token QR untuk jaringan ini, jadi QR panel tidak ditampilkan (konfirmasi di HP pasti ditolak). Pakai cara utama: Login di Jendela TikTok. [{}]",
                        platform::qr_diag(&qr)
                    ),
                    platform::QR_RETRY_COOLDOWN_SECS,
                ));
                return;
            }
            if tx.send(QrEvent::Qr(qr.qr_url.clone())).is_err() {
                return;
            }
            let _ = tx.send(QrEvent::Status(format!(
                "Scan sekali saja, lalu ketuk Konfirmasi di HP. QR ini tidak diperbarui otomatis. [{}]",
                platform::qr_diag(&qr)
            )));
            let mut transient_shown = false;
            let mut first_poll = true;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                if first_poll {
                    first_poll = false;
                } else {
                    std::thread::sleep(Duration::from_millis(platform::QR_POLL_MS));
                }
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                match platform::qr_login_poll(&mut qr) {
                    Ok(platform::QrPoll::Confirmed(session)) => {
                        let _ = tx.send(QrEvent::Done(session));
                        return;
                    }
                    Ok(platform::QrPoll::Expired) => {
                        let _ = tx.send(QrEvent::Error(
                            "QR kedaluwarsa dan tidak dibuat ulang otomatis (supaya percobaanmu tidak dibatasi platform). Pakai cara utama: Login di Jendela TikTok.".into(),
                            platform::QR_RETRY_COOLDOWN_SECS,
                        ));
                        return;
                    }
                    Ok(platform::QrPoll::Waiting(platform::QrStatus::Scanned)) => {
                        let _ = tx.send(QrEvent::Status(
                            "Sudah discan! Sekarang ketuk Konfirmasi / Confirm di aplikasi TikTok HP kamu.".into(),
                        ));
                    }
                    Ok(platform::QrPoll::Waiting(platform::QrStatus::RateLimited(desc))) => {
                        // First rate-limit = stop. Polling/scanning
                        // through it only extends the cooldown.
                        let _ = tx.send(QrEvent::Error(
                            format!(
                                "Platform membatasi percobaan QR ({desc}). QR panel berhenti dan dikunci 10 menit — jangan scan lagi. Pakai cara utama: Login di Jendela TikTok. [{}]",
                                platform::qr_diag(&qr)
                            ),
                            platform::QR_RATE_LIMIT_COOLDOWN_SECS,
                        ));
                        return;
                    }
                    Ok(platform::QrPoll::Waiting(platform::QrStatus::Transient(msg))) => {
                        if !transient_shown {
                            transient_shown = true;
                            let _ = tx.send(QrEvent::Status(msg));
                        }
                    }
                    Ok(platform::QrPoll::Waiting(_)) => {}
                    Err(e) => {
                        let _ = tx.send(QrEvent::Error(
                            format!("{e} Pakai cara utama: Login di Jendela TikTok."),
                            platform::QR_RETRY_COOLDOWN_SECS,
                        ));
                        return;
                    }
                }
            }
        });
    }

    fn start_auto_import(&mut self, wait_for_browser_login: bool) {
        self.auto_cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.auto_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.auto_rx = Some(rx);
        self.auto_status = "Mencari sesi TikTok di browser kamu...".into();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(300);
            // Sessions the platform already rejected this run
            // (stale Brave session found before the isolated
            // login completes). Previously verification ran on
            // the UI thread and failure ended polling forever,
            // so a stale session permanently blocked login.
            let mut rejected: Vec<String> = Vec::new();
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                match browser_login::scan_browsers_mode(wait_for_browser_login) {
                    (Some((browser, mut session)), _report) => {
                        let fingerprint = session
                            .cookies
                            .get("sessionid")
                            .cloned()
                            .unwrap_or_default();
                        if rejected.contains(&fingerprint) {
                            // Already rejected; keep waiting for
                            // the fresh isolated-profile login.
                        } else {
                            match platform::fetch_account(&mut session) {
                                Ok(_name) => {
                                    let _ = tx.send(AutoEvent::Found(browser, session));
                                    return;
                                }
                                Err(e) => {
                                    rejected.push(fingerprint);
                                    if !wait_for_browser_login {
                                        let _ = tx.send(AutoEvent::Error(format!(
                                            "Sesi dari {browser} ditolak platform (mungkin kedaluwarsa): {e} Login ulang di browser lalu coba lagi."
                                        )));
                                        return;
                                    }
                                    let _ = tx.send(AutoEvent::Status(format!(
                                        "Sesi lama dari {browser} ditolak platform, diabaikan. Menunggu kamu selesai login di jendela TikTok... otomatis terdeteksi."
                                    )));
                                }
                            }
                        }
                    }
                    (None, report) => {
                        if !wait_for_browser_login {
                            let _ = tx.send(AutoEvent::Error(format!(
                                "Belum ada akun TikTok yang login di browser. Hasil cek: {}. Ketuk tombol di bawah: AdiStudio membuka tiktok.com/login, kamu login di sana, sisanya otomatis.",
                                report.join("; ")
                            )));
                            return;
                        }
                        let _ = tx.send(AutoEvent::Status(format!(
                            "Menunggu kamu selesai login di browser... otomatis terdeteksi. Hasil cek terakhir: {}",
                            report.join("; ")
                        )));
                    }
                }
                if wait_for_browser_login && Instant::now() > deadline {
                    let _ = tx.send(AutoEvent::Error(
                        "Menunggu login browser kehabisan waktu (5 menit). Coba lagi.".into(),
                    ));
                    return;
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        });
    }

    fn signin_dialog(&mut self, ctx: &egui::Context) {
        // Drain QR thread events.
        let qr_events: Vec<QrEvent> = match &self.qr_rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        {
            for ev in qr_events {
                match ev {
                    QrEvent::Qr(url) => {
                        match qrcode::QrCode::new(url.as_bytes()) {
                            Ok(code) => {
                                let modules = code.to_colors();
                                let w = code.width();
                                let scale = 6usize;
                                let mut pixels =
                                    vec![egui::Color32::WHITE; w * scale * w * scale];
                                for y in 0..w {
                                    for x in 0..w {
                                        if modules[y * w + x] == qrcode::Color::Dark {
                                            for dy in 0..scale {
                                                for dx in 0..scale {
                                                    pixels[(y * scale + dy) * (w * scale)
                                                        + x * scale
                                                        + dx] = egui::Color32::BLACK;
                                                }
                                            }
                                        }
                                    }
                                }
                                let image =
                                    egui::ColorImage::new([w * scale, w * scale], pixels);
                                self.qr_texture = Some(ctx.load_texture(
                                    "qr-login",
                                    image,
                                    egui::TextureOptions::NEAREST,
                                ));
                            }
                            Err(e) => self.qr_status = format!("QR gagal digambar: {e}"),
                        }
                    }
                    QrEvent::Status(s) => self.qr_status = s,
                    QrEvent::Done(session) => {
                        let name = session.username.clone();
                        let _ = platform::save_account(&browser_login::current_profile_id(), &session);
                        self.session = Some(session);
                        self.qr_rx = None;
                        self.qr_texture = None;
                        self.show_signin = false;
                        self.notice = Some(format!("Login sebagai @{name}"));
                    }
                    QrEvent::Error(e, cooldown_secs) => {
                        self.qr_status = e;
                        self.qr_rx = None;
                        self.qr_texture = None;
                        if cooldown_secs > 0 {
                            self.profile.qr_cooldown_until_unix = platform::qr_cooldown_until(
                                platform::now_unix(),
                                cooldown_secs,
                            );
                            save_profile(&self.profile);
                        }
                    }
                }
            }
            if self.qr_rx.is_some() {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        // Drain auto-import events; verify account before offering it.
        let auto_events: Vec<AutoEvent> = match &self.auto_rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        {
            for ev in auto_events {
                match ev {
                    AutoEvent::Status(s) => self.auto_status = s,
                    AutoEvent::Found(browser, session) => {
                        // Already verified against the platform in
                        // the polling thread; offer confirmation.
                        self.auto_rx = None;
                        self.auto_status = format!(
                            "Akun terdeteksi dari {browser}: @{}. Pastikan ini akun kamu, lalu ketuk Pakai Akun Ini.",
                            session.username
                        );
                        self.pending_session = Some((browser, session));
                    }
                    AutoEvent::Error(e) => {
                        self.auto_status = e;
                        self.auto_rx = None;
                    }
                }
            }
            if self.auto_rx.is_some() {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        let mut open = true;
        egui::Window::new(self.tr2("Sign In", "Masuk"))
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Login pakai akun kamu sendiri saja. Koneksi unofficial: platform bisa membatasi client unofficial, AdiStudio tidak pernah mengklaim ini aman, tidak pernah minta password, dan sesi hanya disimpan di PC ini (penyimpanan terproteksi Windows).",
                    )
                    .size(11.5)
                    .color(AMBER),
                );
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Cara utama (disarankan): Login di Jendela TikTok")
                        .strong()
                        .size(15.0)
                        .color(TEXT),
                );
                ui.label(
                    egui::RichText::new(
                        "1. Centang kotak persetujuan di bawah.\n2. Ketuk tombol besar \"Login di Jendela TikTok\".\n3. Jendela TikTok asli terbuka: scan QR di jendela itu pakai HP, atau login pakai password di sana.\n4. Selesai login, biarkan jendelanya terbuka sebentar: AdiStudio mengambil sesinya otomatis dan jendelanya tertutup sendiri. Kalau status di bawah tidak berubah lebih dari 10 detik, tutup jendela TikTok-nya — sesi tetap diambil.",
                    )
                    .size(12.0)
                    .color(DIM),
                );
                ui.checkbox(
                    &mut self.auto_consent,
                    "Saya setuju AdiStudio membaca sesi TikTok dari browser saya sendiri di PC ini",
                );
                if !self.auto_consent {
                    ui.label(
                        egui::RichText::new("Centang dulu kotak di atas, tombol loginnya langsung aktif.")
                            .size(11.5)
                            .color(AMBER),
                    );
                }
                // 1.0.41: main path first and biggest; adding a
                // fresh account is the small secondary option below.
                if ui
                    .add_enabled(
                        self.auto_consent && self.auto_rx.is_none(),
                        egui::Button::new(
                            egui::RichText::new("Login di Jendela TikTok (QR/Password) + Otomatis")
                                .strong()
                                .size(15.0),
                        )
                        .min_size(egui::vec2(ui.available_width(), 48.0)),
                    )
                    .clicked()
                {
                    // Proven pattern: isolated login window (own
                    // profile, real visible QR page), then poll
                    // that profile + user browsers.
                    match browser_login::open_login_window() {
                        Ok(_) => {}
                        Err(_) => open_url("https://www.tiktok.com/login/qrcode"),
                    }
                    self.start_auto_import(true);
                }
                if ui
                    .add_enabled(
                        self.auto_consent && self.auto_rx.is_none(),
                        egui::Button::new(
                            egui::RichText::new("Tambah Akun Baru (profil kosong, bukan akun lama)")
                                .size(11.5),
                        )
                        .min_size(egui::vec2(0.0, 24.0)),
                    )
                    .clicked()
                {
                    // Fresh empty browser profile: never lands in
                    // the previous account's Edge session.
                    browser_login::close_login_window();
                    browser_login::new_account_profile();
                    match browser_login::open_login_window() {
                        Ok(_) => {}
                        Err(_) => open_url("https://www.tiktok.com/login/qrcode"),
                    }
                    self.start_auto_import(true);
                }
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Sudah login TikTok di Edge/Chrome/Brave/Firefox?")
                            .size(11.5)
                            .color(DIM),
                    );
                    if ui
                        .add_enabled(
                            self.auto_consent && self.auto_rx.is_none(),
                            egui::Button::new("Ambil Sesi dari Browser Otomatis"),
                        )
                        .clicked()
                    {
                        self.start_auto_import(false);
                    }
                    if self.auto_rx.is_some() && ui.button("Batal").clicked() {
                        self.auto_cancel.store(true, Ordering::SeqCst);
                        self.auto_rx = None;
                        self.auto_status = "Dibatalkan.".into();
                    }
                });
                if !self.auto_status.is_empty() {
                    ui.label(egui::RichText::new(&self.auto_status).size(11.5).color(DIM));
                }
                if let Some((browser, session)) = &self.pending_session {
                    ui.label(
                        egui::RichText::new(format!(
                            "Terdeteksi dari {browser}: @{} ({})",
                            session.username, session.display_name
                        ))
                        .strong()
                        .color(TEXT),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Pakai Akun Ini").clicked() {
                            if let Some((_, session)) = self.pending_session.take() {
                                let name = session.username.clone();
                                let _ = platform::save_account(&browser_login::current_profile_id(), &session);
                                self.session = Some(session);
                                // Session captured; close the
                                // isolated login window for her.
                                browser_login::close_login_window();
                                self.show_signin = false;
                                self.notice = Some(format!("Login sebagai @{name}"));
                            }
                        }
                        if ui.button("Bukan Akun Saya").clicked() {
                            self.pending_session = None;
                            self.auto_status =
                                "Dibatalkan. Login akun yang benar di browser, lalu coba lagi."
                                    .into();
                        }
                    });
                }
                ui.add_space(10.0);
                ui.separator();
                egui::CollapsingHeader::new(
                    "Cara lama: QR di panel AdiStudio (tidak disarankan)",
                )
                .default_open(false)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(
                            "Jujur: QR panel ini sering dibatasi platform (\"Maximum number of attempts reached\") dan konfirmasi di HP bisa ditolak. Cara utama di atas jauh lebih bisa diandalkan. Kalau tetap mau coba: satu QR saja, scan sekali, jangan diulang-ulang — kena batas = dikunci 10 menit.",
                        )
                        .size(11.5)
                        .color(AMBER),
                    );
                    ui.label(
                        egui::RichText::new(
                            "1. Buka aplikasi TikTok di HP (sudah login akun kamu).\n2. Ketuk Profil (kanan bawah) > menu garis tiga (kanan atas) > Kode QR saya / My QR code.\n3. Ketuk ikon scan di pojok, arahkan ke QR di sini.\n4. Ketuk Konfirmasi di HP.",
                        )
                        .size(11.5)
                        .color(DIM),
                    );
                    let gate = platform::qr_gate(
                        self.profile.qr_cooldown_until_unix,
                        platform::now_unix(),
                    );
                    ui.horizontal(|ui| {
                        match gate {
                            platform::QrGate::Allowed => {
                                if self.qr_rx.is_none()
                                    && ui
                                        .button("Saya paham, tampilkan QR sekali saja")
                                        .clicked()
                                {
                                    self.start_qr_thread();
                                }
                            }
                            platform::QrGate::CoolingDown { remaining_secs } => {
                                ui.add_enabled(
                                    false,
                                    egui::Button::new(format!(
                                        "QR dikunci, coba lagi dalam {}:{:02}",
                                        remaining_secs / 60,
                                        remaining_secs % 60
                                    )),
                                );
                                ui.ctx()
                                    .request_repaint_after(Duration::from_secs(1));
                            }
                        }
                        if self.qr_rx.is_some() && ui.button("Berhenti").clicked() {
                            self.qr_cancel.store(true, Ordering::SeqCst);
                            self.qr_rx = None;
                            self.qr_texture = None;
                            self.qr_status = "Dibatalkan.".into();
                        }
                    });
                    if let Some(tex) = &self.qr_texture {
                        ui.image((tex.id(), egui::vec2(220.0, 220.0)));
                    }
                    if !self.qr_status.is_empty() {
                        ui.label(
                            egui::RichText::new(&self.qr_status).size(11.5).color(DIM),
                        );
                    }
                });
                ui.add_space(10.0);
                ui.separator();
                ui.label(
                    egui::RichText::new("Cara manual (cadangan terakhir)").strong().color(TEXT),
                );
                ui.label(
                    egui::RichText::new(
                        "Tempel Cookie header dari browser kamu sendiri (DevTools > Network > request tiktok.com > Cookie). Tetap hanya di PC ini.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut self.cookie_paste)
                        .hint_text("sessionid=...; tt_csrf_token=...")
                        .desired_rows(3),
                );
                if ui.button("Login dengan Cookie Manual").clicked() {
                    match platform::Session::from_cookie_header(&self.cookie_paste) {
                        Ok(mut session) => match platform::fetch_account(&mut session) {
                            Ok(name) => {
                                let _ = platform::save_account(&browser_login::current_profile_id(), &session);
                                self.session = Some(session);
                                self.cookie_paste.clear();
                                self.show_signin = false;
                                self.notice = Some(format!("Login sebagai {name}"));
                            }
                            Err(e) => {
                                self.qr_status = e.clone();
                                self.notice = Some(e);
                            }
                        },
                        Err(e) => {
                            self.qr_status = e.clone();
                            self.notice = Some(e);
                        }
                    }
                }
                if !self.qr_status.is_empty() {
                    ui.label(
                        egui::RichText::new(&self.qr_status).size(11.5).color(AMBER),
                    );
                }
            });
        if !open {
            self.show_signin = false;
            self.qr_cancel.store(true, Ordering::SeqCst);
            self.auto_cancel.store(true, Ordering::SeqCst);
            self.qr_rx = None;
            self.auto_rx = None;
        }
    }

    fn manage_broadcast_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("Manage Broadcast", "Atur Siaran"))
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(self.tr2(
                        "Method 1 (automatic, stays): title/category below, Create LIVE Room, Go LIVE. If the platform grants no stream key, Method 2 below goes LIVE through official TikTok LIVE Studio with the AdiStudio virtual camera - no stream key needed.",
                        "Metode 1 (otomatis, tetap ada): judul/kategori di bawah, Buat Room LIVE, Go LIVE. Kalau platform tidak memberi stream key, Metode 2 di bawah LIVE lewat TikTok LIVE Studio resmi pakai kamera virtual AdiStudio - tanpa stream key.",
                    ))
                    .size(11.5)
                    .color(TEXT),
                );
                ui.add_space(4.0);
                // 1.0.51 LIVE core engine component (AdiStudio
                // native, installed by the Setup component of
                // the same name; portable ships it too). It owns
                // the pre-LIVE push-endpoint probe. Methods
                // 1/2/3 below are unchanged, and without the
                // helper the previous in-app probe still runs.
                if let Some(rx) = &self.livecore_rx {
                    if let Ok(result) = rx.try_recv() {
                        self.livecore_rx = None;
                        self.livecore_status = match result {
                            Ok(r) => match r.push_reachable {
                                Some(true) => format!(
                                    "Core engine v{} OK - push host {} reachable{}",
                                    r.version,
                                    r.push_host,
                                    r.latency_ms
                                        .map(|n| format!(" ({n} ms)"))
                                        .unwrap_or_default()
                                ),
                                Some(false) => format!(
                                    "Core engine v{} OK - push host {} NOT reachable (check internet before Go LIVE)",
                                    r.version, r.push_host
                                ),
                                None => format!(
                                    "Core engine v{} OK - create a LIVE room first to probe its push host",
                                    r.version
                                ),
                            },
                            Err(e) => e,
                        };
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(200));
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(self.tr2(
                            "TikTok LIVE core engine (AdiStudio native)",
                            "Mesin inti TikTok LIVE (native AdiStudio)",
                        ))
                        .strong()
                        .color(TEXT)
                        .size(12.5),
                    );
                    let checking = self.livecore_rx.is_some();
                    if ui
                        .add_enabled(
                            !checking,
                            egui::Button::new(self.tr2(
                                if checking { "Checking..." } else { "Check core engine" },
                                if checking { "Mengecek..." } else { "Cek mesin inti" },
                            )),
                        )
                        .clicked()
                    {
                        let (tx, rx) = mpsc::channel();
                        self.livecore_rx = Some(rx);
                        let url = self.profile.rtmp_url.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(livecore::check(&url));
                        });
                    }
                });
                ui.label(
                    egui::RichText::new(if self.livecore_status.is_empty() {
                        if livecore::is_installed() {
                            self.tr2(
                                "Installed. It probes the push host before Go LIVE; Methods 1/2/3 below stay as they are.",
                                "Terpasang. Ia mengecek host push sebelum Mulai LIVE; Metode 1/2/3 di bawah tetap seperti sebelumnya.",
                            )
                            .to_string()
                        } else {
                            self.tr2(
                                "Not installed (Setup component unchecked). Existing LIVE methods still work; reinstall with the core engine component checked to add it.",
                                "Belum terpasang (komponen Setup tidak dicentang). Metode LIVE yang ada tetap jalan; install ulang dengan komponen mesin inti dicentang untuk menambahnya.",
                            )
                            .to_string()
                        }
                    } else {
                        self.livecore_status.clone()
                    })
                    .size(11.5)
                    .color(DIM),
                );
                ui.add_space(4.0);
                if self.profile.broadcast_title.chars().count() > 32 {
                    self.profile.broadcast_title =
                        self.profile.broadcast_title.chars().take(32).collect();
                }
                ui.label(
                    egui::RichText::new(format!(
                        "{} ({}/32)",
                        self.tr2("Title", "Judul"),
                        self.profile.broadcast_title.chars().count()
                    ))
                    .size(11.5)
                    .color(DIM),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.profile.broadcast_title)
                        .hint_text(if self.language_id { "mis. Mabar santai malam ini" } else { "e.g. Mabar santai malam ini" }),
                );
                ui.label(egui::RichText::new(self.tr2("Category", "Kategori")).size(11.5).color(DIM));
                ui.horizontal(|ui| {
                    for cat in ["Game", "Music", "Chat", "Education"] {
                        if ui
                            .selectable_label(self.profile.broadcast_category == cat, cat)
                            .clicked()
                        {
                            self.profile.broadcast_category = cat.into();
                        }
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.profile.broadcast_category)
                        .hint_text(if self.language_id { "atau ketik sendiri" } else { "or type your own" }),
                );
                ui.label(egui::RichText::new(self.tr2("Topic", "Topik")).size(11.5).color(DIM));
                ui.add(
                    egui::TextEdit::singleline(&mut self.profile.broadcast_topic)
                        .hint_text(if self.language_id { "mis. Mobile Legends" } else { "e.g. Mobile Legends" }),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Promotion/Boost eligibility and payment are decided by the platform; AdiStudio shows the real status and never fakes it. Mid-live title update uses room/update_room (unverified until tested on your own LIVE); category/topic have no verified mid-live endpoint.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                // 1.0.41: Create Room full-width on its own row;
                // the two mid-live Updates share the row below and
                // are only enabled while actually streaming.
                let streaming = self.engine.stats.lock().unwrap().streaming;
                let title_empty = self.profile.broadcast_title.trim().is_empty();
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        egui::Button::new(
                            egui::RichText::new(self.tr2(
                                "Create LIVE Room from My Account (automatic)",
                                "Buat Room LIVE dari Akunku (otomatis)",
                            ))
                            .strong(),
                        ),
                    )
                    .clicked()
                {
                    if title_empty {
                        // Validate before any request leaves the PC.
                        self.notice = Some(
                            self.tr2(
                                "Title is empty — type a LIVE title first, then Create Room.",
                                "Judul masih kosong — ketik judul LIVE dulu, lalu Buat Room.",
                            )
                            .into(),
                        );
                    } else {
                        match &self.session {
                            Some(sess) if sess.is_logged_in() => {
                                match platform::create_broadcast(
                                    sess,
                                    &self.profile.broadcast_title,
                                    &self.profile.broadcast_category,
                                    &self.profile.broadcast_topic,
                                ) {
                                    Ok(info) => {
                                        self.profile.rtmp_url = info.rtmp_url;
                                        self.stream_key = info.stream_key;
                                        self.live.state.lock().unwrap().room_id = info.room_id;
                                        // Persistent status (below + dock),
                                        // unlike the expiring notice.
                                        self.room_ready = true;
                                        self.room_created_at = Some(Instant::now());
                                        self.key_from_room = true;
                                        self.notice = Some(format!(
                                            "{} - {}",
                                            info.message,
                                            self.tr2(
                                                "Room created from your account, URL + key filled automatically. Press Go LIVE / Start Streaming.",
                                                "Room dibuat dari akunmu, URL + key terisi otomatis. Tekan Go LIVE / Start Streaming."
                                            )
                                        ));
                                    }
                                    Err(e) => self.notice = Some(e),
                                }
                            }
                            _ => {
                                self.show_signin = true;
                                self.notice =
                                    Some(self.tr2("Sign in with your own account first.", "Masuk dengan akunmu dulu.").into());
                            }
                        }
                    }
                }
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    if ui
                        .add_enabled(
                            streaming,
                            egui::Button::new(self.tr2(
                                "Update Title (mid-live)",
                                "Update Judul (mid-live)",
                            ))
                            .min_size(egui::vec2(w, 28.0)),
                        )
                        .clicked()
                    {
                        if title_empty {
                            self.notice = Some(
                                self.tr2(
                                    "Title is empty — type a LIVE title first, then Update.",
                                    "Judul masih kosong — ketik judul LIVE dulu, lalu Update.",
                                )
                                .into(),
                            );
                        } else {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id =
                                        self.live.state.lock().unwrap().room_id.clone();
                                    if room_id.is_empty() {
                                        self.notice = Some(
                                            self.tr2(
                                                "No LIVE room yet — create a room or connect Live Feed first.",
                                                "Belum ada room LIVE — buat room atau hubungkan Live Feed dulu.",
                                            )
                                            .into(),
                                        );
                                    } else {
                                        // First path: room/update_room {title, room_id}.
                                        // Unverified until tested on your own LIVE;
                                        // platform refusal is shown honestly.
                                        match platform::update_room_title_mid_live(
                                            sess,
                                            &room_id,
                                            &self.profile.broadcast_title.clone(),
                                        ) {
                                            Ok(msg) => self.notice = Some(msg),
                                            Err(e) => {
                                                self.notice = Some(format!(
                                                    "{}: {e}",
                                                    self.tr2(
                                                        "Update title failed",
                                                        "Update judul gagal"
                                                    )
                                                ))
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    self.show_signin = true;
                                    self.notice = Some(
                                        self.tr2(
                                            "Sign in with your own account first.",
                                            "Masuk dengan akunmu dulu.",
                                        )
                                        .into(),
                                    );
                                }
                            }
                        }
                    }
                    if ui
                        .add_enabled(
                            streaming,
                            egui::Button::new(self.tr2(
                                "Update Category/Topic (best effort)",
                                "Update Kategori/Topik (best effort)",
                            ))
                            .min_size(egui::vec2(w, 28.0)),
                        )
                        .clicked()
                    {
                        if title_empty {
                            self.notice = Some(
                                self.tr2(
                                    "Title is empty — type a LIVE title first, then Update.",
                                    "Judul masih kosong — ketik judul LIVE dulu, lalu Update.",
                                )
                                .into(),
                            );
                        } else {
                            match &self.session {
                                Some(sess) if sess.is_logged_in() => {
                                    let room_id =
                                        self.live.state.lock().unwrap().room_id.clone();
                                    if room_id.is_empty() {
                                        self.notice = Some(
                                            self.tr2(
                                                "No LIVE room yet — create a room or connect Live Feed first.",
                                                "Belum ada room LIVE — buat room atau hubungkan Live Feed dulu.",
                                            )
                                            .into(),
                                        );
                                    } else {
                                        let metadata = platform::BroadcastMetadata {
                                            title: self.profile.broadcast_title.clone(),
                                            category: self.profile.broadcast_category.clone(),
                                            topic: self.profile.broadcast_topic.clone(),
                                            introduction: String::new(),
                                        };
                                        match metadata.validate().and_then(|()| {
                                            platform::update_broadcast_metadata(
                                                sess, &room_id, &metadata,
                                            )
                                        }) {
                                            Ok(msg) => self.notice = Some(msg),
                                            Err(e) => {
                                                self.notice = Some(format!(
                                                    "{}: {e}",
                                                    self.tr2(
                                                        "Update category/topic failed",
                                                        "Update kategori/topik gagal"
                                                    )
                                                ))
                                            }
                                        }
                                    }
                                }
                                _ => {
                                    self.show_signin = true;
                                    self.notice = Some(
                                        self.tr2(
                                            "Sign in with your own account first.",
                                            "Masuk dengan akunmu dulu.",
                                        )
                                        .into(),
                                    );
                                }
                            }
                        }
                    }
                });
                if !streaming {
                    ui.label(
                        egui::RichText::new(self.tr2(
                            "Update title/category only works while LIVE is running.",
                            "Update judul/kategori hanya aktif saat LIVE berjalan.",
                        ))
                        .size(11.5)
                        .color(DIM),
                    );
                }
                if self.room_ready && !streaming {
                    ui.label(
                        egui::RichText::new(self.tr2(
                            "✓ Room ready — press Go LIVE",
                            "✓ Room siap — tekan Mulai LIVE",
                        ))
                        .color(GREEN)
                        .strong()
                        .size(13.0),
                    );
                }
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(self.tr2(
                        "Method 2 - no stream key: official TikTok LIVE Studio + virtual camera",
                        "Metode 2 - tanpa stream key: TikTok LIVE Studio resmi + kamera virtual",
                    ))
                    .strong()
                    .color(TEXT)
                    .size(12.5),
                );
                ui.label(
                    egui::RichText::new(self.tr2(
                        "1) Start the virtual camera here. 2) Open official TikTok LIVE Studio, add Camera source 'AdiStudio', fit it full portrait, add Desktop Audio (Pak Guru voice monitor). 3) Go LIVE there. 4) Press the connect button below so Pak Guru reads and answers comments from your own room.",
                        "1) Nyalakan kamera virtual di sini. 2) Buka TikTok LIVE Studio resmi, tambah sumber Camera 'AdiStudio', pasang penuh portrait, tambah Desktop Audio (suara monitor Pak Guru). 3) Go LIVE di sana. 4) Tekan tombol sambungkan di bawah supaya Pak Guru membaca dan menjawab komentar dari room kamu sendiri.",
                    ))
                    .size(11.5)
                    .color(DIM),
                );
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    let vcam_label = if vcam::is_enabled() {
                        self.tr2("Virtual camera: ON (tap to stop)", "Kamera virtual: NYALA (tekan untuk matikan)")
                    } else {
                        self.tr2("Start virtual camera", "Nyalakan kamera virtual")
                    };
                    if ui
                        .add_sized([w, 32.0], egui::Button::new(vcam_label))
                        .clicked()
                    {
                        if vcam::is_enabled() {
                            vcam::stop();
                            self.profile.virtual_camera = false;
                            self.notice = Some(self.tr2("Virtual camera stopped.", "Kamera virtual dimatikan.").into());
                        } else {
                            match vcam::start() {
                                Ok(msg) => {
                                    self.profile.virtual_camera = true;
                                    self.notice = Some(msg);
                                }
                                Err(e) => self.notice = Some(e),
                            }
                        }
                    }
                    let ext_label = if self.external_live {
                        self.tr2("LIVE in LIVE Studio: connected (tap to end)", "LIVE di LIVE Studio: tersambung (tekan untuk akhiri)")
                    } else {
                        self.tr2("I am LIVE in LIVE Studio - connect comments", "Saya sudah LIVE di LIVE Studio - sambungkan komentar")
                    };
                    if ui
                        .add_sized([w, 32.0], egui::Button::new(ext_label))
                        .clicked()
                    {
                        if self.external_live {
                            self.external_live = false;
                            self.live.disconnect();
                            self.cohost_stop_clean();
                            self.notice = Some(self.tr2(
                                "Method 2 LIVE ended: Pak Guru stopped, comments disconnected.",
                                "LIVE Metode 2 diakhiri: Pak Guru berhenti, komentar diputus.",
                            ).into());
                        } else {
                            match self.session.clone() {
                                Some(sess) if sess.is_logged_in() => {
                                    self.external_live = true;
                                    if !self.live.state.lock().unwrap().connected {
                                        self.live.connect(sess.clone(), sess.username.clone());
                                    }
                                    if self.profile.cohost_enabled {
                                        self.cohost_reader_last_try =
                                            Instant::now() - Duration::from_secs(60);
                                        self.cohost_start_reader();
                                    }
                                    self.notice = Some(format!(
                                        "{} @{}",
                                        self.tr2(
                                            "Method 2 connected: Pak Guru answers comments from your LIVE room",
                                            "Metode 2 tersambung: Pak Guru menjawab komentar dari room LIVE kamu",
                                        ),
                                        sess.username
                                    ));
                                }
                                _ => {
                                    self.show_signin = true;
                                    self.notice = Some(self.tr2(
                                        "Sign in with your own account first.",
                                        "Masuk dengan akunmu dulu.",
                                    ).into());
                                }
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.label(
                    egui::RichText::new(self.tr2(
                        "Method 3 - manual RTMP (only if the platform gave you a key)",
                        "Metode 3 - RTMP manual (hanya kalau platform memberi key)",
                    ))
                    .strong()
                    .color(TEXT)
                    .size(12.5),
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new(self.tr2("Server URL (auto-filled from your account; manual entry = alternative path)", "Server URL (terisi otomatis dari akunmu; isi manual = jalur alternatif)")).size(11.5).color(DIM));
                ui.text_edit_singleline(&mut self.profile.rtmp_url);
                ui.label(
                    egui::RichText::new(self.tr2("Stream key (auto-filled, session only, never saved or logged)", "Stream key (terisi otomatis, hanya sesi ini, tidak disimpan/dicatat)"))
                        .size(11.5)
                        .color(DIM),
                );
                ui.add(egui::TextEdit::singleline(&mut self.stream_key).password(true));
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(if streaming {
                                self.tr2("Stop Streaming", "Akhiri LIVE")
                            } else {
                                self.tr2("Go LIVE", "Mulai LIVE")
                            })
                            .color(egui::Color32::WHITE),
                        )
                        .fill(RED),
                    )
                    .clicked()
                {
                    self.toggle_stream();
                }
            });
        if !open {
            self.show_manage_broadcast = false;
        }
    }

    fn boost_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new("Boost")
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Boost/promotion is a paid, eligibility-gated platform feature. AdiStudio shows your real platform status and cannot bypass payment or eligibility.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                if ui.button(self.tr2("Check Boost Status", "Cek Status Boost")).clicked() {
                    match &self.session {
                        Some(sess) if sess.is_logged_in() => {
                            self.boost_status = match platform::boost_status(sess) {
                                Ok(msg) => msg,
                                Err(e) => e,
                            };
                        }
                        _ => {
                            self.show_signin = true;
                            self.boost_status = "Sign in first.".into();
                        }
                    }
                }
                if !self.boost_status.is_empty() {
                    ui.label(egui::RichText::new(&self.boost_status).size(11.5).color(TEXT));
                }
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Boost LIVE plan", "Rencana Boost LIVE")).strong().color(TEXT));
                ui.label(
                    egui::RichText::new(
                        "Eligibility: 18+ and at least 1,000 followers for LIVE Boost. AdiStudio prepares your plan and hands you to the official Promote page; you confirm and pay there yourself. No session is sent anywhere.",
                    )
                    .size(11.5)
                    .color(DIM),
                );
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Budget in US cents (100 = $1.00)", "Anggaran dalam sen USD (100 = $1.00)"));
                    ui.add(egui::TextEdit::singleline(&mut self.boost_budget).desired_width(90.0));
                });
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Duration (minutes)", "Durasi (menit)"));
                    ui.add(egui::DragValue::new(&mut self.boost_duration_min).range(10..=10080));
                    let lbl_pack = self.tr2("Promotion pack", "Paket promosi");
                    ui.checkbox(&mut self.boost_use_pack, lbl_pack);
                });
                if let Ok(cents) = self.boost_budget.trim().parse::<u64>() {
                    if cents > 0 {
                        hint_text(
                            ui,
                            &format!(
                                "= ${:.2} {}",
                                cents as f64 / 100.0,
                                self.tr2("(final price/currency shown on the official page)", "(harga/mata uang final tampil di halaman resmi)")
                            ),
                        );
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} {} {}",
                        self.tr2("Type", "Ketik"),
                        platform::BOOST_CONFIRM_PHRASE,
                        self.tr2("to confirm", "untuk konfirmasi")
                    ));
                    ui.add(egui::TextEdit::singleline(&mut self.boost_confirm).desired_width(90.0));
                });
                if ui.button(self.tr2("Prepare Boost (official page)", "Siapkan Boost (halaman resmi)")).clicked() {
                    let budget_minor: u64 = self.boost_budget.trim().parse().unwrap_or(0);
                    let plan = platform::BoostPlan {
                        goal: platform::BoostGoal::BoostLiveViews,
                        budget_minor,
                        currency: "USD".into(),
                        duration_minutes: self.boost_duration_min,
                        audience: platform::BoostAudience {
                            location: String::new(),
                            interests: Vec::new(),
                            age_min: Some(18),
                            gender: String::new(),
                        },
                        use_promotion_pack: self.boost_use_pack,
                    };
                    match platform::BoostPurchaseConfirmation::new(plan, &self.boost_confirm) {
                        Ok(confirmation) => {
                            let handoff = platform::boost_purchase_handoff(&confirmation);
                            self.boost_handoff = format!(
                                "{}\n{}\n{}",
                                handoff.summary,
                                handoff.steps.join("\n"),
                                handoff.official_url
                            );
                            open_url(&handoff.official_url);
                        }
                        Err(e) => self.boost_handoff = e,
                    }
                }
                if !self.boost_handoff.is_empty() {
                    ui.label(egui::RichText::new(&self.boost_handoff).size(11.5).color(TEXT));
                }
                if ui.button(self.tr2("Open Promote in Browser", "Buka Promote di Browser")).clicked() {
                    open_url(platform::BOOST_OFFICIAL_WEB_URL);
                }
            });
        if !open {
            self.show_boost = false;
        }
    }

    fn account_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr2("Account", "Akun"))
            .open(&mut open)
            .collapsible(false)
            .default_width(400.0)
            .show(ctx, |ui| {
                match &self.session {
                    Some(sess) if sess.is_logged_in() => {
                        ui.label(
                            egui::RichText::new(format!("@{}", sess.username))
                                .size(16.0)
                                .strong()
                                .color(TEXT),
                        );
                        if !sess.display_name.is_empty() {
                            ui.label(egui::RichText::new(&sess.display_name).color(DIM));
                        }
                        ui.label(
                            egui::RichText::new(
                                self.tr2("Session stored only on this PC (protected). Unofficial client risk applies.", "Sesi hanya tersimpan di PC ini (terlindungi). Risiko client tidak resmi berlaku."),
                            )
                            .size(11.5)
                            .color(AMBER),
                        );
                        ui.horizontal(|ui| {
                            if ui.button(self.tr2("Refresh Account", "Segarkan Akun")).clicked() {
                                if let Some(mut sess) = self.session.clone() {
                                    match platform::fetch_account(&mut sess) {
                                        Ok(name) => {
                                            let _ = platform::save_account(&browser_login::current_profile_id(), &sess);
                                            self.session = Some(sess);
                                            self.account_status = format!("Signed in as {name}");
                                        }
                                        Err(e) => self.account_status = e,
                                    }
                                }
                            }
                            if ui.button(self.tr2("Add Account", "Tambah Akun")).clicked() {
                                self.show_account = false;
                                self.show_signin = true;
                            }
                            if ui.button(self.tr2("Log Out This Account", "Keluar Akun Ini")).clicked() {
                                let id = browser_login::current_profile_id();
                                browser_login::close_login_window();
                                let next = platform::delete_account(&id);
                                browser_login::delete_profile(&id);
                                self.live.disconnect();
                                match next {
                                    Some(sess) => {
                                        let (_, active) = platform::list_accounts();
                                        browser_login::set_current_profile(&active);
                                        self.session = Some(sess);
                                    }
                                    None => self.session = None,
                                }
                                self.show_account = false;
                                self.notice =
                                    Some(self.tr2("Logged out this account only.", "Keluar akun ini saja.").into());
                            }
                        });
                    }
                    _ => {
                        ui.label(self.tr2("Not signed in.", "Belum masuk."));
                        if ui.button(self.tr2("Sign In", "Masuk")).clicked() {
                            self.show_account = false;
                            self.show_signin = true;
                        }
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Saved accounts", "Akun tersimpan")).strong().color(TEXT));
                let (accounts, active) = platform::list_accounts();
                if accounts.is_empty() {
                    ui.label(egui::RichText::new(self.tr2("No saved account yet.", "Belum ada akun tersimpan.")).color(DIM));
                }
                for acc in &accounts {
                    ui.horizontal(|ui| {
                        let mark = if acc.id == active { "● " } else { "○ " };
                        ui.label(egui::RichText::new(format!("{mark}@{}", acc.username)).color(TEXT));
                        if acc.id != active && ui.button(self.tr2("Switch", "Pakai")).clicked() {
                            browser_login::close_login_window();
                            if let Some(sess) = platform::set_active_account(&acc.id) {
                                browser_login::set_current_profile(&acc.id);
                                self.live.disconnect();
                                self.session = Some(sess);
                                self.account_status = format!("Akun aktif: @{}", acc.username);
                            }
                        }
                        if acc.id == active {
                            ui.label(egui::RichText::new(self.tr2("(active)", "(aktif)")).color(DIM));
                        }
                    });
                }
                if !self.account_status.is_empty() {
                    ui.label(egui::RichText::new(&self.account_status).size(11.5).color(DIM));
                }
            });
        if !open {
            self.show_account = false;
        }
    }

    fn soundboard_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(self.tr("soundboard"))
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(self.tr2(
                        "WAV clips mixed into recording and LIVE output. Paste a .wav file path per pad.",
                        "Klip WAV dicampur ke rekaman dan output LIVE. Tempel path file .wav per pad.",
                    ))
                    .size(11.5)
                    .color(DIM),
                );
                ui.add_space(6.0);
                while self.profile.soundboard.len() < 12 {
                    let n = self.profile.soundboard.len() + 1;
                    self.profile.soundboard.push(model::SoundPad {
                        name: format!("Pad {n}"),
                        path: String::new(),
                        volume: 0.8,
                    });
                }
                let mut play: Option<usize> = None;
                let play_lbl = self.tr2("Play", "Putar");
                for (i, pad) in self.profile.soundboard.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [90.0, 22.0],
                            egui::TextEdit::singleline(&mut pad.name),
                        );
                        ui.add_sized(
                            [220.0, 22.0],
                            egui::TextEdit::singleline(&mut pad.path)
                                .hint_text("C:\\sounds\\clip.wav"),
                        );
                        ui.add(
                            egui::Slider::new(&mut pad.volume, 0.0..=1.5)
                                .show_value(false),
                        );
                        if ui.button(play_lbl).clicked() {
                            play = Some(i);
                        }
                    });
                }
                if let Some(i) = play {
                    let pad = self.profile.soundboard[i].clone();
                    match audio::play_soundboard(&self.audio_state, &pad.path, pad.volume) {
                        Ok(secs) => {
                            self.notice =
                                Some(format!("Playing {} ({:.1}s) into the mix.", pad.name, secs))
                        }
                        Err(e) => self.notice = Some(e),
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(self.tr2("Stop All", "Stop Semua")).clicked() {
                        audio::stop_soundboard(&self.audio_state);
                    }
                    if ui.button(self.tr2("Close", "Tutup")).clicked() {
                        self.show_soundboard = false;
                    }
                });
            });
        if !open {
            self.show_soundboard = false;
        }
    }

    fn add_source_dialog(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new(format!("{} {}", self.tr2("Add", "Tambah"), if self.language_id { self.add_kind.label_id() } else { self.add_kind.label() }))
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(self.tr2("Source type", "Jenis sumber")).size(11.5).color(DIM));
                ui.horizontal_wrapped(|ui| {
                    for kind in SourceKind::all() {
                        let active = self.add_kind == kind;
                        let lbl = if self.language_id { kind.label_id() } else { kind.label() };
                        let btn = egui::Button::new(
                            egui::RichText::new(lbl).color(if active {
                                egui::Color32::WHITE
                            } else {
                                TEXT
                            }),
                        )
                        .fill(if active { SELECT_TINT } else { PANEL2 });
                        if ui.add(btn).clicked() {
                            self.add_kind = kind;
                            self.add_name = kind.label().to_string();
                            self.add_device_id = match kind {
                                SourceKind::DisplayCapture => capture::list_monitors()
                                    .first()
                                    .map(|d| d.id.clone())
                                    .unwrap_or_default(),
                                SourceKind::WindowCapture | SourceKind::GameCapture => {
                                    capture::list_windows()
                                        .first()
                                        .map(|d| d.id.clone())
                                        .unwrap_or_default()
                                }
                                SourceKind::Camera => capture::list_cameras()
                                    .first()
                                    .map(|d| d.id.clone())
                                    .unwrap_or_default(),
                                _ => String::new(),
                            };
                        }
                    }
                });
                ui.add_space(6.0);
                ui.label(egui::RichText::new(self.tr2("Name", "Nama")).size(11.5).color(DIM));
                ui.text_edit_singleline(&mut self.add_name);
                let devices = match self.add_kind {
                    SourceKind::DisplayCapture => Some(capture::list_monitors()),
                    SourceKind::WindowCapture | SourceKind::GameCapture => {
                        Some(capture::list_windows())
                    }
                    SourceKind::Camera => Some(capture::list_cameras()),
                    _ => None,
                };
                if matches!(
                    self.add_kind,
                    SourceKind::Image
                        | SourceKind::ImageSlideshow
                        | SourceKind::Media
                        | SourceKind::Browser
                        | SourceKind::MobileCast
                        | SourceKind::NestedScene
                        | SourceKind::PluginOverlay
                ) {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(match self.add_kind {
                            SourceKind::Image => "Image path (PNG/JPEG)",
                            SourceKind::ImageSlideshow => {
                                "Slideshow folder (PNG/JPEG, changes every 5s)"
                            }
                            SourceKind::Media => "Media file (MP4/MOV/MKV/WebM/AVI/WAV)",
                            SourceKind::Browser => "URL (rendered by system Edge, see Properties)",
                            SourceKind::MobileCast => "RTMP ingest port (default 1935)",
                            SourceKind::PluginOverlay => {
                                "Plugin entry file path (from Extras > Plugins)"
                            }
                            _ => "Scene name to nest",
                        })
                        .size(11.5)
                        .color(DIM),
                    );
                    if self.add_kind == SourceKind::MobileCast && self.add_device_id.is_empty() {
                        self.add_device_id = "1935".into();
                    }
                    ui.text_edit_singleline(&mut self.add_device_id);
                }
                if let Some(devices) = devices {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(match self.add_kind {
                            SourceKind::DisplayCapture => "Display",
                            SourceKind::WindowCapture => "Window",
                            SourceKind::GameCapture => "Game window",
                            _ => "Camera",
                        })
                        .size(11.5)
                        .color(DIM),
                    );
                    if devices.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "No device detected. Connect one and reopen this dialog.",
                            )
                            .color(AMBER)
                            .size(12.0),
                        );
                    } else {
                        let current = devices
                            .iter()
                            .find(|d| d.id == self.add_device_id)
                            .map(|d| d.name.clone())
                            .unwrap_or_else(|| devices[0].name.clone());
                        egui::ComboBox::from_id_salt("add_device")
                            .selected_text(current)
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for d in &devices {
                                    ui.selectable_value(
                                        &mut self.add_device_id,
                                        d.id.clone(),
                                        &d.name,
                                    );
                                }
                            });
                    }
                }
                ui.add_space(6.0);
                let lbl_vis = self.tr2("Make source visible", "Tampilkan sumber");
                ui.checkbox(&mut self.add_visible, lbl_vis);
                ui.add_space(8.0);
                // 1.0.41: Image/NestedScene with an empty path/scene
                // name can no longer be added (dead source), and a
                // disabled Add always says why.
                let add_blocked_hint: Option<&str> = match self.add_kind {
                    SourceKind::Image if self.add_device_id.trim().is_empty() => Some(self.tr2(
                        "Fill in the image path first — Add stays off while it is empty.",
                        "Isi path gambar dulu — tombol Tambah mati selama masih kosong.",
                    )),
                    SourceKind::NestedScene if self.add_device_id.trim().is_empty() => {
                        Some(self.tr2(
                            "Type the scene name to nest first — Add stays off while it is empty.",
                            "Ketik nama scene yang mau di-nest dulu — tombol Tambah mati selama masih kosong.",
                        ))
                    }
                    SourceKind::Media | SourceKind::Browser | SourceKind::PluginOverlay
                        if self.add_device_id.trim().is_empty() =>
                    {
                        Some(self.tr2(
                            "Fill in the file path/URL first — Add stays off while it is empty.",
                            "Isi path file/URL dulu — tombol Tambah mati selama masih kosong.",
                        ))
                    }
                    kind if kind.is_capture()
                        && !matches!(
                            kind,
                            SourceKind::MobileCast | SourceKind::IphoneUsb | SourceKind::Guest
                        )
                        && self.add_device_id.trim().is_empty() =>
                    {
                        Some(self.tr2(
                            "Pick a device/window first (none detected yet) — Add stays off until one is chosen.",
                            "Pilih perangkat/jendela dulu (belum ada yang terdeteksi) — tombol Tambah mati sampai ada yang dipilih.",
                        ))
                    }
                    _ => None,
                };
                if let Some(hint) = add_blocked_hint {
                    ui.label(egui::RichText::new(hint).size(11.5).color(AMBER));
                }
                ui.horizontal(|ui| {
                    if ui.button(self.tr2("Cancel", "Batal")).clicked() {
                        self.show_add_source = false;
                    }
                    let can_add = add_blocked_hint.is_none();
                    if ui
                        .add_enabled(
                            can_add,
                            egui::Button::new(
                                egui::RichText::new(self.tr2("Add", "Tambah")).color(egui::Color32::WHITE),
                            )
                            .fill(BLUE),
                        )
                        .clicked()
                    {
                        let mut src = self.profile.new_source(self.add_kind);
                        if !self.add_name.trim().is_empty() {
                            src.name = self.add_name.trim().to_string();
                        }
                        match self.add_kind {
                            SourceKind::Image | SourceKind::ImageSlideshow => {
                                src.image_path = self.add_device_id.trim().to_string();
                            }
                            SourceKind::Media | SourceKind::Browser | SourceKind::PluginOverlay => {
                                src.media_path = self.add_device_id.trim().to_string();
                            }
                            SourceKind::NestedScene => {
                                src.scene_ref = self.add_device_id.trim().to_string();
                            }
                            _ => {
                                src.device_id = self.add_device_id.clone();
                            }
                        }
                        src.visible = self.add_visible;
                        let id = src.id;
                        self.active_scene_mut().sources.push(src);
                        self.selected_source = Some(id);
                        self.sync_providers();
                        self.show_add_source = false;
                    }
                });
            });
        if !open {
            self.show_add_source = false;
        }
    }

    fn properties_dialog(&mut self, ctx: &egui::Context) {
        let Some(src) = self.selected().cloned() else {
            self.show_properties = false;
            return;
        };
        let mut open = true;
        egui::Window::new(format!(
            "{} - {}",
            self.tr2("Properties", "Properti"),
            src.name
        ))
        .open(&mut open)
        .collapsible(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(520.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                let mut name = src.name.clone();
                ui.label(egui::RichText::new("Name").size(11.5).color(DIM));
                if ui.text_edit_singleline(&mut name).changed() {
                    if let Some(s) = self.selected_mut() {
                        s.name = name;
                    }
                }
                match src.kind {
                    SourceKind::Color => {
                        let mut color =
                            egui::Color32::from_rgb(src.color[0], src.color[1], src.color[2]);
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Color", "Warna"));
                            if ui.color_edit_button_srgba(&mut color).changed() {
                                if let Some(s) = self.selected_mut() {
                                    s.color = [color.r(), color.g(), color.b()];
                                }
                            }
                        });
                    }
                    SourceKind::Text => {
                        let mut text = src.text.clone();
                        ui.label(egui::RichText::new("Text").size(11.5).color(DIM));
                        if ui.text_edit_multiline(&mut text).changed() {
                            if let Some(s) = self.selected_mut() {
                                s.text = text;
                            }
                        }
                        let mut size = src.font_size;
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Font size", "Ukuran font"));
                            if ui.add(egui::Slider::new(&mut size, 12.0..=160.0)).changed() {
                                if let Some(s) = self.selected_mut() {
                                    s.font_size = size;
                                }
                            }
                        });
                        let mut color = egui::Color32::from_rgb(
                            src.text_color[0],
                            src.text_color[1],
                            src.text_color[2],
                        );
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Text color", "Warna teks"));
                            if ui.color_edit_button_srgba(&mut color).changed() {
                                if let Some(s) = self.selected_mut() {
                                    s.text_color = [color.r(), color.g(), color.b()];
                                }
                            }
                        });
                    }
                    SourceKind::Image | SourceKind::ImageSlideshow => {
                        let mut path = src.image_path.clone();
                        ui.label(
                            egui::RichText::new(if src.kind == SourceKind::Image {
                                "Image path (PNG/JPEG)"
                            } else {
                                "Slideshow folder (PNG/JPEG, changes every 5s)"
                            })
                            .size(11.5)
                            .color(DIM),
                        );
                        if ui.text_edit_singleline(&mut path).changed() {
                            self.images.invalidate(&src.image_path);
                            if let Some(s) = self.selected_mut() {
                                s.image_path = path;
                            }
                        }
                        if !src.image_path.is_empty()
                            && !std::path::Path::new(&src.image_path).exists()
                        {
                            ui.label(
                                egui::RichText::new("File not found.")
                                    .color(AMBER)
                                    .size(11.5),
                            );
                        }
                    }
                    SourceKind::DisplayCapture
                    | SourceKind::WindowCapture
                    | SourceKind::GameCapture
                    | SourceKind::Camera => {
                        let devices = match src.kind {
                            SourceKind::DisplayCapture => capture::list_monitors(),
                            SourceKind::WindowCapture | SourceKind::GameCapture => {
                                capture::list_windows()
                            }
                            _ => capture::list_cameras(),
                        };
                        ui.label(
                            egui::RichText::new(match src.kind {
                                SourceKind::GameCapture => "Window game target",
                                SourceKind::WindowCapture => "Window target",
                                SourceKind::DisplayCapture => "Display target",
                                _ => "Camera device",
                            })
                            .size(11.5)
                            .color(DIM),
                        );
                        if devices.is_empty() {
                            ui.label(egui::RichText::new("No device detected.").color(AMBER));
                        } else {
                            let mut device_id = src.device_id.clone();
                            let current = devices
                                .iter()
                                .find(|d| d.id == device_id)
                                .map(|d| d.name.clone())
                                .unwrap_or_else(|| "(not found)".into());
                            egui::ComboBox::from_id_salt("prop_device")
                                .selected_text(current)
                                .width(ui.available_width())
                                .show_ui(ui, |ui| {
                                    for d in &devices {
                                        ui.selectable_value(&mut device_id, d.id.clone(), &d.name);
                                    }
                                });
                            if device_id != src.device_id {
                                if let Some(s) = self.selected_mut() {
                                    s.device_id = device_id;
                                }
                                self.sync_providers();
                            }
                        }
                        if let Some(state) = self.providers.state(src.id) {
                            // Always name the active method (and why
                            // it fell back), even while a status
                            // warning is showing.
                            {
                                let st = state.lock().unwrap();
                                if !st.method.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Metode: {} - {}x{} - {:.0} FPS - {} frame diterima",
                                            st.method,
                                            st.width,
                                            st.height,
                                            st.fps,
                                            st.frames_received
                                        ))
                                        .color(DIM)
                                        .size(11.5),
                                    );
                                }
                            }
                            let (text, color) = {
                                let st = state.lock().unwrap();
                                let black = st
                                    .frame
                                    .as_ref()
                                    .map(|f| capture::frame_is_black(f))
                                    .unwrap_or(false);
                                match capture::capture_status(
                                    src.kind,
                                    &src.device_id,
                                    st.error.as_deref(),
                                    st.status.as_deref(),
                                    st.frames_received,
                                    st.last_frame
                                        .map(|t| t.elapsed().as_secs_f32()),
                                    black,
                                ) {
                                    Some(t) => (t, AMBER),
                                    None => (
                                        format!(
                                            "Live - {} - {}x{} - {:.0} FPS - {} frame diterima",
                                            if st.method.is_empty() {
                                                "capture"
                                            } else {
                                                &st.method
                                            },
                                            st.width,
                                            st.height,
                                            st.fps,
                                            st.frames_received
                                        ),
                                        GREEN,
                                    ),
                                }
                            };
                            ui.label(egui::RichText::new(text).color(color).size(11.5));
                        }
                    }

                    SourceKind::Media => {
                        let mut path = src.media_path.clone();
                        ui.label(egui::RichText::new("Media file (MP4/MOV/MKV/WebM/AVI/WAV)").size(11.5).color(DIM));
                        if ui.text_edit_singleline(&mut path).changed() {
                            if let Some(s) = self.selected_mut() { s.media_path = path; }
                            self.sync_providers();
                        }
                        ui.horizontal(|ui| {
                            let label = if src.media_playing { "Pause" } else { "Play" };
                            if ui.button(label).clicked() {
                                if let Some(s) = self.selected_mut() { s.media_playing = !s.media_playing; }
                                self.sync_providers();
                            }
                            let mut loop_ = src.media_loop;
                            if ui.checkbox(&mut loop_, "Loop").changed() {
                                if let Some(s) = self.selected_mut() { s.media_loop = loop_; }
                                self.sync_providers();
                            }
                        });
                        let mut volume = src.media_volume;
                        ui.horizontal(|ui| {
                            ui.label("Volume");
                            if ui.add(egui::Slider::new(&mut volume, 0.0..=1.5)).changed() {
                                if let Some(s) = self.selected_mut() { s.media_volume = volume; }
                                self.sync_providers();
                            }
                        });
                        if let Some(state) = self.providers.state(src.id) {
                            let (pos, dur, err, running) = {
                                let st = state.lock().unwrap();
                                (st.position, st.duration, st.error.clone(), st.running)
                            };
                            if let Some(err) = err {
                                ui.label(egui::RichText::new(err).color(AMBER).size(11.5));
                            } else if running {
                                ui.label(egui::RichText::new(format!("{:.1}s / {:.1}s", pos, dur)).color(GREEN).size(11.5));
                            }
                            if dur > 0.0 {
                                let mut seek = pos;
                                if ui.add(egui::Slider::new(&mut seek, 0.0..=dur).text("Seek")).changed() {
                                    if let Some(ctl) = self.providers.media_control(src.id) {
                                        ctl.lock().unwrap().seek_to = Some(seek);
                                    }
                                }
                            }
                        }
                    }
                    SourceKind::MobileCast => {
                        let mut port = src.device_id.clone();
                        if port.is_empty() { port = "1935".into(); }
                        ui.label(egui::RichText::new("RTMP ingest port (phone publishes to this PC)").size(11.5).color(DIM));
                        if ui.text_edit_singleline(&mut port).changed() {
                            if let Some(s) = self.selected_mut() { s.device_id = port; }
                            self.sync_providers();
                        }
                        ui.label(egui::RichText::new(format!(
                            "In a phone RTMP app (e.g. Larix Broadcaster) set URL rtmp://<this-pc-ip>:{}/live/cast - same Wi-Fi/LAN. Standard RTMP, not a private protocol.",
                            if src.device_id.is_empty() { "1935" } else { &src.device_id }
                        )).size(11.5).color(DIM));
                        let mut volume = src.media_volume;
                        ui.horizontal(|ui| {
                            ui.label("Volume");
                            if ui.add(egui::Slider::new(&mut volume, 0.0..=1.5)).changed() {
                                if let Some(s) = self.selected_mut() { s.media_volume = volume; }
                                self.sync_providers();
                            }
                        });
                        if let Some(state) = self.providers.state(src.id) {
                            let st = state.lock().unwrap();
                            if let Some(err) = &st.error {
                                ui.label(egui::RichText::new(err).color(AMBER).size(11.5));
                            } else if st.running {
                                ui.label(egui::RichText::new(format!("Phone connected - {}x{} - {:.0} FPS", st.width, st.height, st.fps)).color(GREEN).size(11.5));
                            }
                        }
                    }
                    SourceKind::IphoneUsb => {
                        ui.label(egui::RichText::new(self.tr2(
                            "CoreDevice display stream (iOS 17.4+, Developer Mode, Trust, Apple Devices/iTunes installed by you).",
                            "CoreDevice display stream (iOS 17.4+, Developer Mode, Trust, Apple Devices/iTunes kamu pasang sendiri).",
                        )).size(11.5).color(DIM));
                        if let Some(state) = self.providers.state(src.id) {
                            let st = state.lock().unwrap();
                            if st.running {
                                ui.label(egui::RichText::new(format!("Live - {}x{} - {:.0} FPS", st.width, st.height, st.fps)).color(GREEN).size(11.5));
                            } else if let Some(err) = &st.error {
                                ui.label(egui::RichText::new(err).color(AMBER).size(11.5));
                            }
                        }
                    }
                    SourceKind::Browser => {
                        let mut url = src.media_path.clone();
                        ui.label(egui::RichText::new("Browser Source URL").size(11.5).color(DIM));
                        if ui.text_edit_singleline(&mut url).changed() {
                            if let Some(s) = self.selected_mut() { s.media_path = url; }
                            self.sync_providers();
                        }
                        ui.label(egui::RichText::new(
                            "Tradeoff: modern JS widgets need a browser engine, so this isolated source renders with system Microsoft Edge (Chromium). AdiStudio UI/core stays native Rust, no Electron/WebView. Realtime CDP screencast with transparency for alert/stat widgets. Page audio is not captured."
                        ).size(11.5).color(AMBER));
                        if ui.button(self.tr2("Reload Browser Source", "Muat Ulang Browser Source")).clicked() {
                            if let Some(ctl) = self.providers.browser_control(src.id) {
                                ctl.lock().unwrap().reload = true;
                            }
                        }
                        if let Some(state) = self.providers.state(src.id) {
                            let st = state.lock().unwrap();
                            if let Some(err) = &st.error {
                                ui.label(egui::RichText::new(err).color(AMBER).size(11.5));
                            } else if st.running {
                                ui.label(egui::RichText::new(format!("Rendering realtime - {}x{} - {:.0} FPS", st.width, st.height, st.fps)).color(GREEN).size(11.5));
                            }
                        }
                    }
                    SourceKind::Group => {
                        ui.label(egui::RichText::new(format!("{} source(s) in group", src.children.len())).size(11.5).color(DIM));
                        for (i, child) in src.children.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{}. {} ({})", i + 1, child.name, child.kind.label()));
                                if ui.small_button("Remove").clicked() {
                                    if let Some(s) = self.selected_mut() {
                                        if i < s.children.len() { s.children.remove(i); }
                                    }
                                    self.sync_providers();
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("group_child_kind")
                                .selected_text(self.group_child_kind.label())
                                .show_ui(ui, |ui| {
                                    for kind in SourceKind::all() {
                                        if kind != SourceKind::Group {
                                            ui.selectable_value(&mut self.group_child_kind, kind, kind.label());
                                        }
                                    }
                                });
                            if ui.button("Add to Group").clicked() {
                                let kind = self.group_child_kind;
                                if let Some(s) = self.selected_mut() {
                                    let mut child = Source::new((std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)) ^ (s.children.len() as u64 + 1), kind, s.children.len() + 1);
                                    child.x = 0.05; child.y = 0.05; child.w = 0.9; child.h = 0.9;
                                    s.children.push(child);
                                }
                                self.sync_providers();
                            }
                        });
                        ui.label(egui::RichText::new("Group opacity/filters/chroma apply to all children. Child position is relative to the group.").size(11.5).color(DIM));
                    }
                    SourceKind::NestedScene => {
                        ui.label(egui::RichText::new("Scene").size(11.5).color(DIM));
                        let names: Vec<String> = self.profile.scenes.iter().map(|s| s.name.clone()).collect();
                        let mut scene_ref = src.scene_ref.clone();
                        egui::ComboBox::from_id_salt("nested_scene")
                            .selected_text(if scene_ref.is_empty() { "(choose scene)".into() } else { scene_ref.clone() })
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for name in &names {
                                    ui.selectable_value(&mut scene_ref, name.clone(), name);
                                }
                            });
                        if scene_ref != src.scene_ref {
                            if let Some(s) = self.selected_mut() { s.scene_ref = scene_ref; }
                        }
                    }
                    SourceKind::Chatbox => {
                        ui.label(egui::RichText::new("Shows latest LIVE chat with pinned comment. CSS preset in Filters.").size(11.5).color(DIM));
                    }
                    SourceKind::Counter => {
                        ui.label(egui::RichText::new("WINSTRIKE counter + timer. Control in Tools > Extras.").size(11.5).color(DIM));
                    }
                    SourceKind::Guest => {
                        ui.label(egui::RichText::new(format!("Guest publishes RTMP to {}", extras::guest_invite_text(&extras::local_ip()))).size(11.5).color(DIM));
                    }
                    SourceKind::PluginOverlay => {
                        ui.label(egui::RichText::new(format!("Plugin entry: {}", src.media_path)).size(11.5).color(DIM));
                    }
                    SourceKind::AiCohost => {
                        ui.label(egui::RichText::new(self.tr2("Adi AI HUD. Control in AI Co-host panel (top bar).", "HUD Adi AI. Atur di panel AI Co-host (bar atas).")).size(11.5).color(DIM));
                    }
                }
                ui.add_space(6.0);
                let mut opacity = src.opacity;
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Opacity", "Opasitas"));
                    if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0)).changed() {
                        if let Some(s) = self.selected_mut() {
                            s.opacity = opacity;
                        }
                    }
                });
                ui.label(
                    egui::RichText::new("Crop (fraction of each edge)")
                        .size(11.5)
                        .color(DIM),
                );
                for (label, value) in [
                    ("Left", src.crop_l),
                    ("Top", src.crop_t),
                    ("Right", src.crop_r),
                    ("Bottom", src.crop_b),
                ] {
                    let mut v = value;
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if ui.add(egui::Slider::new(&mut v, 0.0..=0.45)).changed() {
                            if let Some(s) = self.selected_mut() {
                                match label {
                                    "Left" => s.crop_l = v,
                                    "Top" => s.crop_t = v,
                                    "Right" => s.crop_r = v,
                                    _ => s.crop_b = v,
                                }
                            }
                        }
                    });
                }
                if ui.button("Auto-Trim black borders").clicked() {
                    let frame = self.providers.frames().get(&src.id).cloned();
                    match frame.as_deref().and_then(compose::auto_trim_crop) {
                        Some((l, t, r, b)) => {
                            if let Some(s2) = self.selected_mut() {
                                s2.crop_l = l; s2.crop_t = t; s2.crop_r = r; s2.crop_b = b;
                            }
                            self.notice = Some("Auto-Trim applied.".into());
                        }
                        None => self.notice = Some("Auto-Trim: no black border detected on the current frame.".into()),
                    }
                }
                if let Some(hint) = capture::capture_card_audio_hint(&src.name) {
                    ui.label(egui::RichText::new(hint).size(11.0).color(DIM));
                }
                if ui.button(self.tr("close")).clicked() {
                    self.show_properties = false;
                }
                });
            });
        if !open {
            self.show_properties = false;
        }
    }

    fn filters_dialog(&mut self, ctx: &egui::Context) {
        let Some(src) = self.selected().cloned() else {
            self.show_filters = false;
            return;
        };
        let mut open = true;
        egui::Window::new(format!("{} - {}", self.tr2("Filters", "Filter"), src.name))
            .open(&mut open)
            .collapsible(false)
            .default_width(380.0)
            .show(ctx, |ui| {
              egui::ScrollArea::vertical()
                .max_height(520.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                for (idx, (label, value, range)) in [
                    (self.tr2("Brightness", "Kecerahan"), src.brightness, -0.5f32..=0.5f32),
                    (self.tr2("Contrast", "Kontras"), src.contrast, 0.5..=1.5),
                    (self.tr2("Saturation", "Saturasi"), src.saturation, 0.0..=2.0),
                    (self.tr2("Opacity", "Opasitas"), src.opacity, 0.0..=1.0),
                    (self.tr2("Sharpen", "Pertajam"), src.sharpen, 0.0..=2.0),
                    (self.tr2("Rounded Corners", "Sudut Membulat"), src.rounded_corners, 0.0..=0.5),
                    (self.tr2("Border Width", "Lebar Bingkai"), src.border_width, 0.0..=24.0),
                    (self.tr2("Beauty Smooth", "Beauty Halus"), src.beauty_smooth, 0.0..=1.0),
                    (self.tr2("Beauty Brighten", "Beauty Cerah"), src.beauty_brighten, 0.0..=1.0),
                    (self.tr2("Beauty Warmth", "Beauty Hangat"), src.beauty_warmth, 0.0..=1.0),
                ]
                .into_iter()
                .enumerate()
                {
                    let mut v = value;
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if ui.add(egui::Slider::new(&mut v, range)).changed() {
                            if let Some(s) = self.selected_mut() {
                                match idx {
                                    0 => s.brightness = v,
                                    1 => s.contrast = v,
                                    2 => s.saturation = v,
                                    4 => s.sharpen = v,
                                    5 => s.rounded_corners = v,
                                    6 => s.border_width = v,
                                    7 => s.beauty_smooth = v,
                                    8 => s.beauty_brighten = v,
                                    9 => s.beauty_warmth = v,
                                    _ => s.opacity = v,
                                }
                            }
                        }
                    });
                }
                // Border color picker (was stored but unreachable).
                {
                    let mut bc = egui::Color32::from_rgb(
                        src.border_color[0],
                        src.border_color[1],
                        src.border_color[2],
                    );
                    ui.horizontal(|ui| {
                        ui.label(self.tr2("Border color", "Warna bingkai"));
                        if ui.color_edit_button_srgba(&mut bc).changed() {
                            if let Some(s) = self.selected_mut() {
                                s.border_color = [bc.r(), bc.g(), bc.b()];
                            }
                        }
                    });
                }
                ui.separator();
                ui.label(egui::RichText::new(self.tr2("Chroma Key (green screen)", "Chroma Key (layar hijau)")).strong().color(TEXT));
                let mut chroma = src.chroma_enabled;
                if ui.checkbox(&mut chroma, self.tr2("Enable Chroma Key", "Nyalakan Chroma Key")).changed() {
                    if let Some(s) = self.selected_mut() {
                        s.chroma_enabled = chroma;
                    }
                }
                let mut key_color =
                    egui::Color32::from_rgb(src.chroma_color[0], src.chroma_color[1], src.chroma_color[2]);
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Key color", "Warna kunci"));
                    if ui.color_edit_button_srgba(&mut key_color).changed() {
                        if let Some(s) = self.selected_mut() {
                            s.chroma_color = [key_color.r(), key_color.g(), key_color.b()];
                        }
                    }
                });
                for (label, value, range) in [
                    (self.tr2("Similarity", "Kemiripan"), src.chroma_similarity, 0.0f32..=1.0f32),
                    (self.tr2("Smoothness", "Kehalusan tepi"), src.chroma_smoothness, 0.01..=0.5),
                ] {
                    let mut v = value;
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if ui.add(egui::Slider::new(&mut v, range)).changed() {
                            if let Some(s) = self.selected_mut() {
                                if value == src.chroma_similarity {
                                    s.chroma_similarity = v;
                                } else {
                                    s.chroma_smoothness = v;
                                }
                            }
                        }
                    });
                }
                ui.separator();
                ui.label(egui::RichText::new("LUT (.cube)").strong().color(TEXT));
                let mut lut_path = src.lut_path.clone();
                ui.label(egui::RichText::new(self.tr2("LUT file path (.cube color filter)", "Path file LUT (.cube, filter warna)")).size(11.5).color(DIM));
                if ui.text_edit_singleline(&mut lut_path).changed() {
                    if let Some(s) = self.selected_mut() {
                        s.lut_path = lut_path;
                    }
                }
                if !src.lut_path.is_empty() {
                    if compose::lut_for(&src.lut_path).is_some() {
                        ui.label(egui::RichText::new("LUT loaded.").color(GREEN).size(11.5));
                    } else {
                        ui.label(
                            egui::RichText::new("LUT could not be loaded (check .cube file).")
                                .color(AMBER)
                                .size(11.5),
                        );
                    }
                }
                let mut strength = src.lut_strength;
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Strength", "Kekuatan"));
                    if ui.add(egui::Slider::new(&mut strength, 0.0..=1.0)).changed() {
                        if let Some(s) = self.selected_mut() {
                            s.lut_strength = strength;
                        }
                    }
                });
                ui.separator();
                ui.label(egui::RichText::new("Face AR (camera/media)").strong().color(TEXT));
                ui.horizontal(|ui| {
                    for style in extras::FaceArStyle::all() {
                        if ui.radio(src.face_ar == style, style.label()).clicked() {
                            if let Some(s) = self.selected_mut() {
                                s.face_ar = style;
                            }
                        }
                    }
                });
                ui.label(egui::RichText::new("Built-in face detection, no model download. Works best front-facing with good light.").size(11.0).color(DIM));
                ui.separator();
                ui.label(egui::RichText::new("Chatbox CSS Preset").strong().color(TEXT));
                ui.horizontal(|ui| {
                    for preset in extras::CssPreset::all() {
                        if ui.radio(src.css_preset == preset, preset.label()).clicked() {
                            if let Some(s) = self.selected_mut() {
                                s.css_preset = preset;
                            }
                        }
                    }
                });
                let mut counter_label = src.counter_label.clone();
                ui.horizontal(|ui| {
                    ui.label(self.tr2("Counter label", "Label counter"));
                    if ui.text_edit_singleline(&mut counter_label).changed() {
                        if let Some(s) = self.selected_mut() {
                            s.counter_label = counter_label;
                        }
                    }
                });
                if ui.button(self.tr2("Reset Filters", "Reset Filter")).clicked() {
                    if let Some(s) = self.selected_mut() {
                        let fresh = Source::new(s.id, s.kind, s.id as usize);
                        s.brightness = fresh.brightness;
                        s.contrast = fresh.contrast;
                        s.saturation = fresh.saturation;
                        s.opacity = fresh.opacity;
                        s.sharpen = fresh.sharpen;
                        s.rounded_corners = fresh.rounded_corners;
                        s.border_width = fresh.border_width;
                        s.border_color = fresh.border_color;
                        s.beauty_smooth = fresh.beauty_smooth;
                        s.beauty_brighten = fresh.beauty_brighten;
                        s.beauty_warmth = fresh.beauty_warmth;
                        s.chroma_enabled = fresh.chroma_enabled;
                        s.chroma_color = fresh.chroma_color;
                        s.chroma_similarity = fresh.chroma_similarity;
                        s.chroma_smoothness = fresh.chroma_smoothness;
                        s.lut_path = fresh.lut_path;
                        s.lut_strength = fresh.lut_strength;
                        s.face_ar = fresh.face_ar;
                        s.css_preset = fresh.css_preset;
                    }
                    self.notice = Some(self.tr2("Filters reset.", "Filter direset.").into());
                }
                if ui.button(self.tr2("Close", "Tutup")).clicked() {
                    self.show_filters = false;
                }
                });
            });
        if !open {
            self.show_filters = false;
        }
    }

    fn settings_dialog(&mut self, ctx: &egui::Context, stats: &engine::EngineStats) {
        let mut open = true;
        egui::Window::new(self.tr("settings"))
            .open(&mut open)
            .collapsible(false)
            .default_width(640.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (tab, key) in [
                        (SettingsTab::General, "general"),
                        (SettingsTab::Stream, "stream"),
                        (SettingsTab::Output, "output"),
                        (SettingsTab::Audio, "audio"),
                        (SettingsTab::Video, "video"),
                        (SettingsTab::Adaptive, "adaptive"),
                        (SettingsTab::Hotkeys, "hotkeys"),
                        (SettingsTab::Updates, "updates"),
                        (SettingsTab::About, "about"),
                    ] {
                        let label = self.tr(key);
                        let active = self.settings_tab == tab;
                        let btn = egui::Button::new(
                            egui::RichText::new(label).color(if active {
                                egui::Color32::WHITE
                            } else {
                                TEXT
                            }),
                        )
                        .fill(if active { SELECT_TINT } else { PANEL2 });
                        if ui.add(btn).clicked() {
                            self.settings_tab = tab;
                            if tab == SettingsTab::About && self.probe.is_none() {
                                self.probe = Some(probe::run());
                            }
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                match self.settings_tab {
                    SettingsTab::General => {
                        ui.label(egui::RichText::new(self.tr2("Profile", "Profil")).strong().color(TEXT));
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {}",
                                self.tr2("Profile file", "File profil"),
                                profile_path().display()
                            ))
                            .size(11.5)
                            .color(DIM),
                        );
                        ui.horizontal(|ui| {
                            if ui.button(self.tr2("Save Profile Now", "Simpan Profil Sekarang")).clicked() {
                                save_profile(&self.profile);
                                self.notice = Some(self.tr2("Profile saved.", "Profil tersimpan.").into());
                            }
                            if ui.button(self.tr("refresh_devices")).clicked() {
                                self.refresh_devices();
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Canvas orientation", "Orientasi canvas")).strong().color(TEXT));
                        ui.horizontal(|ui| {
                            for (orient, label) in [
                                (Orientation::Landscape, "Landscape 16:9"),
                                (Orientation::Portrait, self.tr2("Portrait 9:16", "Potret 9:16")),
                            ] {
                                if ui
                                    .radio(self.profile.orientation == orient, label)
                                    .clicked()
                                {
                                    self.profile.orientation = orient;
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr("language")).strong().color(TEXT));
                        ui.horizontal(|ui| {
                            if ui.radio(!self.language_id, "English").clicked() {
                                self.language_id = false; self.profile.language_id = false;
                            }
                            if ui.radio(self.language_id, "Bahasa Indonesia").clicked() {
                                self.language_id = true; self.profile.language_id = true;
                            }
                        });
                        ui.label(egui::RichText::new(self.tr("ui_scale")).strong().color(TEXT));
                        ui.horizontal(|ui| {
                            for pct in [100u32, 110, 125, 150] {
                                if ui.radio(self.profile.ui_scale_percent == pct, format!("{pct}%")).clicked() {
                                    self.profile.ui_scale_percent = pct;
                                    self.ui_scale = pct as f32 / 100.0;
                                    ctx.set_pixels_per_point(self.ui_scale);
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr("memory_guard")).strong().color(TEXT));
                        let lbl = self.tr2("Lower preview detail under RAM pressure (output unaffected)", "Turunkan detail pratinjau saat RAM tertekan (output tidak terpengaruh)");
                        ui.checkbox(&mut self.profile.memory_guard_enabled, lbl);
                        ui.label(egui::RichText::new(memguard::describe(&self.mem_snapshot)).size(11.5).color(DIM));
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Interface font", "Font antarmuka")).strong().color(TEXT));
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(&mut self.profile.ui_font_family);
                            if ui.button(self.tr2("Default", "Bawaan")).clicked() {
                                self.profile.ui_font_family.clear();
                                apply_theme(ctx);
                            }
                            if ui.button(self.tr2("Apply font", "Terapkan font")).clicked() {
                                let name = self.profile.ui_font_family.trim().to_string();
                                if name.is_empty() {
                                    self.notice = Some(self.tr2("Type a font name first, or use Default.", "Ketik nama font dulu, atau pakai Bawaan.").into());
                                } else {
                                    apply_named_font(ctx, &name);
                                    self.notice = Some(format!(
                                        "{} {name} - {}",
                                        self.tr2("Font applied:", "Font diterapkan:"),
                                        self.tr2("if nothing changed, that font is not installed.", "kalau tidak berubah, font itu tidak terpasang.")
                                    ));
                                }
                            }
                        });
                        ui.label(egui::RichText::new(self.tr2("Type a system font family installed on this PC (e.g. Segoe UI). Empty = AdiStudio default.", "Ketik nama font sistem yang terpasang di PC ini (mis. Segoe UI). Kosong = bawaan AdiStudio.")).size(11.5).color(DIM));
                    }
                    SettingsTab::Stream => {
                        ui.label(egui::RichText::new(self.tr2("Manual RTMP (alternative path - not required)", "RTMP manual (jalur alternatif - tidak wajib diisi)")).strong().color(TEXT));
                        ui.label(
                            egui::RichText::new(
                                self.tr2("Signed in? You do not need this form: Manage Broadcast creates the LIVE room from your account and fills URL + key automatically. Only fill this in for a manual RTMP/RTMPS encoder path with a Server URL and stream key from your platform's official LIVE/encoder settings. AdiStudio never asks for your platform password.", "Sudah login? Form ini tidak wajib: Manage Broadcast membuat room LIVE dari akunmu dan mengisi URL + key otomatis. Isi form ini hanya untuk jalur encoder RTMP/RTMPS manual dengan Server URL dan stream key dari pengaturan LIVE/encoder resmi platform kamu. AdiStudio tidak pernah meminta kata sandi platform kamu."),
                            )
                            .size(11.5)
                            .color(DIM),
                        );
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Server URL", "URL Server")).size(11.5).color(DIM));
                        ui.text_edit_singleline(&mut self.profile.rtmp_url);
                        ui.label(egui::RichText::new(self.tr2("Stream key (session only, never saved or logged)", "Stream key (hanya sesi ini, tidak pernah disimpan atau dicatat)")).size(11.5).color(DIM));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.stream_key).password(true),
                        );
                        ui.add_space(6.0);
                        if stats.streaming {
                            ui.label(
                                egui::RichText::new(format!(
                                    "LIVE {} - {} kbps",
                                    fmt_duration(stats.stream_secs),
                                    stats.stream_bitrate_kbps
                                ))
                                .color(GREEN),
                            );
                        }
                        let label = if stats.streaming { self.tr2("Stop Streaming", "Hentikan Streaming") } else { self.tr2("Go LIVE", "Mulai LIVE") };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(label).color(egui::Color32::WHITE),
                                )
                                .fill(RED),
                            )
                            .clicked()
                        {
                            self.toggle_stream();
                        }
                        if let Some(err) = &stats.last_error {
                            ui.label(egui::RichText::new(err).color(AMBER).size(11.5));
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("YouTube Double Stream", "Streaming Ganda YouTube")).strong().color(TEXT));
                        let lbl = self.tr2("Also stream to YouTube (second RTMP output)", "Streaming juga ke YouTube (output RTMP kedua)");
                        ui.checkbox(&mut self.profile.youtube_enabled, lbl);
                        ui.label(egui::RichText::new(self.tr2("YouTube stream key (session only)", "Stream key YouTube (hanya sesi ini)")).size(11.5).color(DIM));
                        ui.add(egui::TextEdit::singleline(&mut self.youtube_key).password(true));
                        ui.label(egui::RichText::new(self.tr2("Uses rtmp://a.rtmp.youtube.com/live2 with your own key from YouTube Studio.", "Menggunakan rtmp://a.rtmp.youtube.com/live2 dengan key kamu sendiri dari YouTube Studio.")).size(11.0).color(DIM));
                    }
                    SettingsTab::Output => {
                        ui.label(egui::RichText::new(self.tr2("Recording", "Rekaman")).strong().color(TEXT));
                        ui.label(egui::RichText::new("Folder").size(11.5).color(DIM));
                        ui.text_edit_singleline(&mut self.profile.record_dir);
                        ui.horizontal(|ui| {
                            if ui.button(self.tr2("Open Folder", "Buka Folder")).clicked() {
                                open_folder(&self.profile.record_dir);
                            }
                            let label = if stats.recording {
                                self.tr2("Stop Recording", "Hentikan Rekaman")
                            } else {
                                self.tr2("Start Recording", "Mulai Rekaman")
                            };
                            if ui.button(label).clicked() {
                                self.toggle_record();
                            }
                        });
                        if ui
                            .button(self.tr2("Remux latest MKV to MP4", "Ubah MKV terakhir ke MP4"))
                            .on_hover_text(self.tr2(
                                "One click, no re-encode (stream copy). Needs ffmpeg on PATH; AdiStudio does not bundle it.",
                                "Sekali klik, tanpa encode ulang (stream copy). Butuh ffmpeg di PATH; AdiStudio tidak menyertakannya.",
                            ))
                            .clicked()
                        {
                            self.remux_latest_mkv();
                        }
                        if stats.recording {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {} -> {}",
                                    self.tr2("Recording", "Merekam"),
                                    fmt_duration(stats.record_secs),
                                    stats.record_path
                                ))
                                .size(11.5)
                                .color(GREEN),
                            );
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Bitrate").strong().color(TEXT));
                        // 1.0.42: cap the control itself at the
                        // preset's safe rate so Settings can never
                        // again show 4500 while encode sends 2500.
                        let video_kbps_cap = self
                            .profile
                            .output_preset()
                            .safe_video_bitrate_kbps(u32::MAX);
                        ui.horizontal(|ui| {
                            ui.label("Video kbps");
                            ui.add(
                                egui::DragValue::new(&mut self.profile.video_bitrate_kbps)
                                    .range(500..=video_kbps_cap)
                                    .speed(100),
                            );
                            ui.label("Audio kbps");
                            ui.add(
                                egui::DragValue::new(&mut self.profile.audio_bitrate_kbps)
                                    .range(64..=320)
                                    .speed(8),
                            );
                        });
                        ui.label(
                            egui::RichText::new(self.tr2("Bitrate changes apply the next time recording/streaming starts.", "Perubahan bitrate berlaku saat rekaman/streaming berikutnya dimulai."))
                                .size(11.0)
                                .color(DIM),
                        );
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Format / Tracks / Replay / Encoder", "Format / Track / Replay / Encoder")).strong().color(TEXT));
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Record format", "Format rekaman"));
                            for fmt in ["mp4", "mkv", "flv"] {
                                if ui.radio(self.profile.record_format == fmt, fmt.to_uppercase()).clicked() {
                                    self.profile.record_format = fmt.into();
                                }
                            }
                        });
                        let lbl = self.tr2("Multi-track recording (mix + mic + desktop + extras; MKV only)", "Rekaman multi-track (mix + mikrofon + desktop + tambahan; khusus MKV)");
                        ui.checkbox(&mut self.profile.multitrack, lbl);
                        if self.profile.multitrack && self.profile.record_format != "mkv" {
                            hint_text(ui, self.tr2("MP4/FLV keep one mixed track; choose MKV for separate tracks.", "MP4/FLV tetap satu track campuran; pilih MKV untuk track terpisah."));
                        }
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Replay buffer seconds (0=off)", "Replay buffer detik (0=mati)"));
                            ui.add(egui::DragValue::new(&mut self.profile.replay_secs).range(0..=300).speed(5));
                            if ui.button(self.tr("save_replay")).clicked() {
                                self.save_replay();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Encoder");
                            for (v, label) in [("auto", self.tr2("Auto (hardware first)", "Auto (hardware dulu)")), ("hardware", self.tr2("Hardware only", "Hardware saja")), ("software", "Software OpenH264")] {
                                if ui.radio(self.profile.encoder_pref == v, label).clicked() {
                                    self.profile.encoder_pref = v.into();
                                }
                            }
                        });
                        hint_text(ui, self.tr2("Auto: hardware encoder if present, else software silently. Hardware only: fails honestly if none. Applies next output start.", "Auto: encoder hardware bila ada, kalau tidak software diam-diam. Hardware saja: gagal jujur kalau tidak ada. Berlaku saat output berikutnya dimulai."));
                        {
                            // 1.0.40: cached probe (no COM/MF
                            // enumeration per repaint); Refresh is
                            // the explicit re-check after a driver
                            // install. The label states what the
                            // chosen mode will really do.
                            let hw = mfenc::probe_hardware_encoders();
                            let (chosen, chosen_color) =
                                match mfenc::choose_encoder(&self.profile.encoder_pref, &hw) {
                                    mfenc::EncoderChoice::Hardware(info) => (
                                        format!(
                                            "{} ({}) - {}",
                                            info.name,
                                            info.vendor,
                                            self.tr2(
                                                "hardware will be used",
                                                "hardware akan dipakai"
                                            )
                                        ),
                                        GREEN,
                                    ),
                                    mfenc::EncoderChoice::Software => (
                                        self.tr2(
                                            "OpenH264 software (hardware not used)",
                                            "Software OpenH264 (hardware tidak dipakai)",
                                        )
                                        .to_string(),
                                        DIM,
                                    ),
                                    mfenc::EncoderChoice::AutoSoftwareFallback => (
                                        self.tr2(
                                            "OpenH264 software fallback (no hardware encoder found)",
                                            "Cadangan software OpenH264 (encoder hardware tidak ditemukan)",
                                        )
                                        .to_string(),
                                        AMBER,
                                    ),
                                    mfenc::EncoderChoice::HardwareUnavailable => (
                                        self.tr2(
                                            "NONE - Hardware only will refuse to start (no hardware encoder found). Choose Auto or Software.",
                                            "TIDAK ADA - mode Hardware saja akan menolak mulai (encoder hardware tidak ditemukan). Pilih Auto atau Software.",
                                        )
                                        .to_string(),
                                        AMBER,
                                    ),
                                };
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}: {} {}",
                                        self.tr2("GPU encoder probe", "Cek encoder GPU"),
                                        hw.len(),
                                        self.tr2(
                                            "hardware encoder(s) found",
                                            "encoder hardware ditemukan"
                                        ),
                                    ))
                                    .size(11.0)
                                    .color(DIM),
                                );
                                if ui
                                    .small_button(self.tr2("Refresh", "Periksa ulang"))
                                    .on_hover_text(self.tr2(
                                        "Re-check hardware encoders now (e.g. after installing a GPU driver).",
                                        "Periksa ulang encoder hardware sekarang (mis. setelah pasang driver GPU).",
                                    ))
                                    .clicked()
                                {
                                    mfenc::probe_hardware_encoders_fresh();
                                }
                            });
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}: {chosen}",
                                    self.tr2("Will use", "Akan memakai")
                                ))
                                .size(11.0)
                                .color(chosen_color),
                            );
                            for info in &hw {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "  - {} ({})",
                                        info.name, info.vendor
                                    ))
                                    .size(11.0)
                                    .color(DIM),
                                );
                            }
                            if (stats.streaming || stats.recording)
                                && !stats.encoder_name.is_empty()
                            {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{}: {}",
                                        self.tr2("Encoding now", "Sedang encode"),
                                        stats.encoder_name
                                    ))
                                    .size(11.0)
                                    .color(GREEN),
                                );
                                if let Some(reason) = &stats.encoder_fallback_reason {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}: {reason}",
                                            self.tr2(
                                                "Fallback reason",
                                                "Alasan cadangan software"
                                            )
                                        ))
                                        .size(11.0)
                                        .color(AMBER),
                                    );
                                }
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Dual Output (landscape + portrait)", "Output Ganda (landscape + potret)")).strong().color(TEXT));
                        let lbl = self.tr2("Encode both orientations simultaneously", "Encode kedua orientasi sekaligus");
                        ui.checkbox(&mut self.profile.dual_output, lbl);
                        ui.label(
                            egui::RichText::new(
                                self.tr2("Recording writes -landscape.mp4 and -portrait.mp4 at the same time. For dual streaming, enter the second orientation Server URL below (same stream key is used unless the URL already contains it).", "Rekaman menulis -landscape.mp4 dan -portrait.mp4 pada saat yang sama. Untuk streaming ganda, masukkan URL Server orientasi kedua di bawah (stream key yang sama dipakai kecuali URL sudah memuatnya)."),
                            )
                            .size(11.5)
                            .color(DIM),
                        );
                        ui.label(egui::RichText::new(self.tr2("Second orientation Server URL", "URL Server orientasi kedua")).size(11.5).color(DIM));
                        ui.text_edit_singleline(&mut self.profile.dual_rtmp_url);
                        if stats.dual_recording {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}: {} + {}",
                                    self.tr2("Dual recording", "Rekaman ganda"),
                                    stats.record_path, stats.dual_record_path
                                ))
                                .size(11.5)
                                .color(GREEN),
                            );
                        }
                    }
                    SettingsTab::Audio => {
                        ui.label(egui::RichText::new(self.tr2("Microphone", "Mikrofon")).strong().color(TEXT));
                        let inputs = audio::list_input_devices();
                        if inputs.is_empty() {
                            ui.label(egui::RichText::new(self.tr2("No microphone detected.", "Mikrofon tidak terdeteksi.")).color(AMBER));
                        } else {
                            let mut device = self.profile.mic_device.clone();
                            let current = if device.is_empty() {
                                format!(
                                    "{} ({})",
                                    self.tr2("Default", "Bawaan"),
                                    audio::default_input_name().unwrap_or_default()
                                )
                            } else {
                                device.clone()
                            };
                            egui::ComboBox::from_id_salt("mic_device")
                                .selected_text(current)
                                .width(ui.available_width())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut device, String::new(), self.tr2("Default", "Bawaan"));
                                    for name in &inputs {
                                        ui.selectable_value(&mut device, name.clone(), name);
                                    }
                                });
                            if device != self.profile.mic_device {
                                self.profile.mic_device = device;
                                self.restart_audio();
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Desktop audio", "Audio desktop")).strong().color(TEXT));
                        ui.label(
                            egui::RichText::new(if cfg!(windows) {
                                self.tr2("Captured with WASAPI loopback from the default output device.", "Ditangkap dengan loopback WASAPI dari perangkat output bawaan.")
                            } else {
                                self.tr2("Captured from a monitor input device when present.", "Ditangkap dari perangkat input monitor bila tersedia.")
                            })
                            .size(11.5)
                            .color(DIM),
                        );
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(self.tr2("Per-app audio capture", "Capture audio per-app")).strong().color(TEXT));
                        ui.label(
                            egui::RichText::new(
                                self.tr2("Capture only one application's audio (WASAPI process loopback, Windows 11) instead of the whole desktop.", "Tangkap audio satu aplikasi saja (loopback proses WASAPI, Windows 11), bukan seluruh desktop."),
                            )
                            .size(11.5)
                            .color(DIM),
                        );
                        {
                            let processes = capture::list_processes();
                            let mut pid = self.profile.desktop_app_pid;
                            let current = if pid == 0 {
                                self.tr2("All desktop audio", "Semua audio desktop").to_owned()
                            } else if self.profile.desktop_app_name.is_empty() {
                                format!("pid {pid}")
                            } else {
                                self.profile.desktop_app_name.clone()
                            };
                            egui::ComboBox::from_id_salt("per_app_audio")
                                .selected_text(current)
                                .width(ui.available_width())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut pid, 0, self.tr2("All desktop audio", "Semua audio desktop"));
                                    for proc_ in &processes {
                                        if let Ok(p) = proc_.id.parse::<u32>() {
                                            ui.selectable_value(&mut pid, p, &proc_.name);
                                        }
                                    }
                                });
                            if pid != self.profile.desktop_app_pid {
                                self.profile.desktop_app_pid = pid;
                                self.profile.desktop_app_name = processes
                                    .iter()
                                    .find(|p| p.id == pid.to_string())
                                    .map(|p| p.name.clone())
                                    .unwrap_or_default();
                                self.restart_audio();
                            }
                            if processes.is_empty() {
                                ui.label(
                                    egui::RichText::new(
                                        self.tr2("Process list is available on Windows; whole-desktop loopback is used here.", "Daftar proses tersedia di Windows; di sini loopback seluruh desktop yang dipakai."),
                                    )
                                    .size(11.0)
                                    .color(DIM),
                                );
                            }
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Pro Audio Expert + Ducking").strong().color(TEXT));
                        let lbl = self.tr2("Enable mic chain (gain/gate/EQ/compressor/limiter)", "Aktifkan rantai mikrofon (gain/gate/EQ/compressor/limiter)");
                        ui.checkbox(&mut self.profile.pro_audio.enabled, lbl);
                        let lbl = self.tr2("Noise suppression (RNNoise: fan/keyboard)", "Peredam bising (RNNoise: kipas/keyboard)");
                        ui.checkbox(&mut self.profile.pro_audio.noise_suppression, lbl);
                        {
                            let lbl_ratio = self.tr2("Ratio", "Rasio");
                            let lbl_thresh = self.tr2("Threshold dB", "Ambang dB");
                            let lbl_ducking = self.tr2("Sidechain ducking (desktop dips while you talk)", "Ducking sidechain (audio desktop turun saat kamu bicara)");
                            let lbl_duck_amount = self.tr2("Duck amount dB", "Jumlah duck dB");
                            let lbl_auto_makeup = self.tr2("Broadcast loudness auto makeup gain", "Makeup gain otomatis untuk loudness siaran");
                            let pa = &mut self.profile.pro_audio;
                            ui.horizontal(|ui| {
                                ui.label("Gain dB");
                                ui.add(egui::DragValue::new(&mut pa.gain_db).range(-30.0..=30.0).speed(0.5));
                                ui.label("Gate dB");
                                ui.add(egui::DragValue::new(&mut pa.gate_threshold_db).range(-80.0..=0.0).speed(0.5));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Comp dB");
                                ui.add(egui::DragValue::new(&mut pa.comp_threshold_db).range(-60.0..=0.0).speed(0.5));
                                ui.label(lbl_ratio);
                                ui.add(egui::DragValue::new(&mut pa.comp_ratio).range(1.0..=20.0).speed(0.1));
                                ui.label("Makeup dB");
                                ui.add(egui::DragValue::new(&mut pa.comp_makeup_db).range(0.0..=24.0).speed(0.5));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Limiter dB");
                                ui.add(egui::DragValue::new(&mut pa.limiter_ceiling_db).range(-12.0..=0.0).speed(0.1));
                                ui.label("EQ L/M/H dB");
                                ui.add(egui::DragValue::new(&mut pa.eq_low_db).range(-15.0..=15.0).speed(0.5));
                                ui.add(egui::DragValue::new(&mut pa.eq_mid_db).range(-15.0..=15.0).speed(0.5));
                                ui.add(egui::DragValue::new(&mut pa.eq_high_db).range(-15.0..=15.0).speed(0.5));
                            });
                            ui.checkbox(&mut pa.ducking_enabled, lbl_ducking);
                            ui.horizontal(|ui| {
                                ui.label(lbl_duck_amount);
                                ui.add(egui::DragValue::new(&mut pa.ducking_amount_db).range(-30.0..=0.0).speed(0.5));
                                ui.label(lbl_thresh);
                                ui.add(egui::DragValue::new(&mut pa.ducking_threshold_db).range(-60.0..=0.0).speed(0.5));
                            });
                            ui.checkbox(&mut pa.auto_makeup_enabled, lbl_auto_makeup);
                            ui.horizontal(|ui| {
                                ui.label("Target RMS dB");
                                ui.add(egui::DragValue::new(&mut pa.target_rms_db).range(-30.0..=-6.0).speed(0.5));
                            });
                            ui.horizontal(|ui| {
                            });
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("ReaStream DAW Receiver").strong().color(TEXT));
                        let lbl = self.tr2("Receive DAW audio over UDP 58710 into mixer (native ReaStream)", "Terima audio DAW lewat UDP 58710 ke mixer (ReaStream native)");
                        ui.checkbox(&mut self.profile.reastream_enabled, lbl);
                        ui.horizontal(|ui| {
                            ui.label(self.tr2("Identifier", "Pengenal"));
                            ui.add(egui::TextEdit::singleline(&mut self.profile.reastream_identifier).desired_width(180.0).hint_text("default"));
                        });
                        ui.label(egui::RichText::new(self.tr2("Set the same identifier in your DAW's ReaStream (Send) - default is 'default', max 31 chars. First two channels enter the stereo mix, resampled to 48 kHz. Allow AdiStudio through Windows Firewall for UDP 58710. MIDI packets are counted, not synthesized.", "Atur pengenal yang sama di ReaStream (Send) DAW kamu - bawaannya 'default', maks 31 karakter. Dua channel pertama masuk ke mix stereo, di-resample ke 48 kHz. Izinkan AdiStudio lewat Windows Firewall untuk UDP 58710. Paket MIDI dihitung, tidak disintesis.")).size(11.0).color(DIM));
                        if let Some(rx) = &self.reastream_rx {
                            ui.label(egui::RichText::new(rx.status_line()).size(11.0).color(GREEN));
                        }
                        ui.label(egui::RichText::new(self.tr2("Official ReaStream VST (your ReaPlugs install)", "VST ReaStream resmi (instalasi ReaPlugs kamu)")).strong().color(TEXT));
                        ui.label(egui::RichText::new(self.tr2("Path to reastream-standalone.dll from your own ReaPlugs installation. AdiStudio hosts it in an isolated helper; set Identifier + Receive + Enabled in the plug-in window. AdiStudio does not bundle Cockos binaries.", "Path ke reastream-standalone.dll dari instalasi ReaPlugs kamu sendiri. AdiStudio menjalankannya di helper terisolasi; atur Identifier + Receive + Enabled di jendela plug-in. AdiStudio tidak menyertakan binary Cockos.")).size(11.0).color(DIM));
                        ui.text_edit_singleline(&mut self.profile.reastream_vst_path);
                        ui.horizontal(|ui| {
                            if self.vst_host.is_none() {
                                if ui.button(self.tr2("Start VST Host", "Mulai VST Host")).clicked() {
                                    match extras::VstHostProcess::start(
                                        &self.profile.reastream_vst_path.clone(),
                                        self.audio_state.clone(),
                                    ) {
                                        Ok(host) => {
                                            self.vst_status = self.tr2("VST host running", "VST host berjalan").into();
                                            self.vst_host = Some(host);
                                        }
                                        Err(e) => self.vst_status = e,
                                    }
                                }
                            } else if ui.button(self.tr2("Stop VST Host", "Hentikan VST Host")).clicked() {
                                if let Some(host) = self.vst_host.take() {
                                    host.stop();
                                }
                                self.vst_status = self.tr2("VST host stopped", "VST host berhenti").into();
                            }
                            if let Some(host) = &self.vst_host {
                                let line = host.status.lock().unwrap().clone();
                                ui.label(egui::RichText::new(line).size(11.0).color(DIM));
                            } else if !self.vst_status.is_empty() {
                                ui.label(egui::RichText::new(&self.vst_status).size(11.0).color(DIM));
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Text-to-Speech").strong().color(TEXT));
                        let lbl = self.tr2("Read chat/gift/follow aloud (Windows SAPI voice, into mix)", "Bacakan chat/gift/follow dengan suara (suara Windows SAPI, ke mix)");
                        ui.checkbox(&mut self.profile.tts_enabled, lbl);
                        if ui.button(self.tr2("Test TTS", "Tes TTS")).clicked() {
                            if self.tts.is_none() {
                                self.tts = Some(extras::TtsQueue::start(self.audio_state.clone()));
                            }
                            if let Some(tts) = &self.tts {
                                tts.speak("AdiStudio text to speech test");
                            }
                        }
                        let (mic_err, desk_err) = {
                            let st = self.audio_state.lock().unwrap();
                            (st.mic.error.clone(), st.desktop.error.clone())
                        };
                        if let Some(e) = mic_err {
                            ui.label(egui::RichText::new(self.human_audio_error(&e, true)).color(AMBER).size(12.0));
                        }
                        if let Some(e) = desk_err {
                            ui.label(
                                egui::RichText::new(self.human_audio_error(&e, false)).color(AMBER).size(12.0),
                            );
                        }
                    }
                    SettingsTab::Video => {
                        ui.label(egui::RichText::new("Canvas").strong().color(TEXT));
                        ui.horizontal(|ui| {
                            for orient in [Orientation::Landscape, Orientation::Portrait] {
                                let label = format!(
                                    "{} {}",
                                    orient.label(),
                                    self.profile
                                        .output_preset()
                                        .canvas_size(orient)
                                        .0
                                );
                                let (w, h) = self.profile.output_preset().canvas_size(orient);
                                let label = format!("{} {}x{}", orient.label(), w, h);
                                let _ = label;
                                if ui
                                    .radio(
                                        self.profile.orientation == orient,
                                        format!(
                                            "{} {}x{}",
                                            match orient {
                                                Orientation::Landscape => "Landscape",
                                                Orientation::Portrait => {
                                                    self.tr2("Portrait", "Potret")
                                                }
                                            },
                                            w,
                                            h
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.profile.orientation = orient;
                                }
                            }
                        });
                        ui.label(egui::RichText::new(self.tr2("Output resolution / FPS", "Resolusi output / FPS")).strong().color(TEXT));
                        for preset in OutputPreset::all() {
                            let label = preset.label(self.profile.orientation);
                            if ui
                                .radio(self.profile.output_preset() == preset, label)
                                .clicked()
                            {
                                self.profile.set_output_preset(preset);
                            }
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {}: {} kbps. {}",
                                self.tr2("Recommended video bitrate for", "Bitrate video yang disarankan untuk"),
                                self.profile.output_preset().short_label(),
                                self.profile
                                    .output_preset()
                                    .recommended_video_bitrate_kbps(),
                                self.tr2("720p30 is recommended for low-spec laptops.", "720p30 disarankan untuk laptop spek rendah.")
                            ))
                            .size(11.0)
                            .color(DIM),
                        );
                        if let Some(warning) = self.profile.output_load_warning() {
                            ui.label(egui::RichText::new(warning).size(11.0).color(AMBER));
                        }
                    }
                    SettingsTab::Adaptive => {
                        ui.label(egui::RichText::new(self.tr2("Adaptive output", "Output adaptif")).strong().color(TEXT));
                        ui.label(
                            egui::RichText::new(
                                self.tr2("AdiStudio now measures CPU load live: when it saturates, video frames are shed in steps (status bar shows CPU saver ON) so audio stays smooth and lag never piles up; it recovers by itself. Dropped frames are counted in the status bar. Recommended ladder: 1080p60 -> 1080p30 -> 720p60 -> 720p30. Pick the preset in the Video tab; 720p30 is the safe default for low-spec laptops.", "AdiStudio sekarang mengukur beban CPU langsung: saat jenuh, frame video dibuang bertahap (status bar menampilkan Hemat CPU aktif) supaya audio tetap lancar dan lag tidak menumpuk; pulih sendiri saat longgar. Frame terbuang dihitung di status bar. Tangga yang disarankan: 1080p60 -> 1080p30 -> 720p60 -> 720p30. Pilih preset di tab Video; 720p30 adalah bawaan aman untuk laptop spek rendah."),
                            )
                            .size(11.5)
                            .color(DIM),
                        );
                        ui.label(format!(
                            "{}: {} - {} {} - {} {:.0}%",
                            self.tr2("Current", "Saat ini"),
                            self.profile.output_readout(),
                            self.tr2("dropped frames", "frame terbuang"),
                            stats.dropped_frames,
                            self.tr2("encoder load", "beban encoder"),
                            stats.encoder_load_pct
                        ));
                        let lbl = self.tr2("Auto-adapt: step down preset when frames drop (1080p60 -> 1080p30 -> 720p60 -> 720p30)", "Auto-adapt: turunkan preset saat frame terbuang (1080p60 -> 1080p30 -> 720p60 -> 720p30)");
                        ui.checkbox(&mut self.profile.auto_adapt_enabled, lbl);
                        if ui.button(self.tr2("Use 720p30 (recommended)", "Pakai 720p30 (disarankan)")).clicked() {
                            self.profile.set_output_preset(OutputPreset::P720_30);
                        }
                    }
                    SettingsTab::Updates => {
                        ui.label(egui::RichText::new(self.tr("updates")).strong().color(TEXT));
                        ui.label(format!("AdiStudio {}. GitHub: 0xAstrophile/AdiStudio", update::CURRENT_VERSION));
                        let lbl = self.tr2("Check automatically", "Cek otomatis");
                        ui.checkbox(&mut self.profile.auto_check_updates, lbl);
                        ui.horizontal(|ui| {
                            if ui.button(self.tr("check_updates")).clicked() {
                                match update::check_latest() {
                                    Ok(info) => {
                                        if update::is_newer(&info.version, update::CURRENT_VERSION) {
                                            if info.version == self.profile.skipped_update_version {
                                                self.update_status = format!("{} {} ({})", info.tag, self.tr("skip_version"), self.tr2("skipped", "dilewati"));
                                            } else {
                                                self.update_status = format!("{}: {}", self.tr2("Update available", "Pembaruan tersedia"), info.tag);
                                            }
                                        } else {
                                            self.update_status = self.tr2("AdiStudio is up to date.", "AdiStudio sudah versi terbaru.").into();
                                        }
                                        self.update_info = Some(info);
                                    }
                                    Err(e) => self.update_status = e,
                                }
                            }
                            if let Some(info) = self.update_info.clone() {
                                if update::is_newer(&info.version, update::CURRENT_VERSION) {
                                    if ui.button(self.tr("download_install_update")).clicked() {
                                        // Verified download only: SHA256 must match
                                        // the release SHA256SUMS.txt or nothing runs.
                                        match update::download_verified_setup(&info) {
                                            Ok(path) => {
                                                self.update_status = format!("{} {}. {}...", self.tr2("Verified", "Terverifikasi"), path.display(), self.tr2("Launching installer", "Menjalankan installer"));
                                                match std::process::Command::new(&path).spawn() {
                                                    Ok(_) => {
                                                        // Close ourselves so the
                                                        // installer can replace
                                                        // AdiStudio.exe and the
                                                        // bundled scrcpy/adb files
                                                        // without "Error opening
                                                        // file for writing". The
                                                        // installer also closes
                                                        // any helper still running
                                                        // from the install folder.
                                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                                    }
                                                    Err(e) => {
                                                        self.update_status = format!("{}: {e}", self.tr2("Could not launch installer", "Gagal menjalankan installer"));
                                                    }
                                                }
                                            }
                                            Err(e) => self.update_status = e,
                                        }
                                    }
                                    if ui.button(self.tr("skip_version")).clicked() {
                                        self.profile.skipped_update_version = info.version.clone();
                                        self.update_status = format!("{} {}", self.tr2("Skipped", "Dilewati"), info.tag);
                                    }
                                }
                            }
                        });
                        if !self.update_status.is_empty() {
                            ui.label(egui::RichText::new(&self.update_status).size(11.5).color(DIM));
                        }
                        ui.label(egui::RichText::new(self.tr2("The installer is only launched after its SHA256 matches the release SHA256SUMS.txt. Profile and session are preserved.", "Installer hanya dijalankan setelah SHA256-nya cocok dengan SHA256SUMS.txt rilis. Profil dan sesi tetap terjaga.")).size(11.5).color(DIM));
                    }
                    SettingsTab::Hotkeys => {
                        ui.label(egui::RichText::new(self.tr2("Click Bind, then press the key combination. Esc cancels.", "Klik Atur tombol, lalu tekan kombinasi tombolnya. Esc membatalkan.")).size(11.5).color(DIM));
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for (action, _default) in extras::HOTKEY_ACTIONS {
                                let action_label =
                                    extras::hotkey_label(action, self.language_id)
                                        .unwrap_or(action);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(action_label).size(12.0).color(TEXT));
                                    let current = self.profile.hotkeys.get(*action).cloned().unwrap_or_default();
                                    ui.label(egui::RichText::new(if current.is_empty() { self.tr2("(unbound)", "(belum diatur)").into() } else { current }).size(12.0).color(DIM));
                                    if ui.button(self.tr2("Bind", "Atur tombol")).clicked() {
                                        self.binding_action = Some(action.to_string());
                                    }
                                    if ui.button(self.tr2("Clear", "Bersihkan")).clicked() {
                                        self.profile.hotkeys.insert(action.to_string(), String::new());
                                    }
                                });
                            }
                        });
                        if ui.button(self.tr2("Reset hotkeys", "Reset pintasan")).clicked() {
                            self.profile.hotkeys = extras::default_hotkey_map();
                        }
                        ui.label(egui::RichText::new(self.tr2("Ctrl+1-9 switch scene, Ctrl+0 reset UI scale.", "Ctrl+1-9 ganti scene, Ctrl+0 reset skala UI.")).size(11.5).color(DIM));
                    }
                    SettingsTab::About => {
                        ui.heading(format!("AdiStudio {}", env!("CARGO_PKG_VERSION")));
                        ui.label(self.tr2("Native Rust live studio. Not affiliated with TikTok or ByteDance.", "Studio LIVE Rust native. Tidak berafiliasi dengan TikTok atau ByteDance."));
                        ui.add_space(6.0);
                        if ui.button(self.tr2("Run Hardware Probe", "Jalankan Cek Hardware")).clicked() {
                            self.probe = Some(probe::run());
                        }
                        if let Some(probe) = &self.probe {
                            ui.add_space(6.0);
                            for (k, v) in &probe.lines {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(k).size(12.0).color(DIM).strong(),
                                    );
                                    ui.label(egui::RichText::new(v).size(12.0).color(TEXT));
                                });
                            }
                        }
                    }
                }
                    });
                ui.add_space(6.0);
                if ui.button(self.tr2("Close", "Tutup")).clicked() {
                    self.show_settings = false;
                }
            });
        if !open {
            self.show_settings = false;
        }
    }
}

/// Load a system font by family name from the OS font folder and use
/// it as the proportional UI font. Returns false (keeping the default
/// theme) when no matching font file exists; never fakes success.
fn apply_named_font(ctx: &egui::Context, family: &str) -> bool {
    let family = family.trim();
    if family.is_empty() {
        apply_theme(ctx);
        return true;
    }
    let dirs: Vec<PathBuf> = if cfg!(windows) {
        vec![
            PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()))
                .join("Fonts"),
        ]
    } else {
        vec![
            PathBuf::from("/usr/share/fonts"),
            PathBuf::from("/usr/local/share/fonts"),
        ]
    };
    let needle = family.to_lowercase().replace(' ', "");
    for dir in dirs {
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let name = path
                    .file_stem()
                    .map(|n| {
                        n.to_string_lossy()
                            .to_lowercase()
                            .replace([' ', '-', '_'], "")
                    })
                    .unwrap_or_default();
                let ext_ok = path
                    .extension()
                    .map(|x| ["ttf", "otf"].contains(&x.to_string_lossy().to_lowercase().as_str()))
                    .unwrap_or(false);
                if ext_ok && name.starts_with(&needle) {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let mut fonts = egui::FontDefinitions::default();
                        fonts.font_data.insert(
                            "dejavu".into(),
                            egui::FontData::from_static(include_bytes!(
                                "../assets/DejaVuSans.ttf"
                            ))
                            .into(),
                        );
                        fonts
                            .font_data
                            .insert("user-ui".into(), egui::FontData::from_owned(bytes).into());
                        fonts
                            .families
                            .entry(egui::FontFamily::Proportional)
                            .or_default()
                            .push("dejavu".into());
                        fonts
                            .families
                            .get_mut(&egui::FontFamily::Proportional)
                            .unwrap()
                            .insert(0, "user-ui".into());
                        ctx.set_fonts(fonts);
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Ease-out cubic for short UI transitions (notice slide/fade).
/// t in 0..1 -> 0..1, fast start, gentle settle; no overshoot.
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn apply_theme(ctx: &egui::Context) {
    // DejaVu Sans as fallback so symbols/accents in user-entered names
    // never render as tofu boxes with the default egui font.
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu".to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/DejaVuSans.ttf")).into(),
    );
    fonts.font_data.insert(
        "dejavu-bold".to_owned(),
        egui::FontData::from_static(include_bytes!("../assets/DejaVuSans-Bold.ttf")).into(),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        list.push("dejavu".to_owned());
        list.push("dejavu-bold".to_owned());
    }
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = egui::Color32::from_rgb(10, 13, 20);
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    style.visuals.widgets.inactive.bg_fill = PANEL2;
    style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(38, 47, 66);
    style.visuals.widgets.active.bg_fill = SELECT_TINT;
    style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    style.visuals.selection.bg_fill = SELECT_TINT;
    style.visuals.selection.stroke = egui::Stroke::new(1.0, BLUE_TEXT);
    style.visuals.warn_fg_color = AMBER;
    style.visuals.error_fg_color = egui::Color32::from_rgb(248, 113, 113);
    style.visuals.hyperlink_color = BLUE_TEXT;
    style.visuals.window_stroke = egui::Stroke::new(1.0, BORDER);
    style.visuals.window_corner_radius = egui::CornerRadius::same(8);
    style.visuals.menu_corner_radius = egui::CornerRadius::same(6);
    style.visuals.window_shadow = egui::Shadow::NONE;
    style.visuals.popup_shadow = egui::Shadow::NONE;
    for w in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(5);
        w.bg_stroke = egui::Stroke::new(1.0, BORDER);
    }
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
    style.visuals.slider_trailing_fill = true;
    // One type scale everywhere: 16 / 12.5 / 12.5 / 11.
    use egui::{FontFamily, FontId, TextStyle};
    style.text_styles = [
        (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(11.5, FontFamily::Monospace)),
    ]
    .into();
    // Compact density (reference-like): tight but readable on low-spec
    // 1366x768 laptops; control height stays >= 20px for click targets.
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.window_margin = egui::Margin::same(8);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.indent = 16.0;
    style.spacing.icon_spacing = 3.0;
    // Subtle modern motion: egui hover/press/selection transitions.
    // Short and purposeful; no continuous repaint (adaptive repaint
    // in update() stays in charge on low-spec laptops).
    style.animation_time = 0.12;
    ctx.set_style_of(egui::Theme::Dark, style);
    ctx.set_theme(egui::Theme::Dark);
}

/// Headless integration modes used by the audit tests (same engine as UI).
fn cli_modes(args: &[String]) -> Option<i32> {
    if let Some(pos) = args.iter().position(|a| a == "--render-cohost") {
        // Render the full-screen wireframe host stage to a PNG
        // (portrait 720x1280) for visual proof without a window.
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "cohost.png".into());
        let color = args
            .iter()
            .find_map(|a| a.strip_prefix("--color="))
            .unwrap_or("orange")
            .to_string();
        let offline = args.iter().any(|a| a == "--offline");
        let persona = args
            .iter()
            .find_map(|a| a.strip_prefix("--persona="))
            .unwrap_or("adi-ai")
            .to_string();
        cohost::set_hud(cohost::HudState {
            enabled: true,
            persona: persona.clone(),
            name: if persona == "guru" { "Pak Guru AI".into() } else { "Adi AI".into() },
            caption: if offline { String::new() } else { "Halo Rina! Host lagi jalanin LIVE-nya, aku nemenin ngobrol di sini.".into() },
            viewer: "Rina".into(),
            question_user: "Rina".into(),
            question_text: "halo bang, lagi main apa?".into(),
            color,
            style: "head".into(),
            speaking_until: if offline { None } else { Some(Instant::now() + Duration::from_secs(30)) },
            speak_started: if offline { None } else { Some(Instant::now()) },
            speak_dur: Duration::from_secs(30),
            reader_live: !offline,
            read_text: if offline { String::new() } else { "halo bang, lagi main apa?".into() },
            read_frac: 0.9,
            gift_effect: if offline { String::new() } else { "heart".into() },
            gift_until: if offline { None } else { Some(Instant::now() + Duration::from_secs(30)) },
            gift_goal_current: if offline { 0 } else { 175 },
            gift_goal_target: 1000,
            ..Default::default()
        });
        let mut scene = model::Scene { name: "host".into(), sources: vec![] };
        let mut src = Source::new(1, SourceKind::AiCohost, 1);
        src.x = 0.0;
        src.y = 0.0;
        src.w = 1.0;
        src.h = 1.0;
        scene.sources.push(src);
        let mut images = compose::ImageCache::new();
        // --head-frame=<png>: composite over a real browser frame of
        // Ximena's own head page so screenshots show the true stage,
        // never the native fallback mesh.
        let mut capture_frames = std::collections::HashMap::new();
        if let Some(p) = args.iter().find_map(|a| a.strip_prefix("--head-frame=")) {
            match image::open(p) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    capture_frames.insert(1u64, std::sync::Arc::new(compose::Frame {
                        width: w, height: h, rgba: rgba.into_raw(),
                    }));
                }
                Err(e) => {
                    eprintln!("head-frame load failed: {e}");
                    return Some(1);
                }
            }
        }
        let n = 60;
        let t0 = Instant::now();
        let mut frame = compose::render_scene(&scene, 720, 1280, &capture_frames, &mut images, 6);
        for _ in 1..n {
            frame = compose::render_scene(&scene, 720, 1280, &capture_frames, &mut images, 6);
        }
        let secs = t0.elapsed().as_secs_f64();
        println!(
            "bench cohost head 720x1280: {n} frames in {secs:.2}s = {:.1} fps compose, {:.2} ms/frame",
            n as f64 / secs.max(0.001),
            secs * 1000.0 / n as f64
        );
        match image::save_buffer(&path, &frame.rgba, 720, 1280, image::ColorType::Rgba8) {
            Ok(()) => {
                println!("wrote {path}");
                return Some(0);
            }
            Err(e) => {
                eprintln!("render-cohost failed: {e}");
                return Some(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--tts-test") {
        // --tts-test <ardi|gadis> <out.wav> <text...>
        let voice = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("ardi");
        let out = args.get(pos + 2).cloned().unwrap_or_else(|| "tts-test.wav".into());
        let text = args[pos + 3..].join(" ");
        let text = if text.trim().is_empty() {
            "Halo semuanya, selamat datang! Aku Adi AI, yang nemenin kalian LIVE hari ini.".to_string()
        } else { text };
        match extras::synthesize_edge_tts_wav(&text, voice) {
            Ok(wav) => {
                let secs = (wav.len().saturating_sub(44)) as f64 / (24000.0 * 2.0);
                match std::fs::write(&out, &wav) {
                    Ok(()) => println!("tts-test voice={voice} bytes={} dur~{secs:.1}s wrote {out}", wav.len()),
                    Err(e) => { eprintln!("tts-test write failed: {e}"); return Some(1); }
                }
                return Some(0);
            }
            Err(e) => { eprintln!("tts-test failed: {e}"); return Some(1); }
        }
    }
    if args.iter().any(|a| a == "--bench-preview") {
        // Honest preview-path measurement: compose one full-screen
        // 1280x720 capture source into the 640x360 preview and into
        // the 1280x720 output, exactly like the UI/engine do.
        let mut src_frame = compose::Frame::new(1280, 720);
        for (i, px) in src_frame.rgba.chunks_exact_mut(4).enumerate() {
            px[0] = (i % 251) as u8;
            px[1] = ((i / 1280) % 241) as u8;
            px[2] = 128;
            px[3] = 255;
        }
        let mut scene = model::Scene {
            name: "bench".into(),
            sources: vec![Source::new(1, SourceKind::WindowCapture, 0)],
        };
        scene.sources[0].x = 0.0;
        scene.sources[0].y = 0.0;
        scene.sources[0].w = 1.0;
        scene.sources[0].h = 1.0;
        let mut frames = std::collections::HashMap::new();
        frames.insert(1u64, Arc::new(src_frame));
        for (label, w, h) in [("preview 640x360", 640, 360), ("output 1280x720", 1280, 720)] {
            let mut images = compose::ImageCache::new();
            let n = 120;
            let t0 = Instant::now();
            let mut checksum = 0u64;
            for _ in 0..n {
                let f = compose::render_scene(&scene, w, h, &frames, &mut images, 6);
                checksum = checksum.wrapping_add(f.rgba[100] as u64);
            }
            let secs = t0.elapsed().as_secs_f64();
            println!(
                "bench {label}: {n} frames in {secs:.2}s = {:.1} fps compose, {:.2} ms/frame (checksum {checksum})",
                n as f64 / secs.max(0.001),
                secs * 1000.0 / n as f64
            );
        }
        println!("{}", memguard::describe(&memguard::snapshot()));
        return Some(0);
    }
    if args.iter().any(|a| a == "--bench-encode") {
        // Honest encode measurement: software OpenH264 path timing +
        // process RSS. Hardware MF timing is laptop-only (probe lists it).
        for preset in [
            OutputPreset::P720_30,
            OutputPreset::P720_60,
            OutputPreset::P1080_30,
            OutputPreset::P1080_60,
        ] {
            let (w, h) = preset.canvas_size(Orientation::Landscape);
            let mut enc = match encode::Encoders::new(
                w,
                h,
                preset.fps,
                preset.recommended_video_bitrate_kbps(),
                128,
            ) {
                Ok(e) => e,
                Err(e) => {
                    println!("bench {}: FAIL {e}", preset.short_label());
                    continue;
                }
            };
            let mut frame = compose::Frame::solid(w, h, [30, 60, 90, 255]);
            let frames = preset.fps * 2;
            let t0 = Instant::now();
            let mut bytes = 0usize;
            for i in 0..frames {
                // moving block so inter-frame coding does real work
                let x = ((i * 17) % (w - 80)) as usize;
                for y in 40..120usize {
                    for xx in x..x + 80 {
                        let idx = (y * w as usize + xx) * 4;
                        frame.rgba[idx] = 220;
                        frame.rgba[idx + 1] = 80;
                        frame.rgba[idx + 2] = 40;
                    }
                }
                match enc.encode_video(&frame, (i as u64) * 1000 / preset.fps as u64, i == 0) {
                    Ok(out) => bytes += out.iter().map(|o| o.avcc.len()).sum::<usize>(),
                    Err(e) => {
                        println!("bench {}: FAIL {e}", preset.short_label());
                        break;
                    }
                }
            }
            let secs = t0.elapsed().as_secs_f64();
            let snap = memguard::snapshot();
            println!(
                "bench {} {}x{}@{}: {} frames in {:.2}s = {:.1} fps encode, {} bytes, RSS {:.0} MB, realtime={}",
                preset.short_label(), w, h, preset.fps, frames, secs,
                frames as f64 / secs.max(0.001), bytes,
                snap.process_rss_bytes as f64 / 1048576.0,
                if frames as f64 / secs.max(0.001) >= preset.fps as f64 { "yes" } else { "no" }
            );
        }
        println!("{}", memguard::describe(&memguard::snapshot()));
        return Some(0);
    }
    if let Some(pos) = args.iter().position(|a| a == "--probe") {
        let _ = pos;
        let probe = probe::run();
        for (k, v) in probe.lines {
            println!("{k}: {v}");
        }
        return Some(0);
    }
    if args.iter().any(|a| a == "--self-test") {
        let profile = load_profile();
        let facts = diagnostics::AppFacts {
            signed_in: platform::load_session().is_some(),
            ..Default::default()
        };
        let checks = diagnostics::run_hardware(facts, &profile.record_dir);
        print!("{}", diagnostics::report_text(&checks, &[]));
        let fails = checks
            .iter()
            .filter(|c| c.status == diagnostics::Status::Fail)
            .count();
        return Some(if fails == 0 { 0 } else { 1 });
    }
    if let Some(pos) = args.iter().position(|a| a == "--browser-audio-test") {
        let url = args.get(pos + 1).cloned().unwrap_or_default();
        let audio_state = audio::new_shared();
        let mut providers = Providers::new();
        providers.set_audio(audio_state.clone());
        providers.sync_cfg(&[(
            7,
            capture::ProviderConfig {
                kind: SourceKind::Browser,
                media_path: url,
                ..Default::default()
            },
        )]);
        std::thread::sleep(Duration::from_secs(8));
        let packets = browser::BROWSER_AUDIO_PACKETS.load(std::sync::atomic::Ordering::SeqCst);
        let peak = audio_state.lock().unwrap().browser.peak;
        let err = providers
            .state(7)
            .and_then(|st| st.lock().unwrap().error.clone());
        println!("browser-audio packets={packets} peak={peak:.3} error={err:?}");
        providers.stop_all();
        return Some(if packets > 0 && peak > 0.01 { 0 } else { 1 });
    }
    if let Some(pos) = args.iter().position(|a| a == "--capture-test") {
        let out = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| "capture.png".into());
        let mut providers = Providers::new();
        providers.sync(&[(1, SourceKind::DisplayCapture, "0".into())]);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(frame) = providers.frames().get(&1) {
                let img = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone());
                match img {
                    Some(img) => {
                        let nonblank = frame.rgba.iter().step_by(997).any(|b| *b > 12);
                        match img.save(&out) {
                            Ok(_) => {
                                println!(
                                    "capture ok {}x{} nonblank={} -> {}",
                                    frame.width, frame.height, nonblank, out
                                );
                                providers.stop_all();
                                return Some(if nonblank { 0 } else { 2 });
                            }
                            Err(e) => {
                                eprintln!("save failed: {e}");
                                return Some(1);
                            }
                        }
                    }
                    None => return Some(1),
                }
            }
            if Instant::now() > deadline {
                let err = providers
                    .state(1)
                    .and_then(|s| s.lock().unwrap().error.clone());
                eprintln!("capture timeout: {:?}", err);
                providers.stop_all();
                return Some(1);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    if let Some(pos) = args.iter().position(|a| a == "--media-test") {
        // --media-test <file.mp4> <out.png>: play media source, capture frame+audio
        let file = args.get(pos + 1).cloned().unwrap_or_default();
        let out = args
            .get(pos + 2)
            .cloned()
            .unwrap_or_else(|| "media.png".into());
        if let Ok(f) = media::Mp4File::open(&file) {
            eprintln!(
                "media tracks video={:?} audio_samples={:?} asc={:?}",
                f.video.as_ref().map(|t| t.samples.len()),
                f.audio.as_ref().map(|t| t.samples.len()),
                f.audio.as_ref().map(|t| t.asc.clone())
            );
        }
        let audio_state = audio::new_shared();
        let mut providers = Providers::new();
        providers.set_audio(audio_state.clone());
        providers.sync_cfg(&[(
            7,
            capture::ProviderConfig {
                kind: SourceKind::Media,
                media_path: file,
                media_playing: true,
                media_loop: true,
                media_volume: 1.0,
                ..Default::default()
            },
        )]);
        std::thread::sleep(Duration::from_millis(2500));
        let frame = providers.frames().get(&7).cloned();
        let (pos_s, dur_s, err) = providers
            .state(7)
            .map(|st| {
                let st = st.lock().unwrap();
                (st.position, st.duration, st.error.clone())
            })
            .unwrap_or((0.0, 0.0, None));
        let audio_peak = audio_state.lock().unwrap().media.peak;
        let audio_ring = audio_state.lock().unwrap().media.ring.len();
        // seek test
        if let Some(ctl) = providers.media_control(7) {
            ctl.lock().unwrap().seek_to = Some(0.5);
        }
        std::thread::sleep(Duration::from_millis(600));
        let pos_after_seek = providers
            .state(7)
            .map(|st| st.lock().unwrap().position)
            .unwrap_or(0.0);
        providers.stop_all();
        match frame {
            Some(frame) => {
                let nonblank = frame.rgba.iter().step_by(997).any(|b| *b > 12);
                if let Some(img) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba.clone())
                {
                    let _ = img.save(&out);
                }
                println!(
                    "media ok {}x{} nonblank={} position={:.2} duration={:.2} audio_peak={:.3} audio_ring={} seek_position={:.2} error={:?} -> {}",
                    frame.width, frame.height, nonblank, pos_s, dur_s, audio_peak, audio_ring,
                    pos_after_seek, err, out
                );
                return Some(if nonblank && dur_s > 0.0 { 0 } else { 2 });
            }
            None => {
                eprintln!("media timeout error={err:?}");
                return Some(1);
            }
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--ingest-test") {
        // --ingest-test <port>: publish RTMP into Mobile Cast ingest, verify frame+audio
        let port: u16 = args
            .get(pos + 1)
            .and_then(|v| v.parse().ok())
            .unwrap_or(11935);
        let audio_state = audio::new_shared();
        let mut providers = Providers::new();
        providers.set_audio(audio_state.clone());
        providers.sync_cfg(&[(
            9,
            capture::ProviderConfig {
                kind: SourceKind::MobileCast,
                device_id: port.to_string(),
                media_volume: 1.0,
                ..Default::default()
            },
        )]);
        std::thread::sleep(Duration::from_millis(500));
        let url = format!("rtmp://127.0.0.1:{port}/live");
        let parsed = match rtmp::parse_url(&url, "cast") {
            Ok(p) => p,
            Err(e) => {
                eprintln!("ingest url failed: {e}");
                return Some(1);
            }
        };
        let mut client = match rtmp::RtmpClient::connect(&parsed) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ingest publish connect failed: {e}");
                providers.stop_all();
                return Some(1);
            }
        };
        let mut enc = match encode::Encoders::new(640, 360, 30, 1200, 128) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("encoder failed: {e}");
                return Some(1);
            }
        };
        let mut headers_sent = false;
        for i in 0..90u64 {
            let mut frame = compose::Frame::solid(640, 360, [30, 120, 220, 255]);
            // moving white box so frames differ
            let bx = ((i * 6) % 560) as usize;
            for y in 150..210usize {
                for x in bx..bx + 60 {
                    let idx = (y * 640 + x) * 4;
                    frame.rgba[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
            if let Ok(list) = enc.encode_video(&frame, i * 33, i % 60 == 0) {
                for ev in list {
                    if !headers_sent {
                        let _ = client.send_avc_header(&ev.sps, &ev.pps);
                        let _ = client.send_aac_header(enc.asc());
                        headers_sent = true;
                    }
                    let _ = client.send_video(&ev.avcc, ev.pts_ms as u32, ev.keyframe);
                }
            }
            let pcm: Vec<f32> = (0..1600)
                .flat_map(|n| {
                    let v = ((n as f32 + i as f32 * 1600.0) * 0.05).sin() * 0.4;
                    [v, v]
                })
                .collect();
            if let Ok(aus) = enc.encode_audio(&pcm) {
                for au in aus {
                    let _ = client.send_audio(&au, (i * 33) as u32);
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }
        std::thread::sleep(Duration::from_millis(800));
        let frame = providers.frames().get(&9).cloned();
        let audio_peak = audio_state.lock().unwrap().media.peak;
        let err = providers
            .state(9)
            .and_then(|st| st.lock().unwrap().error.clone());
        drop(client);
        providers.stop_all();
        match frame {
            Some(frame) => {
                let nonblank = frame.rgba.iter().step_by(997).any(|b| *b > 12);
                println!(
                    "ingest ok {}x{} nonblank={} audio_peak={:.3} error={:?}",
                    frame.width, frame.height, nonblank, audio_peak, err
                );
                return Some(if nonblank { 0 } else { 2 });
            }
            None => {
                eprintln!("ingest timeout error={err:?}");
                return Some(1);
            }
        }
    }
    let record = args.iter().position(|a| a == "--record-test");
    let stream = args.iter().position(|a| a == "--stream-test");
    if record.is_none() && stream.is_none() {
        return None;
    }
    let secs: u64 = args
        .iter()
        .position(|a| a == "--seconds")
        .and_then(|p| args.get(p + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let mut profile = demo_profile();
    if args.iter().any(|a| a == "--dual") {
        profile.dual_output = true;
    }
    if args.iter().any(|a| a == "--multitrack") {
        profile.multitrack = true;
    }
    if args.iter().any(|a| a == "--replay") {
        profile.replay_secs = 30;
    }
    if let Some(preset) = args
        .iter()
        .position(|a| a == "--preset")
        .and_then(|p| args.get(p + 1))
        .and_then(|v| OutputPreset::parse(v))
    {
        profile.set_output_preset(preset);
        println!("preset {}", preset.short_label());
    }
    // animated text so frames change
    let providers = Providers::new();
    let audio_state = audio::new_shared();
    let audio_capture = audio::AudioCapture::start(
        audio_state.clone(),
        &profile.mic_device,
        &profile.desktop_device,
    );
    let engine = Engine::start(profile.clone(), audio_state.clone(), providers.registry());
    if let Some(pos) = record {
        let path = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| "test.mp4".into());
        engine.send(EngineCmd::StartRecord(PathBuf::from(path)));
    }
    if let Some(pos) = stream {
        let url = args.get(pos + 1).cloned().unwrap_or_default();
        let key = args.get(pos + 2).cloned().unwrap_or_default();
        let youtube = args
            .iter()
            .position(|a| a == "--youtube")
            .and_then(|p| Some((args.get(p + 1)?.clone(), args.get(p + 2)?.clone())));
        engine.send(EngineCmd::StartStream { url, key, youtube });
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        // update clock text each 250ms
        for scene in profile.scenes.iter_mut() {
            for src in scene.sources.iter_mut() {
                if src.kind == SourceKind::Text {
                    src.text = format!("AdiStudio test {:.1}s", start.elapsed().as_secs_f32());
                }
            }
        }
        {
            let mut cfg = engine.config.lock().unwrap();
            let old = cfg.clone();
            *cfg = std::sync::Arc::new(engine::EngineConfig {
                profile: profile.clone(),
                program_scene: old.program_scene,
                pause_live: old.pause_live,
                alert_text: old.alert_text.clone(),
            });
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let stats = engine.stats.lock().unwrap().clone();
    println!(
        "encoded={} dropped={} streaming={} recording={} bitrate={} error={:?}",
        stats.encoded_frames,
        stats.dropped_frames,
        stats.streaming,
        stats.recording,
        stats.stream_bitrate_kbps,
        stats.last_error
    );
    for ev in &stats.events {
        println!("event: {ev}");
    }
    if args.iter().any(|a| a == "--replay") {
        if let Some(pos) = args.iter().position(|a| a == "--replay-path") {
            if let Some(path) = args.get(pos + 1) {
                engine.send(EngineCmd::SaveReplay {
                    secs: 3,
                    path: PathBuf::from(path),
                });
                std::thread::sleep(Duration::from_millis(600));
                let stats = engine.stats.lock().unwrap().clone();
                println!(
                    "replay_buffered={:.1}s error={:?}",
                    stats.replay_buffered_secs, stats.last_error
                );
                for ev in &stats.events {
                    println!("event: {ev}");
                }
            }
        }
    }
    engine.shutdown();
    audio_capture.stop();
    Some(if stats.encoded_frames > 0 { 0 } else { 1 })
}

/// TikTok push keys carry expire=<unix>; a key past (or within a
/// minute of) expiry publishes nowhere.
fn stream_key_expired(key: &str) -> bool {
    let Some(pos) = key.find("expire=") else { return false };
    let digits: String = key[pos + 7..].chars().take_while(|c| c.is_ascii_digit()).collect();
    let Ok(expire) = digits.parse::<u64>() else { return false };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    expire <= now + 60
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli_modes(&args) {
        std::process::exit(code);
    }
    let demo = args.iter().any(|a| a.starts_with("--demo"));
    let demo_signin = args.iter().any(|a| a == "--demo-signin");
    let demo_cohost = args.iter().any(|a| a == "--demo-cohost");
    let demo_hub = args.iter().any(|a| a == "--demo-hub");
    let demo_camera = args.iter().any(|a| a == "--demo-camera");
    let demo_phone = args.iter().any(|a| a == "--demo-phone");
    let demo_iphone = args.iter().any(|a| a == "--demo-iphone");
    let demo_livefeed = args.iter().any(|a| a == "--demo-livefeed");
    let demo_detached = args.iter().any(|a| a == "--demo-detached");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1024.0, 640.0])
            .with_title("AdiStudio"),
        ..Default::default()
    };
    eframe::run_native(
        "AdiStudio",
        options,
        Box::new(move |cc| {
            apply_theme(&cc.egui_ctx);
            let mut app = AdiStudio::new(demo);
            app.show_signin = demo_signin;
            app.show_cohost = demo_cohost;
            if demo_cohost {
                // Portrait full-screen host stage with a sample
                // question/caption/chat so screenshots prove layout.
                app.profile.orientation = Orientation::Portrait;
                app.cohost_set_enabled(true);
                let ev = cohost::Event::new("Rina", "halo bang, lagi main apa?", cohost::Priority::Comment);
                app.cohost_speak(
                    &ev,
                    "Halo Rina! Host lagi jalanin LIVE-nya, aku nemenin ngobrol di sini.".into(),
                );
            }
            app.show_extension_hub = demo_hub;
            app.show_camera_devices = demo_camera;
            if demo_phone {
                app.phone_popup = Some(extras::CastKind::IphoneAirPlay);
            }
            if demo_iphone {
                app.phone_popup = Some(extras::CastKind::IphoneUsb);
            }
            app.show_live_feed_settings = demo_livefeed;
            app.detached_preview = demo_detached;
            if demo_detached { app.notice = Some("Profile saved.".into()); }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod animation_tests {
    use super::ease_out;

    #[test]
    #[ignore = "needs a real clipboard (run under Xvfb/Windows)"]
    fn clipboard_roundtrip_for_paste() {
        let mut cb = arboard::Clipboard::new().expect("clipboard");
        cb.set_text("AIza-test-paste-1234567890").expect("set");
        assert_eq!(cb.get_text().expect("get"), "AIza-test-paste-1234567890");
    }

    #[test]
    fn ease_out_bounds_and_monotonic() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(-1.0), 0.0);
        assert_eq!(ease_out(2.0), 1.0);
        let mut prev = 0.0;
        for i in 0..=10 {
            let v = ease_out(i as f32 / 10.0);
            assert!(v >= prev && v <= 1.0);
            prev = v;
        }
        // Fast start: halfway through time is most of the way there.
        assert!(ease_out(0.5) > 0.8);
    }
}
