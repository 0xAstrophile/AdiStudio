//! "Login Otomatis dari Browser": import the user's OWN TikTok
//! session from their OWN browser profile on this PC, only after an
//! explicit click/consent in the UI. Everything stays local: cookies
//! are read from the profile, verified against TikTok itself, then
//! stored in AdiStudio's DPAPI-protected session file. Cookie values
//! are never logged and never sent anywhere except TikTok.
//!
//! Chromium (Edge/Chrome/Brave): `Local State` holds a DPAPI-wrapped
//! AES key; cookie values are AES-256-GCM with a `v10` prefix.
//! Newer Chrome "app-bound" `v20` values cannot be read this way and
//! are reported honestly. Firefox stores cookies in plaintext
//! `cookies.sqlite`.

use crate::platform::{unprotect_bytes, Session};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct BrowserProfile {
    pub browser: &'static str,
    pub profile_name: String,
    /// Chromium: folder containing `Local State` (parent of profiles).
    /// Firefox: profile folder itself.
    pub root: PathBuf,
    /// Chromium: profile folder containing `Network/Cookies`.
    pub profile_dir: PathBuf,
    pub firefox: bool,
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).map(PathBuf::from)
}

/// Candidate browser roots. `ADISTUDIO_BROWSER_ROOTS` (path-list
/// separated) overrides for tests: entries named `chromium:<dir>` or
/// `firefox:<dir>`.
pub fn detect_profiles() -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    if let Ok(over) = std::env::var("ADISTUDIO_BROWSER_ROOTS") {
        for entry in std::env::split_paths(&over) {
            let s = entry.to_string_lossy().to_string();
            if let Some(dir) = s.strip_prefix("chromium:") {
                collect_chromium(&mut out, "Browser", Path::new(dir));
            } else if let Some(dir) = s.strip_prefix("firefox:") {
                collect_firefox(&mut out, Path::new(dir));
            }
        }
        return out;
    }
    #[cfg(windows)]
    {
        // AdiStudio's own isolated login profile first: the proven
        // reference pattern (isolated browser login window, session
        // cookie captured from its own profile). Custom
        // --user-data-dir profiles are not app-bound (v20) encrypted
        // by Chromium, so the session stays readable v10/DPAPI.
        if let Some(dir) = login_profile_dir() {
            collect_chromium(&mut out, "AdiStudio Login", &dir);
        }
        if let Some(local) = env_path("LOCALAPPDATA") {
            collect_chromium(&mut out, "Microsoft Edge", &local.join("Microsoft/Edge/User Data"));
            collect_chromium(&mut out, "Google Chrome", &local.join("Google/Chrome/User Data"));
            collect_chromium(
                &mut out,
                "Brave",
                &local.join("BraveSoftware/Brave-Browser/User Data"),
            );
            collect_chromium(
                &mut out,
                "Brave Beta",
                &local.join("BraveSoftware/Brave-Browser-Beta/User Data"),
            );
            collect_chromium(
                &mut out,
                "Brave Nightly",
                &local.join("BraveSoftware/Brave-Browser-Nightly/User Data"),
            );
        }
        if let Some(roaming) = env_path("APPDATA") {
            collect_firefox(&mut out, &roaming.join("Mozilla/Firefox/Profiles"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(dir) = login_profile_dir() {
            collect_chromium(&mut out, "AdiStudio Login", &dir);
        }
        if let Some(home) = env_path("HOME") {
            collect_chromium(&mut out, "Google Chrome", &home.join(".config/google-chrome"));
            collect_chromium(&mut out, "Microsoft Edge", &home.join(".config/microsoft-edge"));
            collect_chromium(&mut out, "Brave", &home.join(".config/BraveSoftware/Brave-Browser"));
            collect_firefox(&mut out, &home.join(".mozilla/firefox"));
        }
    }
    out
}

fn collect_chromium(out: &mut Vec<BrowserProfile>, browser: &'static str, root: &Path) {
    if !root.join("Local State").is_file() {
        return;
    }
    let mut dirs = vec![root.join("Default")];
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("Profile ") {
                dirs.push(e.path());
            }
        }
    }
    dirs.sort();
    for dir in dirs {
        if dir.join("Network/Cookies").is_file() || dir.join("Cookies").is_file() {
            out.push(BrowserProfile {
                browser,
                profile_name: dir
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
                root: root.to_path_buf(),
                profile_dir: dir,
                firefox: false,
            });
        }
    }
}

fn collect_firefox(out: &mut Vec<BrowserProfile>, profiles_root: &Path) {
    let Ok(rd) = std::fs::read_dir(profiles_root) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("cookies.sqlite").is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        out.push(BrowserProfile {
            browser: "Firefox",
            profile_name: dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
            root: dir.clone(),
            profile_dir: dir,
            firefox: true,
        });
    }
}

/// Cookie names worth importing for a TikTok web session.
const WANTED: &[&str] = &[
    "sessionid",
    "sessionid_ss",
    "sid_tt",
    "sid_guard",
    "uid_tt",
    "uid_tt_ss",
    "tt_csrf_token",
    "passport_csrf_token",
    "tt_chain_token",
    "ttwid",
    "msToken",
    "odin_tt",
    "tt_session_tlb_tag",
    "store-idc",
    "store-country-code",
    "tt-target-idc",
];

fn wanted(name: &str) -> bool {
    WANTED.contains(&name)
}

/// Read TikTok cookies from one profile. Returns Ok(None) when the
/// profile has no TikTok session (not logged in there).
pub fn import_from_profile(profile: &BrowserProfile) -> Result<Option<Session>, String> {
    let cookies = if profile.firefox {
        firefox_cookies(&profile.profile_dir.join("cookies.sqlite"))?
    } else {
        chromium_cookies(profile)?
    };
    let mut session = Session {
        cookies,
        ..Default::default()
    };
    // sessionid_ss alone also counts; mirror it so the rest of the
    // app (which checks sessionid first) works either way.
    if !session.cookies.contains_key("sessionid") {
        if let Some(ss) = session.cookies.get("sessionid_ss").cloned() {
            session.cookies.insert("sessionid".into(), ss);
        }
    }
    if session.is_logged_in() {
        Ok(Some(session))
    } else {
        Ok(None)
    }
}

/// Scan every detected profile; first TikTok session wins.
/// Returns the found session (if any) plus one honest status line
/// per browser/profile, so the UI never sits in silent waiting
/// while a profile error (locked DB, v20, DPAPI) is the real cause
/// (2026-12-26: Brave logged in, AdiStudio waited forever).
pub fn scan_browsers() -> (Option<(String, Session)>, Vec<String>) {
    scan_browsers_mode(false)
}

