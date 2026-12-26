//! Bilingual UI strings (English / Bahasa Indonesia), written for
//! AdiStudio. Every key must exist in both languages; the test below
//! enforces completeness so no dialog silently stays English-only.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Id,
}

impl Lang {
    pub fn from_id(id: bool) -> Self {
        if id {
            Lang::Id
        } else {
            Lang::En
        }
    }
}

/// (key, english, indonesian)
pub const STRINGS: &[(&str, &str, &str)] = &[
    ("file", "File", "Berkas"),
    ("edit", "Edit", "Sunting"),
    ("view", "View", "Tampilan"),
    ("docks", "Docks", "Panel"),
    ("scenes", "Scenes", "Scene"),
    ("sources", "Sources", "Sumber"),
    ("tools", "Tools", "Alat"),
    ("help", "Help", "Bantuan"),
    ("save_profile", "Save Profile", "Simpan Profil"),
    (
        "export_profile",
        "Export Profile Backup...",
        "Ekspor cadangan profil...",
    ),
    (
        "import_profile",
        "Import Profile Backup...",
        "Impor cadangan profil...",
    ),
    ("exit", "Exit", "Keluar"),
    ("add_scene", "Add Scene", "Tambah Scene"),
    ("duplicate_scene", "Duplicate Scene", "Duplikat Scene"),
    ("rename_scene", "Rename Scene...", "Ganti Nama Scene..."),
    ("delete_scene", "Delete Scene", "Hapus Scene"),
    ("add_source", "Add Source...", "Tambah Sumber..."),
    ("duplicate_source", "Duplicate Source", "Duplikat Sumber"),
    ("delete_source", "Delete Source", "Hapus Sumber"),
    ("studio_mode", "Studio Mode", "Mode Studio"),
    ("live_feed", "Live Feed", "Live Feed"),
    ("reset_zoom", "Reset Zoom", "Atur Ulang Zoom"),
    ("double_layout", "Double Layout", "Tata Letak Ganda"),
    ("soundboard", "Soundboard", "Soundboard"),
    (
        "self_test",
        "Self-Test / Diagnostics",
        "Tes Mandiri / Diagnostik",
    ),
    ("hardware_probe", "Hardware Probe", "Cek Perangkat Keras"),
    (
        "open_recordings",
        "Open Recordings Folder",
        "Buka Folder Rekaman",
    ),
    ("refresh_devices", "Refresh Devices", "Segarkan perangkat"),
    ("viewer_wishes", "Viewer Wishes", "Viewer Wishes"),
    ("goody_bag", "Goody Bag (Local)", "Goody Bag (Lokal)"),
    ("live_summary", "LIVE Summary", "Ringkasan LIVE"),
    ("tutorial", "Tutorial", "Tutorial"),
    (
        "extras",
        "Extras: Remote / Plugins / Cast / Guest",
        "Ekstra: Remote / Plugin / Cast / Tamu",
    ),
    ("save_replay", "Save Replay Clip", "Simpan Klip Replay"),
    (
        "welcome_lang_scale",
        "Welcome / Language / UI Scale",
        "Selamat Datang / Bahasa / Skala UI",
    ),
    ("shortcuts", "Keyboard Shortcuts", "Pintasan Keyboard"),
    ("about", "About AdiStudio", "Tentang AdiStudio"),
    ("ready", "Ready", "Siap"),
    ("offline", "Offline", "Offline"),
    ("settings", "Settings", "Pengaturan"),
    ("general", "General", "Umum"),
    ("stream", "Stream", "Siaran"),
    ("output", "Output", "Keluaran"),
    ("audio", "Audio", "Audio"),
    ("video", "Video", "Video"),
    ("adaptive", "Adaptive", "Adaptif"),
    ("hotkeys", "Hotkeys", "Pintasan"),
    ("updates", "Updates", "Pembaruan"),
    ("close", "Close", "Tutup"),
    ("welcome", "Welcome", "Selamat Datang"),
    ("language", "Language / Bahasa", "Bahasa / Language"),
    ("ui_scale", "UI Scale", "Skala UI"),
    ("audio_mixer", "Audio Mixer", "Mixer Audio"),
    ("scene_transitions", "Scene Transitions", "Transisi Scene"),
    ("controls", "Controls", "Kontrol"),
    ("start_streaming", "Start Streaming", "Mulai LIVE"),
    ("stop_streaming", "Stop Streaming", "Akhiri LIVE"),
    ("start_recording", "Start Recording", "Mulai rekaman"),
    ("stop_recording", "Stop Recording", "Stop rekaman"),
    ("pause_live", "Pause LIVE (local)", "Jeda LIVE (lokal)"),
    ("resume_live", "Resume LIVE", "Lanjutkan LIVE"),
    ("sign_in", "Sign In", "Masuk"),
    ("manage_broadcast", "Manage Broadcast", "Atur siaran"),
    ("properties", "Properties", "Properti"),
    ("filters", "Filters", "Filter"),
    ("check_updates", "Check for Updates", "Cek Pembaruan"),
    (
        "download_install_update",
        "Download & Install Update",
        "Unduh & Pasang Pembaruan",
    ),
    ("skip_version", "Skip this version", "Lewati versi ini"),
    ("memory_guard", "Memory Guard", "Penjaga Memori"),
    ("search_sources", "Search sources...", "Cari sumber..."),
    ("search_tutorial", "Search tutorial...", "Cari tutorial..."),
    ("profile_saved", "Profile saved.", "Profil tersimpan."),
    ("scale_to_window", "Scale to Window", "Sesuaikan ke Jendela"),
    ("actual_size", "Actual Size", "Ukuran Asli"),
    ("preview", "Preview", "Pratinjau"),
    ("program", "Program", "Program"),
    ("transition", "Transition", "Transisi"),
    ("mic", "Mic", "Mikrofon"),
    ("desktop", "Desktop", "Desktop"),
    ("target", "Target", "Target"),
    ("drops", "Drops", "Drop"),
    ("about_tab", "About", "Tentang"),
    ("live_widgets", "LIVE Widgets", "Widget LIVE"),
    ("extension_hub", "Extension Hub", "Extension Hub"),
    ("camera_devices", "Camera & Devices", "Kamera & Perangkat"),
    ("engine_updates", "Engine & Updates", "Engine dan pembaruan"),
    (
        "auto_scene",
        "Auto-Scene Switcher...",
        "Ganti scene otomatis...",
    ),
    (
        "remote_api",
        "Remote Control API...",
        "API kendali jarak jauh...",
    ),
    ("plugins_manager", "Plugins Manager...", "Kelola plugin..."),
    (
        "live_diagnostics",
        "LIVE Diagnostics...",
        "Diagnostik LIVE...",
    ),
];

