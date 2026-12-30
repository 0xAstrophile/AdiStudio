//! Bottom-dock panels (audio mixer / transitions / controls) and
//! the off-UI-thread preview compositor, extracted from main.rs
//! (1.0.54). Same crate, same `AdiStudio` state: this is a file
//! split, not a behaviour change, except the preview worker and
//! the short audio-error "Fix" action noted inline.

use super::*;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

// ----------------------------------------------------------------
// Preview worker (1.0.54)
//
// Preview compose used to run on the UI thread inside
// `render_texture`, so every drag/click waited for a full scene
// compose + texture upload, and while LIVE the scene was composed
// a second time next to the engine's own output compose. Now one
// dedicated worker thread owns the `ImageCache` and composes
// preview/program/detached frames; the UI thread only uploads the
// finished `Frame` as a texture. Requests are latest-only per
// slot: jobs still queued when a newer request for the same slot
// arrives are dropped, never composed (dragging therefore never
// builds a backlog of stale positions).
//
// LIMIT (honest): the engine does not expose its last composed
// output frame to main.rs, so while LIVE the preview cannot yet
// reuse the engine frame directly. What main.rs does instead:
// slots showing the same scene+orientation share one texture (no
// second compose), the primary preview is throttled to ~30 fps
// (adaptive down), and a distinct secondary slot (studio-mode
// program / double-layout other orientation / detached) is eased
// further. Reusing the engine frame needs an engine-side shared
// frame slot, which is outside this slice.

pub(crate) struct PreviewJob {
    pub slot: u8,
    pub seq: u64,
    pub key: u64,
    pub scene: model::Scene,
    /// Full scene list, only when a NestedScene source needs it.
    pub all_scenes: Vec<model::Scene>,
    pub width: u32,
    pub height: u32,
    pub frames: HashMap<u64, Arc<compose::Frame>>,
    pub chatbox_message_limit: u32,
}

pub(crate) struct PreviewResult {
    pub slot: u8,
    pub seq: u64,
    pub key: u64,
    pub frame: compose::Frame,
    pub compose_ms: f32,
}

enum PreviewMsg {
    Job(Box<PreviewJob>),
    /// Drop a cached image (path changed on disk / re-picked).
    InvalidateImage(String),
}

pub(crate) struct PreviewWorker {
    tx: mpsc::Sender<PreviewMsg>,
    pub rx: mpsc::Receiver<PreviewResult>,
    wake: Arc<Mutex<Option<egui::Context>>>,
}