/// isolated_only: only the current account's isolated profile.
/// Used while adding/logging in via the TikTok window so a new
/// account never imports the previous account from Edge/Chrome.
pub fn scan_browsers_mode(isolated_only: bool) -> (Option<(String, Session)>, Vec<String>) {
    // Isolated login window first, via CDP: Chromium holds its
    // Cookies DB with no share-read, so file reads fail with
    // os error 32 while the window is open (proven 2026-12-26:
    // Ximena logged in, import only happened after she closed
    // the window herself). CDP reads the live cookie jar, so
    // the session imports while the window is still open.
    match isolated_cdp_probe() {
        CdpProbe::Session(session) => {
            return (
                Some(("AdiStudio Login (jendela TikTok)".into(), session)),
                vec!["AdiStudio Login (jendela TikTok): sesi TikTok ditemukan".into()],
            );
        }
        CdpProbe::Waiting => {
            // Window open, not logged in yet. Skip the isolated
            // profile in the file scan (locked, would only add
            // os error 32 noise) but still check user browsers.
            if isolated_only {
                return (None, vec!["Menunggu login di jendela TikTok akun ini...".into()]);
            }
            let profiles: Vec<BrowserProfile> = detect_profiles()
                .into_iter()
                .filter(|p| p.browser != "AdiStudio Login")
                .collect();
            let (found, mut report) = scan_profiles(&profiles);
            if found.is_none() {
                report.insert(
                    0,
                    "Jendela TikTok terbuka, belum ada sesi. Selesaikan login di jendela itu — AdiStudio mengambil sesinya otomatis, tidak perlu menutup jendela."
                        .into(),
                );
            }
            return (found, report);
        }
        CdpProbe::NoWindow => {}
    }
    if isolated_only {
        let profiles: Vec<BrowserProfile> = detect_profiles()
            .into_iter()
            .filter(|p| p.browser == "AdiStudio Login")
            .collect();
        return scan_profiles(&profiles);
    }
    scan_profiles(&detect_profiles())
}

/// Scan an explicit profile list (first session wins). Split out
/// so the isolated-profile import is regression-testable with a
/// synthetic Chromium fixture, no real browser needed.
pub fn scan_profiles(profiles: &[BrowserProfile]) -> (Option<(String, Session)>, Vec<String>) {
    if profiles.is_empty() {
        return (
            None,
            vec![
                "Browser tidak terdeteksi (Edge/Chrome/Brave/Firefox). Buka TikTok di browser, login, lalu coba lagi."
                    .into(),
            ],
        );
    }
    let mut no_session: Vec<String> = Vec::new();
    let mut v20: Vec<String> = Vec::new();
    let mut other_errors: Vec<String> = Vec::new();
    for p in profiles {
        let label = format!("{} ({})", p.browser, p.profile_name);
        match import_from_profile(p) {
            Ok(Some(session)) => {
                return (
                    Some((label.clone(), session)),
                    vec![format!("{label}: sesi TikTok ditemukan")],
                );
            }
            Ok(None) => no_session.push(label),
            Err(e) if e.contains("app-bound (v20)") => v20.push(label),
            Err(e) => other_errors.push(format!("{label}: {e}")),
        }
    }
    (None, summarize_scan(&no_session, &v20, &other_errors))
}

/// Collapse a many-profile scan into a short honest summary instead
/// of a 20-line wall (2026-12-26: ~20 Brave profiles). Counts plus
/// the profiles that matter; v20 stays explicitly named.
pub fn summarize_scan(
    no_session: &[String],
    v20: &[String],
    other_errors: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    if !no_session.is_empty() {
        out.push(format!(
            "{} profil tanpa sesi TikTok ({})",
            no_session.len(),
            no_session.join(", ")
        ));
    }
    if !v20.is_empty() {
        out.push(format!(
            "{} profil sesi TikTok-nya app-bound v20, tidak bisa dibaca AdiStudio ({}) — coba Edge/Firefox atau QR",
            v20.len(),
            v20.join(", ")
        ));
    }
    out.extend(other_errors.iter().take(3).cloned());
    if other_errors.len() > 3 {
        out.push(format!("…dan {} profil lain error", other_errors.len() - 3));
    }
    if out.is_empty() {
        out.push("tidak ada profil browser yang bisa dicek".into());
    }
    out
}

pub fn import_from_any_browser() -> Result<Option<(String, Session)>, String> {
    let (found, report) = scan_browsers();
    match found {
        Some(f) => Ok(Some(f)),
        None => {
            if report.iter().all(|l| l.contains("tanpa sesi TikTok")) {
                Ok(None)
            } else {
                Err(report.join("; "))
            }
        }
    }
}

fn chromium_cookies(profile: &BrowserProfile) -> Result<HashMap<String, String>, String> {
    let key = chromium_key(&profile.root.join("Local State"))?;
    let db_path = if profile.profile_dir.join("Network/Cookies").is_file() {
        profile.profile_dir.join("Network/Cookies")
    } else {
        profile.profile_dir.join("Cookies")
    };
    let rows = read_cookie_rows(&db_path, "cookies")?;
    let mut out = HashMap::new();
    let mut saw_v20 = false;
    let mut saw_v20_session = false;
    for row in rows {
        let host = row.get("host_key").cloned().unwrap_or_default();
        if !(host == "tiktok.com" || host.ends_with(".tiktok.com")) {
            continue;
        }
        let name = row.get("name").cloned().unwrap_or_default();
        if !wanted(&name) {
            continue;
        }
        let plain = row.get("value").cloned().unwrap_or_default();
        if !plain.is_empty() {
            out.insert(name, plain);
            continue;
        }
        let enc = row
            .get_blob("encrypted_value")
            .ok_or("cookie terenkripsi tidak terbaca")?;
        if enc.starts_with(b"v20") {
            saw_v20 = true;
            if name == "sessionid" || name == "sessionid_ss" {
                saw_v20_session = true;
            }
            continue;
        }
        match decrypt_chromium_value(&key, enc) {
            Ok(v) if !v.is_empty() => {
                out.insert(name, v);
            }
            Ok(_) => {}
            Err(e) => return Err(e),
        }
    }
    // v20 session cookie present but unreadable, even if other
    // v10 cookies decoded: previously this silently looked like
    // "not logged in" and the UI waited forever (2026-12-26).
    if saw_v20_session
        && !out.contains_key("sessionid")
        && !out.contains_key("sessionid_ss")
    {
        return Err(
            "Sesi TikTok ada di browser ini tapi memakai enkripsi app-bound (v20) yang tidak bisa dibaca AdiStudio. Coba profil/browser lain (Edge/Firefox), atau pakai QR login."
                .into(),
        );
    }
    if out.is_empty() && saw_v20 {
        return Err(
            "Browser ini memakai enkripsi app-bound (v20) yang tidak bisa dibaca AdiStudio. Coba Edge/Firefox, atau pakai QR login."
                .into(),
        );
    }
    Ok(out)
}