/// Shown when a key is missing from `STRINGS`. A fixed placeholder
/// keeps the gap visible in the UI (never a silent empty label)
/// without leaking memory: the old fallback `Box::leak`ed a fresh
/// copy of the key on every call, so a typo'd key in a per-frame UI
/// path leaked unboundedly for the life of the process.
pub const MISSING_EN: &str = "[missing text]";
pub const MISSING_ID: &str = "[teks hilang]";

pub fn has_key(key: &str) -> bool {
    STRINGS.iter().any(|(k, _, _)| *k == key)
}

pub fn t(lang: Lang, key: &str) -> &'static str {
    for (k, en, id) in STRINGS {
        if *k == key {
            return match lang {
                Lang::En => en,
                Lang::Id => id,
            };
        }
    }
    match lang {
        Lang::En => MISSING_EN,
        Lang::Id => MISSING_ID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_key_bilingual_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for (k, en, id) in STRINGS {
            assert!(seen.insert(*k), "duplicate key {k}");
            assert!(!en.trim().is_empty(), "empty EN for {k}");
            assert!(!id.trim().is_empty(), "empty ID for {k}");
            assert_eq!(t(Lang::En, k), *en);
            assert_eq!(t(Lang::Id, k), *id);
        }
        assert!(STRINGS.len() >= 70);
    }
    #[test]
    fn core_labels_actually_translated() {
        for k in [
            "file",
            "settings",
            "updates",
            "close",
            "start_streaming",
            "memory_guard",
        ] {
            assert_ne!(t(Lang::En, k), t(Lang::Id, k), "{k} not translated");
        }
    }

    #[test]
    fn unknown_key_static_fallback_no_leak() {
        assert_eq!(t(Lang::En, "no_such_key_xyz"), MISSING_EN);
        assert_eq!(t(Lang::Id, "no_such_key_xyz"), MISSING_ID);
        assert!(!has_key("no_such_key_xyz"));
        assert!(has_key("settings"));
        // Same static allocation on every call: proof nothing is
        // allocated (and leaked) per lookup.
        assert!(std::ptr::eq(
            t(Lang::En, "another_missing_key"),
            t(Lang::En, "no_such_key_xyz")
        ));
        // Known keys unaffected.
        assert_eq!(t(Lang::En, "settings"), "Settings");
    }

    #[test]
    fn exactness_108_structure() {
        // Source-structure regression guards for the 1.0.8 exactness
        // phase: 6-menu bar, detached Studio Preview, floating host
        // notices, bilingual dialog bodies via tr2.
        let main = include_str!("main.rs");
        for key in ["file", "edit", "view", "docks", "tools", "help"] {
            assert!(
                main.contains(&format!("ui.menu_button(self.tr(\"{key}\"),")),
                "top menu {key} missing"
            );
        }
        // Scenes/Sources must be submenus (deeper indent), not top menus.
        assert!(!main.contains("\n                        ui.menu_button(self.tr(\"scenes\"),"));
        assert!(!main.contains("\n                        ui.menu_button(self.tr(\"sources\"),"));
        assert!(main.contains("detached-studio-preview"));
        assert!(main.contains("ViewportCommand::Fullscreen"));
        assert!(main.contains("host-notice"));
        assert!(main.matches("self.tr2(").count() >= 80, "dialog bodies bilingual");
    }
}