impl PreviewWorker {
    pub(crate) fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<PreviewMsg>();
        let (result_tx, result_rx) = mpsc::channel::<PreviewResult>();
        let wake: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
        let wake_thread = wake.clone();
        let _ = std::thread::Builder::new()
            .name("adistudio-preview".into())
            .spawn(move || {
                // The ImageCache lives here, on the worker, so image
                // decode/cache never touches the UI thread either.
                let mut images = compose::ImageCache::new();
                while let Ok(first) = rx.recv() {
                    // Latest-only per slot: drain everything queued
                    // and keep just the newest job per slot.
                    let mut latest: HashMap<u8, PreviewJob> = HashMap::new();
                    let handle =
                        |msg: PreviewMsg,
                         images: &mut compose::ImageCache,
                         latest: &mut HashMap<u8, PreviewJob>| {
                            match msg {
                                PreviewMsg::Job(job) => {
                                    latest.insert(job.slot, *job);
                                }
                                PreviewMsg::InvalidateImage(path) => images.invalidate(&path),
                            }
                        };
                    handle(first, &mut images, &mut latest);
                    while let Ok(msg) = rx.try_recv() {
                        handle(msg, &mut images, &mut latest);
                    }
                    let mut slots: Vec<u8> = latest.keys().copied().collect();
                    slots.sort_unstable();
                    for slot in slots {
                        let Some(job) = latest.remove(&slot) else {
                            continue;
                        };
                        let t0 = Instant::now();
                        let frame = if job.all_scenes.is_empty() {
                            compose::render_scene(
                                &job.scene,
                                job.width,
                                job.height,
                                &job.frames,
                                &mut images,
                                job.chatbox_message_limit,
                            )
                        } else {
                            compose::render_scene_in(
                                &job.scene,
                                &job.all_scenes,
                                job.width,
                                job.height,
                                &job.frames,
                                &mut images,
                                job.chatbox_message_limit,
                            )
                        };
                        let compose_ms = t0.elapsed().as_secs_f32() * 1000.0;
                        if result_tx
                            .send(PreviewResult {
                                slot: job.slot,
                                seq: job.seq,
                                key: job.key,
                                frame,
                                compose_ms,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    // Wake the UI so the finished frame uploads now,
                    // not at the next scheduled repaint.
                    if let Ok(guard) = wake_thread.lock() {
                        if let Some(ctx) = guard.as_ref() {
                            ctx.request_repaint();
                        }
                    }
                }
            });
        Self {
            tx,
            rx: result_rx,
            wake,
        }
    }

    /// Hand the worker the egui context once (first UI frame) so it
    /// can request a repaint when a compose finishes.
    pub(crate) fn set_wake_context(&self, ctx: &egui::Context) {
        if let Ok(mut guard) = self.wake.lock() {
            if guard.is_none() {
                *guard = Some(ctx.clone());
            }
        }
    }

    pub(crate) fn request(&self, job: PreviewJob) {
        let _ = self.tx.send(PreviewMsg::Job(Box::new(job)));
    }

    pub(crate) fn invalidate_image(&self, path: &str) {
        let _ = self.tx.send(PreviewMsg::InvalidateImage(path.to_owned()));
    }
}

/// Preview texture long side (1.0.54): sharp by default (720,
/// panel-sized up to that cap, never the old 320-360), stepping
/// down only when measured compose time, Memory Guard, or the
/// engine perf governor say the laptop is saturated. Quantised to
/// 32 px steps so window-resize drags do not churn the cache key
/// every pixel.
pub(crate) fn preview_long_side(
    panel_long_px: f32,
    compose_ms: f32,
    guard_scale: f32,
    live: bool,
    perf_level: u8,
) -> f32 {
    let mut cap: f32 = if live { 640.0 } else { 720.0 };
    if compose_ms > 40.0 {
        cap = cap.min(360.0);
    } else if compose_ms > 26.0 {
        cap = cap.min(480.0);
    } else if compose_ms > 18.0 {
        cap = cap.min(576.0);
    }
    match perf_level {
        0 => {}
        1 => cap = cap.min(576.0),
        2 => cap = cap.min(480.0),
        _ => cap = cap.min(360.0),
    }
    // Panel-sized, but with a 640 floor (when the cap allows) so a
    // portrait canvas in a short panel still gets a sharp texture
    // with zoom headroom instead of the old 320-360 blur.
    let want = panel_long_px.clamp(640.0, 720.0);
    let long = want.min(cap) * guard_scale.clamp(0.25, 1.0);
    ((long / 32.0).round() * 32.0).clamp(160.0, 720.0)
}

/// Minimum interval between preview texture updates (1.0.54):
/// ~30 fps target, adaptive down when compose is slow, Memory
/// Guard is tight, the perf governor is shedding, or this is a
/// distinct secondary slot while LIVE (the engine is already
/// composing the real output; the monitor eases first).
pub(crate) fn preview_interval_ms(
    compose_ms: f32,
    guard_cap_ms: u64,
    perf_level: u8,
    live_secondary: bool,
) -> u64 {
    let mut ms: u64 = 33;
    if compose_ms > 40.0 {
        ms = ms.max(100);
    } else if compose_ms > 26.0 {
        ms = ms.max(66);
    } else if compose_ms > 18.0 {
        ms = ms.max(50);
    }
    match perf_level {
        0 => {}
        1 => ms = ms.max(66),
        2 => ms = ms.max(100),
        _ => ms = ms.max(200),
    }
    if live_secondary {
        ms = ms.max(100);
    }
    ms.max(guard_cap_ms)
}

/// Hash EVERY visual field of a source (1.0.54). The old cache key
/// only had id/visible/x/y/w/h/text, so changing colour, opacity,
/// crop, flip, filters, chroma, LUT, border, beauty, font size or
/// path left a stale preview until something else moved. Recursive
/// for group children.
pub(crate) fn hash_source_visual(src: &Source, hasher: &mut impl std::hash::Hasher, depth: usize) {
    use std::hash::Hash;
    if depth > 8 {
        return;
    }
    let f = |v: f32, hasher: &mut dyn std::hash::Hasher| hasher.write_u32(v.to_bits());
    src.id.hash(hasher);
    src.name.hash(hasher);
    std::mem::discriminant(&src.kind).hash(hasher);
    f(src.x, hasher);
    f(src.y, hasher);
    f(src.w, hasher);
    f(src.h, hasher);
    src.visible.hash(hasher);
    src.locked.hash(hasher);
    f(src.opacity, hasher);
    src.color.hash(hasher);
    src.text.hash(hasher);
    f(src.font_size, hasher);
    src.text_color.hash(hasher);
    src.image_path.hash(hasher);
    src.device_id.hash(hasher);
    src.device_name.hash(hasher);
    src.flip_h.hash(hasher);
    src.flip_v.hash(hasher);
    f(src.crop_l, hasher);
    f(src.crop_t, hasher);
    f(src.crop_r, hasher);
    f(src.crop_b, hasher);
    f(src.brightness, hasher);
    f(src.contrast, hasher);
    f(src.saturation, hasher);
    src.media_path.hash(hasher);
    src.media_loop.hash(hasher);
    src.media_playing.hash(hasher);
    f(src.media_volume, hasher);
    src.scene_ref.hash(hasher);
    src.chroma_enabled.hash(hasher);
    src.chroma_color.hash(hasher);
    f(src.chroma_similarity, hasher);
    f(src.chroma_smoothness, hasher);
    src.lut_path.hash(hasher);
    f(src.lut_strength, hasher);
    f(src.sharpen, hasher);
    f(src.rounded_corners, hasher);
    f(src.border_width, hasher);
    src.border_color.hash(hasher);
    f(src.beauty_smooth, hasher);
    f(src.beauty_brighten, hasher);
    f(src.beauty_warmth, hasher);
    format!("{:?}", src.face_ar).hash(hasher);
    format!("{:?}", src.css_preset).hash(hasher);
    src.counter_label.hash(hasher);
    src.children.len().hash(hasher);
    for child in &src.children {
        hash_source_visual(child, hasher, depth + 1);
    }
}

/// True when any source (recursively) needs the full scene list.
pub(crate) fn scene_needs_all_scenes(sources: &[Source], depth: usize) -> bool {
    depth <= 8
        && sources.iter().any(|src| {
            src.kind == SourceKind::NestedScene || scene_needs_all_scenes(&src.children, depth + 1)
        })
}

/// Exponential moving average for compose/upload timings (ms).
pub(crate) fn ema_ms(old: f32, sample: f32) -> f32 {
    if old == 0.0 {
        sample
    } else {
        old * 0.8 + sample * 0.2
    }
}

impl AdiStudio {
    pub(crate) fn vu_meter(&self, ui: &mut egui::Ui, peak: f32, muted: bool) {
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

    pub(crate) fn mixer_channel(&mut self, ui: &mut egui::Ui, title: &str, is_mic: bool) {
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
                if ui
                    .small_button(self.tr2("Fix", "Perbaiki"))
                    .on_hover_text(self.tr2(
                        "Open Settings > Audio to pick the device / check permission",
                        "Buka Pengaturan > Audio untuk pilih device / cek izin",
                    ))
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
                        if is_mic {
                            "No mic signal yet."
                        } else {
                            "No desktop sound yet."
                        },
                        if is_mic {
                            "Mic belum ada sinyal."
                        } else {
                            "Suara komputer belum ada."
                        },
                    ))
                    .size(11.0)
                    .color(AMBER),
                );
                if ui
                    .small_button(self.tr2("Fix", "Perbaiki"))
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
            let btn = egui::Button::new(egui::RichText::new(label).size(11.0).color(if muted {
                egui::Color32::WHITE
            } else {
                TEXT
            }))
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

    pub(crate) fn dock_mixer(&mut self, ui: &mut egui::Ui) {
        dock_header(ui, self.tr("audio_mixer"));
        self.mixer_channel(ui, self.tr2("Desktop Audio", "Suara Komputer"), false);
        ui.add_space(4.0);
        self.mixer_channel(ui, self.tr2("Microphone", "Mikrofon"), true);
    }

    pub(crate) fn dock_transitions(&mut self, ui: &mut egui::Ui) {
        dock_header(ui, self.tr("scene_transitions"));
        egui::ComboBox::from_id_salt("transition")
            .selected_text(self.profile.transition.label())
            .show_ui(ui, |ui| {
                for t in TransitionKind::all() {
                    ui.selectable_value(&mut self.profile.transition, t, t.label());
                }
            });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(self.tr2("Duration", "Durasi"))
                .size(11.5)
                .color(DIM),
        );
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

    pub(crate) fn dock_controls(&mut self, ui: &mut egui::Ui, stats: &engine::EngineStats) {
        dock_header(ui, self.tr("controls"));
        let stream_label = if stats.stream_reconnecting {
            // Honest status, click still stops (streaming stays true).
            if stats.stream_stage.is_empty() {
                self.tr2(
                    "Reconnecting... (click to stop)",
                    "Menyambung ulang... (klik untuk berhenti)",
                )
                .into()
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
                    self.tr2(
                        "Not signed in - click to sign in",
                        "Belum login - klik untuk masuk",
                    )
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
            let btn =
                egui::Button::new(egui::RichText::new(pause_label).color(if self.pause_live {
                    ON_AMBER
                } else {
                    TEXT
                }))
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
            .fill(if self.studio_mode {
                SELECT_TINT
            } else {
                PANEL2
            });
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
                .add_sized(
                    [ui.available_width(), 22.0],
                    egui::Button::new(self.tr("settings")),
                )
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
                .add_sized(
                    [ui.available_width(), 22.0],
                    egui::Button::new(self.tr2("Boost (Promote)", "Boost (Promosi)")),
                )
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
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    fn key_of(src: &Source) -> u64 {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        hash_source_visual(src, &mut h, 0);
        h.finish()
    }

    #[test]
    fn visual_key_covers_every_visual_field() {
        let base = Source::new(7, SourceKind::Camera, 0);
        let base_key = key_of(&base);
        let mut variants: Vec<Source> = Vec::new();
        let mut v = base.clone();
        v.color = [1, 2, 3];
        variants.push(v);
        let mut v = base.clone();
        v.text_color = [9, 9, 9];
        variants.push(v);
        let mut v = base.clone();
        v.opacity = 0.5;
        variants.push(v);
        let mut v = base.clone();
        v.crop_l = 0.1;
        variants.push(v);
        let mut v = base.clone();
        v.crop_b = 0.2;
        variants.push(v);
        let mut v = base.clone();
        v.flip_h = true;
        variants.push(v);
        let mut v = base.clone();
        v.flip_v = true;
        variants.push(v);
        let mut v = base.clone();
        v.brightness = 0.3;
        variants.push(v);
        let mut v = base.clone();
        v.contrast = 1.4;
        variants.push(v);
        let mut v = base.clone();
        v.saturation = 0.2;
        variants.push(v);
        let mut v = base.clone();
        v.chroma_enabled = true;
        variants.push(v);
        let mut v = base.clone();
        v.chroma_similarity = 0.9;
        variants.push(v);
        let mut v = base.clone();
        v.lut_path = "x.cube".into();
        variants.push(v);
        let mut v = base.clone();
        v.lut_strength = 0.4;
        variants.push(v);
        let mut v = base.clone();
        v.sharpen = 1.0;
        variants.push(v);
        let mut v = base.clone();
        v.rounded_corners = 0.2;
        variants.push(v);
        let mut v = base.clone();
        v.border_width = 4.0;
        variants.push(v);
        let mut v = base.clone();
        v.border_color = [255, 0, 0];
        variants.push(v);
        let mut v = base.clone();
        v.beauty_smooth = 0.7;
        variants.push(v);
        let mut v = base.clone();
        v.beauty_warmth = 0.7;
        variants.push(v);
        let mut v = base.clone();
        v.font_size = 42.0;
        variants.push(v);
        let mut v = base.clone();
        v.image_path = "a.png".into();
        variants.push(v);
        let mut v = base.clone();
        v.media_path = "a.mp4".into();
        variants.push(v);
        let mut v = base.clone();
        v.device_id = "cam2".into();
        variants.push(v);
        let mut v = base.clone();
        v.scene_ref = "Other".into();
        variants.push(v);
        let mut v = base.clone();
        v.children = vec![Source::new(8, SourceKind::Color, 0)];
        variants.push(v);
        for (i, variant) in variants.iter().enumerate() {
            assert_ne!(key_of(variant), base_key, "variant {i} must change the key");
        }
        assert_eq!(key_of(&base.clone()), base_key, "same source, same key");
    }

    #[test]
    fn preview_size_sharp_default_adaptive_down() {
        // Default: 720 cap, panel-sized with 640 floor (not 320-360).
        assert_eq!(preview_long_side(900.0, 5.0, 1.0, false, 0), 720.0);
        assert_eq!(preview_long_side(400.0, 5.0, 1.0, false, 0), 640.0);
        // LIVE eases the cap, slow compose / governor step down.
        assert_eq!(preview_long_side(900.0, 5.0, 1.0, true, 0), 640.0);
        assert!(preview_long_side(900.0, 30.0, 1.0, false, 0) <= 480.0);
        assert!(preview_long_side(900.0, 60.0, 1.0, false, 0) <= 360.0);
        assert!(preview_long_side(900.0, 5.0, 1.0, false, 3) <= 360.0);
        assert!(preview_long_side(900.0, 5.0, 0.5, false, 0) <= 384.0);
    }

    #[test]
    fn preview_interval_30fps_adaptive() {
        assert_eq!(preview_interval_ms(5.0, 0, 0, false), 33);
        assert!(preview_interval_ms(30.0, 0, 0, false) >= 66);
        assert!(preview_interval_ms(60.0, 0, 0, false) >= 100);
        assert!(preview_interval_ms(5.0, 0, 0, true) >= 100);
        assert!(preview_interval_ms(5.0, 500, 0, false) >= 500);
    }

    #[test]
    fn worker_composes_off_thread_and_returns_frame() {
        let worker = PreviewWorker::spawn();
        let mut scene = model::Scene {
            name: "S".into(),
            sources: vec![],
        };
        let mut bg = Source::new(1, SourceKind::Color, 0);
        bg.color = [200, 30, 30];
        scene.sources.push(bg);
        worker.request(PreviewJob {
            slot: 0,
            seq: 1,
            key: 42,
            scene,
            all_scenes: Vec::new(),
            width: 64,
            height: 36,
            frames: HashMap::new(),
            chatbox_message_limit: 10,
        });
        let result = worker
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("worker must return a composed frame");
        assert_eq!((result.slot, result.seq, result.key), (0, 1, 42));
        assert_eq!((result.frame.width, result.frame.height), (64, 36));
        assert_eq!(result.frame.rgba.len(), 64 * 36 * 4);
    }
}