fn chromium_key(local_state: &Path) -> Result<Vec<u8>, String> {
    let bytes = read_shared(local_state)
        .map_err(|e| format!("Local State tidak terbaca: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("Local State rusak: {e}"))?;
    let b64 = json["os_crypt"]["encrypted_key"]
        .as_str()
        .ok_or("Local State tidak punya os_crypt.encrypted_key")?;
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("encrypted_key bukan base64: {e}"))?;
    let wrapped = raw
        .strip_prefix(b"DPAPI")
        .ok_or("encrypted_key tidak diawali DPAPI")?;
    let key = unprotect_bytes(wrapped);
    if key.len() != 32 {
        return Err(
            "Kunci cookie browser tidak bisa dibuka (DPAPI). Pastikan AdiStudio jalan sebagai user Windows yang sama dengan browser."
                .into(),
        );
    }
    Ok(key)
}

/// Decrypt one Chromium `v10` cookie value: prefix(3) + nonce(12) +
/// AES-256-GCM ciphertext+tag. Plain (non-v10) values pass through.
pub fn decrypt_chromium_value(key: &[u8], enc: &[u8]) -> Result<String, String> {
    if !enc.starts_with(b"v10") {
        return Ok(String::from_utf8_lossy(enc).to_string());
    }
    if enc.len() < 3 + 12 + 16 {
        return Err("nilai cookie terenkripsi terlalu pendek".into());
    }
    use aes_gcm::aead::{Aead, KeyInit};
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(key)
        .map_err(|_| "kunci cookie browser tidak valid".to_string())?;
    let nonce = aes_gcm::Nonce::from_slice(&enc[3..15]);
    let plain = cipher
        .decrypt(nonce, &enc[15..])
        .map_err(|_| "dekripsi cookie browser gagal (kunci tidak cocok)".to_string())?;
    // Chrome >= 130 prefixes SHA256(host) to the plaintext on some
    // platforms; strip 32 bytes when the rest is printable ASCII.
    let body: &[u8] = if plain.len() > 32
        && plain[32..].iter().all(|b| (0x20..0x7f).contains(b))
        && !plain[..32].iter().all(|b| (0x20..0x7f).contains(b))
    {
        &plain[32..]
    } else {
        &plain
    };
    Ok(String::from_utf8_lossy(body).to_string())
}

fn firefox_cookies(db_path: &Path) -> Result<HashMap<String, String>, String> {
    let rows = read_cookie_rows(db_path, "moz_cookies")?;
    let mut out = HashMap::new();
    for row in rows {
        let host = row.get("host").cloned().unwrap_or_default();
        if !(host == "tiktok.com" || host.ends_with(".tiktok.com")) {
            continue;
        }
        let name = row.get("name").cloned().unwrap_or_default();
        if wanted(&name) {
            if let Some(v) = row.get("value") {
                if !v.is_empty() {
                    out.insert(name, v.clone());
                }
            }
        }
    }
    Ok(out)
}

// ---------- minimal read-only SQLite reader ----------
// Just enough to read one table from a browser cookie DB copy:
// header, sqlite_master lookup, table b-tree walk, record decode,
// overflow pages, WAL replay (see apply_wal). No writes.

#[derive(Clone, Debug)]
enum Value {
    Null,
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

struct Row(HashMap<String, Value>);

impl Row {
    fn get(&self, col: &str) -> Option<&String> {
        match self.0.get(col) {
            Some(Value::Text(s)) => Some(s),
            _ => None,
        }
    }
    fn get_blob(&self, col: &str) -> Option<&[u8]> {
        match self.0.get(col) {
            Some(Value::Blob(b)) => Some(b),
            Some(Value::Text(s)) => Some(s.as_bytes()),
            _ => None,
        }
    }
}

/// Read a file the browser may hold open. std::fs::copy/read uses
/// default sharing and fails with os error 32 ("process cannot
/// access the file") while Brave is running (proven 2026-12-26,
/// ~20 Brave profiles). On Windows open with
/// FILE_SHARE_READ|WRITE|DELETE so the live Cookies/-wal can be
/// read without closing the browser.
fn read_shared(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    // Sharing is bidirectional on Windows: our share_mode lets
    // others in, but Chromium opened Cookies without share-read,
    // so the open itself is denied (os error 32) no matter what
    // we pass. Retry briefly for transient checkpoint locks;
    // a persistent lock is the caller's cue to use CDP (isolated
    // window) or ask the user to close that browser.
    let mut last_err = None;
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // FILE_SHARE_READ (1) | FILE_SHARE_WRITE (2) | FILE_SHARE_DELETE (4)
            opts.share_mode(0x7);
        }
        match opts.open(path).and_then(|mut f| {
            let mut data = Vec::new();
            f.read_to_end(&mut data)?;
            Ok(data)
        }) {
            Ok(data) => return Ok(data),
            Err(e) => {
                let transient = e.raw_os_error() == Some(32)
                    || e.kind() == std::io::ErrorKind::PermissionDenied;
                last_err = Some(e);
                if !transient {
                    break;
                }
            }
        }
    }
    Err(last_err.unwrap())
}

fn read_cookie_rows(db_path: &Path, table: &str) -> Result<Vec<Row>, String> {
    // Read (shared) rather than copy: the live DB is locked by the
    // browser. Chromium cookie DBs run in WAL mode, so recent
    // cookies (e.g. a fresh TikTok login while Brave stays open)
    // live ONLY in the -wal sidecar until checkpoint. Reading just
    // the main file made a logged-in Brave look logged-out
    // (2026-12-26). Read and replay the WAL too.
    let mut data = read_shared(db_path).map_err(|e| {
        if e.raw_os_error() == Some(32) {
            "database cookie terkunci browser yang masih jalan — tutup browser itu lalu coba lagi (os error 32)".to_string()
        } else {
            format!("database cookie browser tidak bisa dibaca: {e}")
        }
    })?;
    let wal_alt = {
        let mut os = db_path.as_os_str().to_owned();
        os.push("-wal");
        PathBuf::from(os)
    };
    if let Ok(wal) = read_shared(&wal_alt) {
        if !wal.is_empty() {
            data = apply_wal(data, &wal);
        }
    }
    parse_sqlite_table(&data, table)
}

/// Replay SQLite WAL frames onto a DB image: 32-byte header
/// (page size at bytes 8..12), then frames of 24-byte header
/// (page number, commit size) + page image. Frames apply in
/// order; a commit frame sets the DB size in pages. Checksum
/// verification is skipped: this is a best-effort read of the
/// user's own cookie DB copy, and a torn final frame is ignored.
pub fn apply_wal(mut db: Vec<u8>, wal: &[u8]) -> Vec<u8> {
    if wal.len() < 32 {
        return db;
    }
    let page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
    if page_size < 512 || !page_size.is_power_of_two() {
        return db;
    }
    let frame_len = 24 + page_size;
    let mut off = 32usize;
    while off + frame_len <= wal.len() {
        let page_no =
            u32::from_be_bytes([wal[off], wal[off + 1], wal[off + 2], wal[off + 3]]) as usize;
        let commit_pages =
            u32::from_be_bytes([wal[off + 4], wal[off + 5], wal[off + 6], wal[off + 7]]) as usize;
        if page_no == 0 {
            break;
        }
        let start = (page_no - 1) * page_size;
        if db.len() < start + page_size {
            db.resize(start + page_size, 0);
        }
        db[start..start + page_size].copy_from_slice(&wal[off + 24..off + frame_len]);
        if commit_pages > 0 {
            db.truncate(commit_pages * page_size);
        }
        off += frame_len;
    }
    db
}

pub fn parse_sqlite_table(data: &[u8], table: &str) -> Result<Vec<Row>, String> {
    if data.len() < 100 || &data[..16] != b"SQLite format 3\0" {
        return Err("file cookie browser bukan database SQLite".into());
    }
    let page_size = {
        let v = u16::from_be_bytes([data[16], data[17]]) as usize;
        if v == 1 {
            65536
        } else {
            v
        }
    };
    if page_size < 512 || data.len() < page_size {
        return Err("database cookie browser rusak".into());
    }
    let db = Sqlite { data, page_size };
    // sqlite_master is page 1: columns type,name,tbl_name,rootpage,sql
    let master = db.table_rows(1)?;
    let mut rootpage = None;
    let mut sql = String::new();
    for rec in &master {
        let get = |i: usize| match rec.get(i) {
            Some(Value::Text(s)) => s.clone(),
            _ => String::new(),
        };
        if get(0) == "table" && get(1) == table {
            rootpage = match rec.get(3) {
                Some(Value::Int(n)) => Some(*n as usize),
                _ => None,
            };
            sql = get(4);
        }
    }
    let rootpage = rootpage.ok_or_else(|| format!("tabel {table} tidak ada di database cookie"))?;
    let columns = parse_column_names(&sql);
    let records = db.table_rows(rootpage)?;
    Ok(records
        .into_iter()
        .map(|rec| {
            let mut map = HashMap::new();
            for (i, col) in columns.iter().enumerate() {
                if let Some(v) = rec.get(i) {
                    map.insert(col.clone(), v.clone());
                }
            }
            Row(map)
        })
        .collect())
}

fn parse_column_names(sql: &str) -> Vec<String> {
    let Some(open) = sql.find('(') else {
        return Vec::new();
    };
    let Some(close) = sql.rfind(')') else {
        return Vec::new();
    };
    let mut cols = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    let mut parts = Vec::new();
    for ch in sql[open + 1..close].chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    for part in parts {
        let part = part.trim();
        let first = part
            .trim_start_matches(['"', '`', '['])
            .split(|c: char| c.is_whitespace() || c == '"' || c == '`' || c == ']')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if first.is_empty()
            || ["primary", "unique", "check", "foreign", "constraint"].contains(&first.as_str())
        {
            continue;
        }
        cols.push(first);
    }
    cols
}

struct Sqlite<'a> {
    data: &'a [u8],
    page_size: usize,
}

impl Sqlite<'_> {
    fn page(&self, n: usize) -> Result<&[u8], String> {
        if n == 0 {
            return Err("halaman SQLite 0".into());
        }
        let start = (n - 1) * self.page_size;
        self.data
            .get(start..start + self.page_size)
            .ok_or_else(|| "database cookie browser terpotong".to_string())
    }

    fn table_rows(&self, root: usize) -> Result<Vec<Vec<Value>>, String> {
        let mut out = Vec::new();
        self.walk(root, &mut out, 0)?;
        Ok(out)
    }

    fn walk(&self, page_no: usize, out: &mut Vec<Vec<Value>>, depth: u32) -> Result<(), String> {
        if depth > 64 {
            return Err("b-tree SQLite terlalu dalam".into());
        }
        let page = self.page(page_no)?;
        let hdr = if page_no == 1 { 100 } else { 0 };
        if page.len() < hdr + 8 {
            return Err("halaman SQLite rusak".into());
        }
        let kind = page[hdr];
        let n_cells = u16::from_be_bytes([page[hdr + 3], page[hdr + 4]]) as usize;
        let cell_ptr_base = hdr + if kind == 0x05 { 12 } else { 8 };
        let cell_ptr = |i: usize| -> Result<usize, String> {
            let off = cell_ptr_base + i * 2;
            page.get(off..off + 2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
                .ok_or_else(|| "pointer sel SQLite rusak".to_string())
        };
        match kind {
            0x05 => {
                // interior table page
                for i in 0..n_cells {
                    let off = cell_ptr(i)?;
                    let child = page
                        .get(off..off + 4)
                        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                        .ok_or("sel interior rusak")?;
                    self.walk(child, out, depth + 1)?;
                }
                let rightmost = u32::from_be_bytes([
                    page[hdr + 8],
                    page[hdr + 9],
                    page[hdr + 10],
                    page[hdr + 11],
                ]) as usize;
                self.walk(rightmost, out, depth + 1)
            }
            0x0d => {
                for i in 0..n_cells {
                    let off = cell_ptr(i)?;
                    let mut pos = off;
                    let payload_len = read_varint(page, &mut pos)? as usize;
                    let _rowid = read_varint(page, &mut pos)?;
                    let payload = self.read_payload(page, pos, payload_len)?;
                    out.push(parse_record(&payload)?);
                }
                Ok(())
            }
            _ => Err(format!("tipe halaman SQLite tidak dikenal: {kind:#x}")),
        }
    }

    fn read_payload(&self, page: &[u8], start: usize, len: usize) -> Result<Vec<u8>, String> {
        let usable = self.page_size; // reserved space is 0 in browser DBs
        let max_local = usable - 35;
        if len <= max_local {
            return page
                .get(start..start + len)
                .map(|s| s.to_vec())
                .ok_or_else(|| "payload SQLite terpotong".to_string());
        }
        let min_local = ((usable - 12) * 32 / 255) - 23;
        let mut local = min_local + (len - min_local) % (usable - 4);
        if local > max_local {
            local = min_local;
        }
        let mut out = page
            .get(start..start + local)
            .ok_or("payload SQLite terpotong")?
            .to_vec();
        let mut overflow = page
            .get(start + local..start + local + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
            .ok_or("pointer overflow rusak")?;
        while out.len() < len && overflow != 0 {
            let opage = self.page(overflow)?;
            let next = u32::from_be_bytes([opage[0], opage[1], opage[2], opage[3]]) as usize;
            let take = (len - out.len()).min(usable - 4);
            out.extend_from_slice(
                opage
                    .get(4..4 + take)
                    .ok_or("halaman overflow terpotong")?,
            );
            overflow = next;
        }
        out.truncate(len);
        Ok(out)
    }
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<i64, String> {
    let mut result: i64 = 0;
    for i in 0..9 {
        let b = *data.get(*pos).ok_or("varint SQLite terpotong")?;
        *pos += 1;
        if i == 8 {
            result = (result << 8) | b as i64;
        } else {
            result = (result << 7) | (b & 0x7f) as i64;
            if b & 0x80 == 0 {
                break;
            }
        }
    }
    Ok(result)
}

fn parse_record(payload: &[u8]) -> Result<Vec<Value>, String> {
    let mut pos = 0usize;
    let header_len = read_varint(payload, &mut pos)? as usize;
    if header_len > payload.len() {
        return Err("header record SQLite rusak".into());
    }
    let mut serials = Vec::new();
    while pos < header_len {
        serials.push(read_varint(payload, &mut pos)?);
    }
    let mut body = header_len;
    let mut out = Vec::new();
    for serial in serials {
        let value = match serial {
            0 => Value::Null,
            1..=6 => {
                let n = [1usize, 2, 3, 4, 6, 8][(serial - 1) as usize];
                let bytes = payload
                    .get(body..body + n)
                    .ok_or("record SQLite terpotong")?;
                let mut v: i64 = if bytes[0] & 0x80 != 0 { -1 } else { 0 };
                for b in bytes {
                    v = (v << 8) | *b as i64;
                }
                body += n;
                Value::Int(v)
            }
            7 => {
                body += 8;
                Value::Null // float: not needed for cookies
            }
            8 => Value::Int(0),
            9 => Value::Int(1),
            s if s >= 12 && s % 2 == 0 => {
                let n = ((s - 12) / 2) as usize;
                let bytes = payload
                    .get(body..body + n)
                    .ok_or("record SQLite terpotong")?;
                body += n;
                Value::Blob(bytes.to_vec())
            }
            s if s >= 13 => {
                let n = ((s - 13) / 2) as usize;
                let bytes = payload
                    .get(body..body + n)
                    .ok_or("record SQLite terpotong")?;
                body += n;
                Value::Text(String::from_utf8_lossy(bytes).to_string())
            }
            _ => return Err("tipe serial SQLite tidak dikenal".into()),
        };
        out.push(value);
    }
    Ok(out)
}

#[cfg(test)]
mod summarize_tests {
    #[test]
    fn summarize_scan_collapses_many_profiles() {
        let no: Vec<String> = (0..15).map(|i| format!("Brave (Profile {i})")).collect();
        let v20 = vec!["Brave (Profile 16)".to_string(), "Brave (Profile 17)".into()];
        let out = super::summarize_scan(&no, &v20, &[]);
        assert_eq!(out.len(), 2);
        assert!(out[0].starts_with("15 profil tanpa sesi"));
        assert!(out[1].contains("2 profil") && out[1].contains("v20"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_v10_decrypt_roundtrip() {
        use aes_gcm::aead::{Aead, KeyInit};
        let key = [7u8; 32];
        let cipher = aes_gcm::Aes256Gcm::new_from_slice(&key).unwrap();
        let nonce = [3u8; 12];
        let ct = cipher
            .encrypt(aes_gcm::Nonce::from_slice(&nonce), b"fixture-session-value".as_ref())
            .unwrap();
        let mut enc = b"v10".to_vec();
        enc.extend_from_slice(&nonce);
        enc.extend_from_slice(&ct);
        assert_eq!(
            decrypt_chromium_value(&key, &enc).unwrap(),
            "fixture-session-value"
        );
        // wrong key fails, never returns garbage
        assert!(decrypt_chromium_value(&[9u8; 32], &enc).is_err());
        // plain values pass through
        assert_eq!(decrypt_chromium_value(&key, b"plain").unwrap(), "plain");
    }

    #[test]
    fn sqlite_fixture_cookies_and_moz() {
        // Fixture DBs generated with python sqlite3 (see AUDIT 1.0.6):
        // cookies(host_key,name,value,encrypted_value) and
        // moz_cookies(host,name,value) with tiktok + other rows.
        let chromium = include_bytes!("../tests/fixtures/chromium_cookies.db");
        let rows = parse_sqlite_table(chromium, "cookies").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].get("host_key").unwrap(), ".tiktok.com");
        assert_eq!(rows[0].get("name").unwrap(), "sessionid");
        assert!(rows[0].get_blob("encrypted_value").unwrap().starts_with(b"v10"));

        let firefox = include_bytes!("../tests/fixtures/firefox_cookies.db");
        let rows = parse_sqlite_table(firefox, "moz_cookies").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("value").unwrap(), "fixture-firefox-session");
    }

    #[test]
    fn wal_replay_applies_latest_pages() {
        // Synthetic WAL: page_size 512, frame replaces page 1,
        // commit size 1 page. Torn trailing frame ignored.
        let mut wal = vec![0u8; 32];
        wal[8..12].copy_from_slice(&512u32.to_be_bytes());
        let mut frame = vec![0u8; 24 + 512];
        frame[0..4].copy_from_slice(&1u32.to_be_bytes());
        frame[4..8].copy_from_slice(&1u32.to_be_bytes());
        frame[24] = 0xAB;
        wal.extend_from_slice(&frame);
        wal.extend_from_slice(&[1, 2, 3]); // torn
        let db = apply_wal(vec![0u8; 1024], &wal);
        assert_eq!(db.len(), 512);
        assert_eq!(db[0], 0xAB);
        // Garbage WAL leaves DB untouched.
        assert_eq!(apply_wal(vec![9u8; 10], b"junk"), vec![9u8; 10]);
    }

    #[test]
    fn column_names_parse() {
        let cols = parse_column_names(
            "CREATE TABLE cookies (creation_utc INTEGER NOT NULL, host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB DEFAULT '', PRIMARY KEY(host_key,name))",
        );
        assert_eq!(
            cols,
            vec!["creation_utc", "host_key", "name", "value", "encrypted_value"]
        );
    }
}

/// AdiStudio's isolated login profile (reference pattern: isolated
/// browser login window for *.tiktok.com, only the session cookie
/// is captured). Lives beside the DPAPI session file.
fn profiles_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env_path("APPDATA").map(|a| a.join("AdiStudio/login-profiles"))
    }
    #[cfg(not(windows))]
    {
        env_path("HOME").map(|h| h.join(".local/share/AdiStudio/login-profiles"))
    }
}

/// Currently selected account profile id (1.0.33 multi-account).
/// "legacy" = the pre-1.0.33 single login-profile folder.
static CURRENT_PROFILE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn set_current_profile(id: &str) {
    *CURRENT_PROFILE.lock().unwrap() = Some(id.to_string());
}
pub fn current_profile_id() -> String {
    CURRENT_PROFILE.lock().unwrap().clone().unwrap_or_else(|| "legacy".into())
}

/// Start a brand-new EMPTY profile for adding an account: never
/// carries the previous account's Edge session.
pub fn new_account_profile() -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Some(dir) = profile_dir_for(&id) {
        let _ = std::fs::create_dir_all(&dir);
    }
    set_current_profile(&id);
    id
}

pub fn profile_dir_for(id: &str) -> Option<PathBuf> {
    if id == "legacy" {
        #[cfg(windows)]
        {
            return env_path("APPDATA").map(|a| a.join("AdiStudio/login-profile"));
        }
        #[cfg(not(windows))]
        {
            return env_path("HOME").map(|h| h.join(".local/share/AdiStudio/login-profile"));
        }
    }
    // Only accept plain ids (uuid/legacy), never path traversal.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    profiles_root().map(|r| r.join(id))
}

/// Delete one account's browser profile folder (logout that
/// account only).
pub fn delete_profile(id: &str) {
    if let Some(dir) = profile_dir_for(id) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

pub fn login_profile_dir() -> Option<PathBuf> {
    profile_dir_for(&current_profile_id())
}

/// Browser executable candidates for the isolated login window,
/// Edge first (always on Windows), then Chrome, then Brave.
pub fn login_browser_candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let bases: Vec<PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .iter()
            .filter_map(|v| env_path(v))
            .collect();
        login_browser_candidates_from(&bases)
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Edge first (always on Windows), then Chrome, then Brave —
/// browser-major order, so a per-user Edge still beats a
/// Program Files Chrome. Bases cover Program Files (x86),
/// Program Files, and per-user LocalAppData installs.
pub fn login_browser_candidates_from(bases: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for rel in [
        "Microsoft/Edge/Application/msedge.exe",
        "Google/Chrome/Application/chrome.exe",
        "BraveSoftware/Brave-Browser/Application/brave.exe",
    ] {
        for base in bases {
            out.push(base.join(rel));
        }
    }
    out
}

/// Launch args for the isolated login window: dedicated profile,
/// app window (no tabs/extensions), real visible TikTok QR login
/// page (twitcher-proven: the page itself polls check_qrconnect;
/// headless/hidden never confirms). User can switch to password
/// login in that window; either way the session cookie lands in
/// this profile and AdiStudio imports it locally with consent.
pub fn login_window_args(profile_dir: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile_dir.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-extensions".into(),
        // Localhost-only DevTools on a random port, isolated
        // profile only: lets AdiStudio read the session cookie
        // from the live window (the Cookies file itself is
        // locked no-share by Chromium) and close the window
        // after import. Custom --user-data-dir keeps this
        // allowed on Chrome/Edge >= 136.
        "--remote-debugging-address=127.0.0.1".into(),
        "--remote-debugging-port=0".into(),
        "--app=https://www.tiktok.com/login/qrcode".into(),
    ]
}

/// Open the isolated login window. Returns the browser name used.
pub fn open_login_window() -> Result<String, String> {
    let dir = login_profile_dir().ok_or("folder profil login tidak ditemukan")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("profil login tidak bisa dibuat: {e}"))?;
    // Drop a stale DevToolsActivePort (previous window closed)
    // so polling never chases a dead port.
    if let Some(port) = devtools_port(&dir) {
        if crate::browser::http_get(port, "/json/version").is_err() {
            let _ = std::fs::remove_file(dir.join("DevToolsActivePort"));
        } else {
            // A headless comment-reader instance owns this profile:
            // a visible login launch would be forwarded to it and
            // never appear. Close it first; the reader reopens
            // headless by itself after login completes.
            close_login_window();
            for _ in 0..20 {
                if crate::browser::http_get(port, "/json/version").is_err() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            let _ = std::fs::remove_file(dir.join("DevToolsActivePort"));
        }
    }
    for exe in login_browser_candidates() {
        if exe.is_file() {
            let name = exe
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "browser".into());
            std::process::Command::new(&exe)
                .args(login_window_args(&dir))
                .spawn()
                .map_err(|e| format!("jendela login tidak bisa dibuka: {e}"))?;
            return Ok(name);
        }
    }
    Err("Edge/Chrome/Brave tidak ditemukan untuk jendela login".into())
}

// ---------- isolated-window session via CDP ----------

/// Result of probing the isolated login window over CDP.
pub enum CdpProbe {
    /// No login window reachable (never opened, closed, or a
    /// stale DevToolsActivePort from a previous run).
    NoWindow,
    /// Window open and reachable, no TikTok session cookie yet.
    Waiting,
    /// Logged in: session cookies captured from the live window.
    Session(Session),
}

fn devtools_port(profile_dir: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(profile_dir.join("DevToolsActivePort")).ok()?;
    text.lines().next()?.trim().parse().ok()
}

/// Probe AdiStudio's own isolated login profile.
pub fn isolated_cdp_probe() -> CdpProbe {
    match login_profile_dir() {
        Some(dir) => isolated_cdp_probe_in(&dir),
        None => CdpProbe::NoWindow,
    }
}

pub fn isolated_cdp_probe_in(profile_dir: &Path) -> CdpProbe {
    let Some(port) = devtools_port(profile_dir) else {
        return CdpProbe::NoWindow;
    };
    let Ok(body) = crate::browser::http_get(port, "/json/list") else {
        return CdpProbe::NoWindow; // stale port file, window gone
    };
    let Ok(targets) = serde_json::from_str::<serde_json::Value>(&body) else {
        return CdpProbe::NoWindow;
    };
    let ws_url = targets
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .filter(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                .find(|t| {
                    t.get("url")
                        .and_then(|v| v.as_str())
                        .map(|u| u.contains("tiktok.com"))
                        .unwrap_or(false)
                })
                .or_else(|| {
                    arr.iter()
                        .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                })
        })
        .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
        .map(|s| s.to_string());
    let Some(ws_url) = ws_url else {
        return CdpProbe::Waiting;
    };
    let Ok(mut cdp) = crate::browser::Cdp::connect(&ws_url) else {
        return CdpProbe::NoWindow;
    };
    // Storage.getCookies returns the whole jar incl. httpOnly;
    // Network.getAllCookies is the older equivalent.
    let result = cdp
        .call("Storage.getCookies", serde_json::json!({}))
        .or_else(|_| cdp.call("Network.getAllCookies", serde_json::json!({})));
    let Ok(result) = result else {
        return CdpProbe::Waiting;
    };
    match session_from_cdp_cookies(&result) {
        Some(session) => CdpProbe::Session(session),
        None => CdpProbe::Waiting,
    }
}

/// Extract wanted TikTok cookies from a CDP getCookies result.
/// Pure, fixture-tested; values never logged.
pub fn session_from_cdp_cookies(result: &serde_json::Value) -> Option<Session> {
    let mut cookies = HashMap::new();
    for c in result.get("cookies")?.as_array()? {
        let domain = c.get("domain").and_then(|v| v.as_str()).unwrap_or("");
        let host = domain.trim_start_matches('.');
        if !(host == "tiktok.com" || host.ends_with(".tiktok.com")) {
            continue;
        }
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let value = c.get("value").and_then(|v| v.as_str()).unwrap_or("");
        if wanted(name) && !value.is_empty() {
            cookies.insert(name.to_string(), value.to_string());
        }
    }
    if !cookies.contains_key("sessionid") {
        if let Some(ss) = cookies.get("sessionid_ss").cloned() {
            cookies.insert("sessionid".into(), ss);
        }
    }
    let session = Session {
        cookies,
        ..Default::default()
    };
    session.is_logged_in().then_some(session)
}


/// Args for the isolated LIVE-page browser: same profile as login
/// but truly HEADLESS (Ximena 00:31: the Edge taskbar icon is not
/// required and must not appear). --headless=new creates no window
/// and no taskbar button at all; the earlier --start-minimized
/// window still showed an Edge icon. Only the explicit login
/// window (login_window_args, no headless flag) is ever visible.
/// DOM comment reading runs over CDP exactly as before.
pub fn isolated_window_args(profile_dir: &Path, url: &str) -> Vec<String> {
    let mut args = login_window_args(profile_dir);
    if let Some(last) = args.last_mut() {
        *last = url.to_string();
    }
    args.extend([
        "--headless=new".into(),
        "--window-size=900,700".into(),
        "--disable-background-timer-throttling".into(),
        "--disable-backgrounding-occluded-windows".into(),
        "--disable-renderer-backgrounding".into(),
        "--mute-audio".into(),
    ]);
    args
}

/// Open the isolated profile window at a TikTok URL (own account
/// LIVE page for AI Co-host comment reading), hidden/minimized in
/// the background. Same profile as login, so the proven session is
/// already there.
pub fn open_isolated_window(url: &str) -> Result<String, String> {
    let dir = login_profile_dir().ok_or("folder profil login tidak ditemukan")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if let Some(port) = devtools_port(&dir) {
        if crate::browser::http_get(port, "/json/version").is_ok() {
            // Window already open: navigate it via CDP.
            if let Ok(body) = crate::browser::http_get(port, "/json/list") {
                if let Ok(targets) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(ws) = targets.as_array().and_then(|a| {
                        a.iter()
                            .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                            .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
                            .map(|s| s.to_string())
                    }) {
                        if let Ok(mut cdp) = crate::browser::Cdp::connect(&ws) {
                            let _ = cdp.call("Page.navigate", serde_json::json!({"url": url}));
                            return Ok("jendela terisolasi (sudah terbuka)".into());
                        }
                    }
                }
            }
        } else {
            let _ = std::fs::remove_file(dir.join("DevToolsActivePort"));
        }
    }
    for exe in login_browser_candidates() {
        if exe.is_file() {
            let args = isolated_window_args(&dir, url);
            std::process::Command::new(&exe)
                .args(&args)
                .spawn()
                .map_err(|e| format!("jendela LIVE tidak bisa dibuka: {e}"))?;
            return Ok(exe.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
        }
    }
    Err("Edge/Chrome/Brave tidak ditemukan".into())
}

/// Evaluate JS in the isolated window page via CDP, return JSON value.
pub fn isolated_evaluate(js: &str) -> Result<serde_json::Value, String> {
    let dir = login_profile_dir().ok_or("profil tidak ditemukan")?;
    let port = devtools_port(&dir).ok_or("jendela terisolasi belum terbuka")?;
    let body = crate::browser::http_get(port, "/json/list")?;
    let targets: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let ws = targets
        .as_array()
        .and_then(|a| {
            a.iter()
                .filter(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
                .find(|t| t.get("url").and_then(|v| v.as_str()).map(|u| u.contains("tiktok.com")).unwrap_or(false))
                .or_else(|| a.iter().find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page")))
                .and_then(|t| t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()))
                .map(|s| s.to_string())
        })
        .ok_or("halaman TikTok tidak ditemukan di jendela terisolasi")?;
    let mut cdp = crate::browser::Cdp::connect(&ws)?;
    let result = cdp.call(
        "Runtime.evaluate",
        serde_json::json!({"expression": js, "returnByValue": true}),
    )?;
    Ok(result["result"]["value"].clone())
}

/// Close the isolated login window politely via CDP
/// Browser.close, after the user confirmed the imported
/// account. Best-effort: the session is already captured.
pub fn close_login_window() {
    let Some(dir) = login_profile_dir() else {
        return;
    };
    let Some(port) = devtools_port(&dir) else {
        return;
    };
    let Ok(body) = crate::browser::http_get(port, "/json/version") else {
        return;
    };
    let ws_url = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("webSocketDebuggerUrl")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string())
        });
    if let Some(ws_url) = ws_url {
        if let Ok(mut cdp) = crate::browser::Cdp::connect(&ws_url) {
            let _ = cdp.call("Browser.close", serde_json::json!({}));
        }
    }
}

#[cfg(test)]
mod login_window_tests {
    #[test]
    #[test]
    fn account_profiles_are_separate_and_traversal_safe() {
        let a = super::profile_dir_for("abc123").unwrap();
        let b = super::profile_dir_for("def456").unwrap();
        assert_ne!(a, b);
        assert!(a.ends_with("abc123") && b.ends_with("def456"));
        assert!(super::profile_dir_for("../evil").is_none());
        assert!(super::profile_dir_for("legacy").unwrap().ends_with("login-profile"));
    }
    #[test]
    fn login_window_uses_isolated_profile_and_qrcode_page() {
        let args = super::login_window_args(std::path::Path::new("C:/AdiStudio/login-profile"));
        assert!(args[0].contains("--user-data-dir=") && args[0].contains("login-profile"));
        assert!(args.iter().any(|a| a == "--app=https://www.tiktok.com/login/qrcode"));
        assert!(!args.iter().any(|a| a.contains("headless")));
        // CDP on localhost random port: session import from the
        // live window, whose Cookies file is locked no-share.
        assert!(args.iter().any(|a| a == "--remote-debugging-address=127.0.0.1"));
        assert!(args.iter().any(|a| a == "--remote-debugging-port=0"));
        // Isolated LIVE browser: truly headless (no window, no
        // taskbar icon); login window stays visible.
        let hidden = super::isolated_window_args(std::path::Path::new("/tmp/p"), "https://www.tiktok.com/@x/live");
        assert!(hidden.iter().any(|a| a == "--headless=new"));
        assert!(hidden.iter().any(|a| a == "https://www.tiktok.com/@x/live"));
        assert!(!hidden.iter().any(|a| a == "--start-minimized"));
        assert!(!args.iter().any(|a| a.contains("headless")));
    }
}

#[cfg(test)]
mod isolated_profile_tests {
    use super::*;

    fn fixture_profile() -> BrowserProfile {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/isolated_profile");
        BrowserProfile {
            browser: "AdiStudio Login",
            profile_name: "Default".into(),
            profile_dir: root.join("Default"),
            root,
            firefox: false,
        }
    }

    /// Synthetic Chromium profile (python sqlite3 WAL + node
    /// AES-256-GCM, 2026-12-26): Local State key is DPAPI-shaped
    /// (identity unprotect off Windows, so this runs server-side;
    /// real DPAPI only her Windows user can prove). The sessionid
    /// row exists ONLY in the uncheckpointed Cookies-wal sidecar,
    /// exactly like a fresh login in a still-open browser.
    #[cfg(not(windows))]
    #[test]
    fn isolated_profile_wal_session_imports() {
        let profile = fixture_profile();
        // Main DB alone: no TikTok session (WAL not yet replayed).
        let main_rows = parse_sqlite_table(
            &std::fs::read(profile.profile_dir.join("Network/Cookies")).unwrap(),
            "cookies",
        )
        .unwrap();
        assert!(!main_rows.iter().any(|r| {
            r.get("host_key").map(|h| h.as_str()) == Some(".tiktok.com")
                && r.get("name").map(|n| n.as_str()) == Some("sessionid")
        }));
        // Full import: WAL replay + v10 decrypt finds the session.
        let session = import_from_profile(&profile)
            .unwrap()
            .expect("session in WAL must import");
        assert!(session.is_logged_in());
        assert_eq!(
            session.cookies.get("sessionid").map(|s| s.as_str()),
            Some("fixture-isolated-sessionid")
        );
        assert_eq!(
            session.cookies.get("tt_csrf_token").map(|s| s.as_str()),
            Some("fixture-csrf-token")
        );
        assert_eq!(
            session.cookies.get("ttwid").map(|s| s.as_str()),
            Some("fixture-ttwid")
        );
        // Scan path: first-found wins, honest Indonesian report,
        // account fields empty until platform verification fills
        // them (confirmation state in UI shows @username after).
        let (found, report) = scan_profiles(&[profile]);
        let (label, session) = found.expect("scan must find fixture session");
        assert_eq!(label, "AdiStudio Login (Default)");
        assert!(report[0].contains("sesi TikTok ditemukan"));
        assert!(session.username.is_empty());
    }

    #[test]
    fn login_candidates_edge_first_all_bases() {
        let bases = vec![
            PathBuf::from("C:/Program Files (x86)"),
            PathBuf::from("C:/Program Files"),
            PathBuf::from("C:/Users/Ximena/AppData/Local"),
        ];
        let c = login_browser_candidates_from(&bases);
        assert_eq!(c.len(), 9);
        assert!(c[0].ends_with("Microsoft/Edge/Application/msedge.exe"));
        assert!(c[2].starts_with("C:/Users/Ximena/AppData/Local"));
        assert!(c[3].ends_with("Google/Chrome/Application/chrome.exe"));
        assert!(c[6].ends_with("BraveSoftware/Brave-Browser/Application/brave.exe"));
    }

    #[test]
    fn cdp_cookies_parse_tiktok_only() {
        let result = serde_json::json!({"cookies": [
            {"name": "sessionid", "value": "fixture-cdp-session", "domain": ".tiktok.com"},
            {"name": "tt_csrf_token", "value": "fixture-cdp-csrf", "domain": "www.tiktok.com"},
            {"name": "sessionid", "value": "evil", "domain": ".example.com"},
            {"name": "unwanted", "value": "x", "domain": ".tiktok.com"}
        ]});
        let session = session_from_cdp_cookies(&result).expect("cdp session");
        assert_eq!(
            session.cookies.get("sessionid").map(|s| s.as_str()),
            Some("fixture-cdp-session")
        );
        assert_eq!(session.cookies.len(), 2);
        // No session cookie yet = still waiting, not an error.
        let empty = serde_json::json!({"cookies": [
            {"name": "ttwid", "value": "w", "domain": ".tiktok.com"}
        ]});
        assert!(session_from_cdp_cookies(&empty).is_none());
    }

    /// Mock DevTools endpoint: HTTP /json/list + one WebSocket
    /// answering Storage.getCookies. Proves the whole CDP probe
    /// path server-side without a real browser (2026-12-26:
    /// file read of the live profile is os error 32).
    #[test]
    fn cdp_probe_imports_from_mock_devtools() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            // HTTP /json/list
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let body = format!(
                r#"[{{"type":"page","url":"https://www.tiktok.com/foryou","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/1"}}]"#
            );
            let _ = s.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            );
            drop(s);
            // WebSocket upgrade + one masked request frame.
            let (mut s, _) = listener.accept().unwrap();
            let mut data = Vec::new();
            let mut chunk = [0u8; 4096];
            while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut chunk).unwrap();
                data.extend_from_slice(&chunk[..n]);
            }
            let _ = s.write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
            );
            // Read one client frame (masked, len < 126 or 126-form).
            let mut hdr = [0u8; 2];
            s.read_exact(&mut hdr).unwrap();
            let mut len = (hdr[1] & 0x7f) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                s.read_exact(&mut ext).unwrap();
                len = u16::from_be_bytes(ext) as usize;
            }
            let mut mask = [0u8; 4];
            s.read_exact(&mut mask).unwrap();
            let mut payload = vec![0u8; len];
            s.read_exact(&mut payload).unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            let req: serde_json::Value =
                serde_json::from_slice(&payload).unwrap();
            assert_eq!(req["method"], "Storage.getCookies");
            let resp = serde_json::json!({
                "id": req["id"],
                "result": {"cookies": [
                    {"name": "sessionid", "value": "fixture-mock-session", "domain": ".tiktok.com"},
                    {"name": "ttwid", "value": "fixture-mock-ttwid", "domain": ".tiktok.com"}
                ]}
            })
            .to_string();
            let mut frame = vec![0x81u8];
            if resp.len() < 126 {
                frame.push(resp.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(resp.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(resp.as_bytes());
            let _ = s.write_all(&frame);
            std::thread::sleep(std::time::Duration::from_millis(200));
        });
        let dir = std::env::temp_dir().join(format!(
            "adistudio-cdp-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("DevToolsActivePort"), format!("{port}\n/devtools/browser/x\n"))
            .unwrap();
        match isolated_cdp_probe_in(&dir) {
            CdpProbe::Session(session) => {
                assert_eq!(
                    session.cookies.get("sessionid").map(|s| s.as_str()),
                    Some("fixture-mock-session")
                );
            }
            _ => panic!("mock CDP probe must import the session"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        server.join().unwrap();
        // Stale port file / no window = NoWindow, never an error.
        assert!(matches!(
            isolated_cdp_probe_in(&dir),
            CdpProbe::NoWindow
        ));
    }

    /// Cookie DB held open by another handle still reads (the
    /// shared-read fallback; on Windows Chromium's no-share open
    /// is exactly why CDP above is the primary path).
    #[cfg(not(windows))]
    #[test]
    fn cookie_rows_read_while_file_held_open() {
        let profile = fixture_profile();
        let db = profile.profile_dir.join("Network/Cookies");
        let _held = std::fs::File::open(&db).unwrap();
        let rows = read_cookie_rows(&db, "cookies").unwrap();
        assert!(!rows.is_empty());
    }

    #[test]
    fn login_args_keep_spaced_profile_path_one_arg() {
        // std::process::Command quotes a spaced arg as one unit on
        // Windows; the arg itself must stay a single --user-data-dir.
        let args = login_window_args(Path::new(
            "C:/Users/Nama Pengguna/AppData/Roaming/AdiStudio/login-profile",
        ));
        assert_eq!(
            args[0],
            "--user-data-dir=C:/Users/Nama Pengguna/AppData/Roaming/AdiStudio/login-profile"
        );
        assert!(args.iter().any(|a| a == "--app=https://www.tiktok.com/login/qrcode"));
    }
}
