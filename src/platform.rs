//! Unofficial-but-lawful platform connection for the user's OWN
//! account, logged in by the user themselves (QR scan / browser
//! session paste). No eligibility/paywall bypass, no credential
//! harvesting, no other people's private data. Session cookies stay
//! on this machine in protected storage (Windows DPAPI), are never
//! logged, and logout deletes them.
//!
//! WARNING shown in UI/README: unofficial clients can be restricted
//! by the platform. AdiStudio never claims this is safe.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Poison-tolerant lock (1.0.41): a panicked feed/pool thread must
/// not wedge live events or the HTTPS pool forever.
pub(crate) fn poison_lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    pub cookies: HashMap<String, String>,
    pub username: String,
    pub user_id: String,
    pub display_name: String,
}

impl Session {
    pub fn is_logged_in(&self) -> bool {
        self.cookies.contains_key("sessionid") || self.cookies.contains_key("sessionid_ss")
    }
    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }
    /// Parse a Cookie header the user pasted from their own browser.
    pub fn from_cookie_header(text: &str) -> Result<Self, String> {
        let mut cookies = HashMap::new();
        for part in text.split(';') {
            let part = part.trim();
            if let Some((k, v)) = part.split_once('=') {
                let k = k.trim();
                if !k.is_empty() {
                    cookies.insert(k.to_owned(), v.trim().to_owned());
                }
            }
        }
        let s = Self {
            cookies,
            ..Default::default()
        };
        if s.is_logged_in() {
            Ok(s)
        } else {
            Err("That cookie text has no sessionid. Copy the Cookie header from tiktok.com while logged in as yourself.".into())
        }
    }
}

pub fn session_path() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(base).join("AdiStudio").join("session.bin")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
        PathBuf::from(base).join("adistudio").join("session.bin")
    }
}

/// Protect bytes at rest: DPAPI (current user) on Windows.
fn protect(data: &[u8]) -> Vec<u8> {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB::default();
            if CryptProtectData(&input, None, None, None, None, 0, &mut output).is_ok() {
                let out =
                    std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
                windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
                    output.pbData as *mut _,
                )));
                return out;
            }
        }
        data.to_vec()
    }
    #[cfg(not(windows))]
    {
        data.to_vec()
    }
}

fn unprotect(data: &[u8]) -> Vec<u8> {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB::default();
            if CryptUnprotectData(&input, None, None, None, None, 0, &mut output).is_ok() {
                let out =
                    std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
                windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
                    output.pbData as *mut _,
                )));
                return out;
            }
        }
        data.to_vec()
    }
    #[cfg(not(windows))]
    {
        data.to_vec()
    }
}

/// DPAPI-unprotect bytes for the current Windows user (browser
/// cookie key import). On non-Windows this is identity, which makes
/// Chromium key import fail its length check honestly.
pub fn protect_bytes(data: &[u8]) -> Vec<u8> {
    protect(data)
}
pub fn unprotect_bytes(data: &[u8]) -> Vec<u8> {
    unprotect(data)
}

pub fn save_session(session: &Session) -> Result<(), String> {
    let path = session_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec(session).map_err(|e| e.to_string())?;
    std::fs::write(&path, protect(&json)).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn load_session() -> Option<Session> {
    let data = std::fs::read(session_path()).ok()?;
    serde_json::from_slice(&unprotect(&data)).ok()
}

pub fn delete_session() {
    let _ = std::fs::remove_file(session_path());
}

// ---------- multi-account store (1.0.33) ----------
// Each TikTok account keeps its OWN isolated browser profile and
// its own DPAPI-protected session. Adding an account starts from a
// brand-new empty profile (never the previous account's Edge
// session); switching selects that account's profile+session;
// logout deletes only that account. session.bin stays as a mirror
// of the active account for compatibility.

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Account {
    pub id: String,         // profile folder id under login-profiles/
    pub username: String,
    pub display_name: String,
    pub session: Session,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct AccountStore {
    accounts: Vec<Account>,
    active_id: String,
}

fn accounts_path() -> PathBuf {
    session_path().with_file_name("accounts.bin")
}

fn load_store() -> AccountStore {
    if let Ok(data) = std::fs::read(accounts_path()) {
        if let Ok(store) = serde_json::from_slice::<AccountStore>(&unprotect(&data)) {
            return store;
        }
    }
    // Migrate the pre-1.0.33 single session + legacy login-profile.
    let mut store = AccountStore::default();
    if let Some(session) = load_session() {
        if session.is_logged_in() {
            store.accounts.push(Account {
                id: "legacy".into(),
                username: session.username.clone(),
                display_name: session.display_name.clone(),
                session,
            });
            store.active_id = "legacy".into();
        }
    }
    store
}

fn save_store(store: &AccountStore) -> Result<(), String> {
    let path = accounts_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec(store).map_err(|e| e.to_string())?;
    std::fs::write(&path, protect(&json)).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    // Mirror active session to session.bin (compat), or clear it.
    match store.accounts.iter().find(|a| a.id == store.active_id) {
        Some(a) => save_session(&a.session),
        None => {
            delete_session();
            Ok(())
        }
    }
}

pub fn list_accounts() -> (Vec<Account>, String) {
    let store = load_store();
    (store.accounts, store.active_id)
}

/// Save/update an account under profile `id` and make it active.
/// Same username under a new profile replaces its old entry.
pub fn save_account(id: &str, session: &Session) -> Result<(), String> {
    let mut store = load_store();
    store.accounts.retain(|a| a.id != id && (session.username.is_empty() || a.username != session.username));
    store.accounts.push(Account {
        id: id.to_string(),
        username: session.username.clone(),
        display_name: session.display_name.clone(),
        session: session.clone(),
    });
    store.active_id = id.to_string();
    save_store(&store)
}

pub fn set_active_account(id: &str) -> Option<Session> {
    let mut store = load_store();
    let session = store.accounts.iter().find(|a| a.id == id)?.session.clone();
    store.active_id = id.to_string();
    let _ = save_store(&store);
    Some(session)
}

/// Delete only this account; returns remaining active session.
pub fn delete_account(id: &str) -> Option<Session> {
    let mut store = load_store();
    store.accounts.retain(|a| a.id != id);
    if store.active_id == id {
        store.active_id = store.accounts.first().map(|a| a.id.clone()).unwrap_or_default();
    }
    let session = store.accounts.iter().find(|a| a.id == store.active_id).map(|a| a.session.clone());
    let _ = save_store(&store);
    session
}

// ---------- minimal HTTPS client (rustls, HTTP/1.1) ----------

pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub set_cookies: Vec<String>,
    pub body: Vec<u8>,
}
impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
    pub fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.body)
            .map_err(|e| format!("Platform returned non-JSON (HTTP {}): {e}", self.status))
    }
}

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";


/// Cap for ordinary platform/API JSON responses. Asset downloads must
/// NOT use this path; see `https_download` with its own explicit cap.
pub const PLATFORM_RESPONSE_CAP: usize = 8 * 1024 * 1024;

fn tls_connect(host: &str) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    tls_connect_timed(host, Duration::from_secs(8), Duration::from_secs(30))
}

/// System proxy (env HTTPS_PROXY/ALL_PROXY, else Windows Internet
/// Settings registry) as (host, port) for an HTTP CONNECT tunnel.
fn system_proxy() -> Option<(String, u16)> {
    for var in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(v) = std::env::var(var) {
            if let Some(p) = parse_proxy(&v) {
                return Some(p);
            }
        }
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("reg")
            .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let enabled = text.lines().any(|l| l.contains("ProxyEnable") && l.trim_end().ends_with("0x1"));
        if enabled {
            for line in text.lines() {
                if line.contains("ProxyServer") {
                    if let Some(v) = line.split_whitespace().last() {
                        // may be "https=host:port;http=host:port"
                        for part in v.split(';') {
                            let cand = part.split_once('=').map(|(_, x)| x).unwrap_or(part);
                            if let Some(p) = parse_proxy(cand) {
                                return Some(p);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}
fn parse_proxy(v: &str) -> Option<(String, u16)> {
    let v = v.trim().trim_start_matches("http://").trim_start_matches("https://");
    let v = v.rsplit('@').next().unwrap_or(v).trim_end_matches('/');
    let (h, p) = v.rsplit_once(':')?;
    Some((h.trim_matches(['[', ']']).to_string(), p.parse().ok()?))
}

fn tcp_connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS gagal untuk {host}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("DNS gagal untuk {host}: tidak ada alamat"));
    }
    let mut last = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("Koneksi ke {host} gagal/timeout: {last}"))
}

fn tls_connect_timed(
    host: &str,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let tcp = if let Some((ph, pp)) = system_proxy() {
        // HTTP CONNECT tunnel through the system proxy, then TLS.
        let mut tcp = tcp_connect(&ph, pp, connect_timeout)
            .map_err(|e| format!("Proxy sistem {ph}:{pp} tidak terjangkau: {e}"))?;
        tcp.set_read_timeout(Some(connect_timeout)).ok();
        tcp.set_write_timeout(Some(connect_timeout)).ok();
        let req = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\nProxy-Connection: keep-alive\r\n\r\n");
        tcp.write_all(req.as_bytes())
            .map_err(|e| format!("Proxy CONNECT gagal: {e}"))?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
            match tcp.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => head.push(byte[0]),
                Err(e) => return Err(format!("Proxy CONNECT gagal dibaca: {e}")),
            }
        }
        let head = String::from_utf8_lossy(&head);
        if !head.contains(" 200") {
            return Err(format!(
                "Proxy sistem menolak CONNECT ke {host}: {}",
                head.lines().next().unwrap_or("")
            ));
        }
        tcp
    } else {
        tcp_connect(host, 443, connect_timeout)?
    };
    tcp.set_read_timeout(Some(read_timeout)).ok();
    // Write shares the caller's budget (1.0.41): a Gemini attempt
    // deadline must bound writes too, not just reads.
    tcp.set_write_timeout(Some(read_timeout)).ok();
    tcp.set_nodelay(true).ok();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name =
        rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|_| "Invalid host")?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS gagal ke {host}: {e}"))?;
    Ok(rustls::StreamOwned::new(conn, tcp))
}

fn write_request<W: Write>(
    io: &mut W,
    method: &str,
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<(), String> {
    let has = |name: &str| headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let mut req = format!("{method} {path_and_query} HTTP/1.1\r\nHost: {host}\r\n");
    if !has("user-agent") {
        req.push_str(&format!("User-Agent: {USER_AGENT}\r\n"));
    }
    if !has("accept") {
        req.push_str("Accept: application/json, text/plain, */*\r\n");
    }
    if !has("connection") {
        req.push_str("Connection: close\r\n");
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    io.write_all(req.as_bytes())
        .map_err(|e| format!("Request failed: {e}"))?;
    if let Some(b) = body {
        io.write_all(b)
            .map_err(|e| format!("Request failed: {e}"))?;
    }
    io.flush().ok();
    Ok(())
}

pub fn https_request(
    method: &str,
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<HttpResponse, String> {
    let mut io = tls_connect(host)?;
    write_request(&mut io, method, host, path_and_query, headers, body)?;
    // Cap response at 8 MiB; a broken/hostile endpoint must not OOM us.
    let mut raw = Vec::new();
    let mut limited = io.take(PLATFORM_RESPONSE_CAP as u64 + 1);
    limited
        .read_to_end(&mut raw)
        .map_err(|e| format!("Reading platform response failed: {e}"))?;
    if raw.len() > PLATFORM_RESPONSE_CAP {
        return Err("Platform response too large".into());
    }
    parse_http_response(&raw)
}

type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
static HTTPS_POOL: Mutex<Option<HashMap<String, TlsStream>>> = Mutex::new(None);

fn read_http_response_framed(io: &mut TlsStream) -> Result<HttpResponse, String> {
    // Read until header end, then exactly Content-Length / chunked.
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let head_end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        match io.read(&mut buf) {
            Ok(0) => return Err("Koneksi tertutup sebelum respons".into()),
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) => return Err(format!("Membaca respons gagal: {e}")),
        }
        if raw.len() > 64 * 1024 {
            return Err("Header respons terlalu besar".into());
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).to_lowercase();
    let chunked = head.contains("transfer-encoding:") && head.contains("chunked");
    let content_len: Option<usize> = head.lines().find_map(|l| {
        l.strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())
    });
    loop {
        let body = &raw[head_end..];
        let done = if chunked {
            // terminal 0-chunk
            body.windows(5).any(|w| w == b"\r\n0\r\n") || body.starts_with(b"0\r\n")
        } else if let Some(n) = content_len {
            body.len() >= n
        } else {
            false
        };
        if done {
            break;
        }
        if raw.len() > PLATFORM_RESPONSE_CAP {
            return Err("Platform response too large".into());
        }
        match io.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) => return Err(format!("Membaca respons gagal: {e}")),
        }
    }
    parse_http_response(&raw)
}

/// HTTPS request on a pooled keep-alive connection (Gemini path):
/// connect 4 s, read/write 10 s, system proxy honoured, dead pooled
/// connections evicted so the caller's retry gets a fresh one.
pub fn https_request_pooled(
    method: &str,
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<HttpResponse, String> {
    https_request_pooled_timeout(
        method,
        host,
        path_and_query,
        headers,
        body,
        Duration::from_secs(10),
    )
}

/// Pooled HTTPS with a caller deadline budget (1.0.41 Gemini total
/// deadline): `budget` bounds connect (capped 4 s) and read/write,
/// including on a REUSED pooled socket whose timeouts are reset to
/// this attempt's budget instead of a previous call's.
pub fn https_request_pooled_timeout(
    method: &str,
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    budget: Duration,
) -> Result<HttpResponse, String> {
    let budget = budget.max(Duration::from_millis(200));
    let mut io = {
        let mut pool = poison_lock(&HTTPS_POOL);
        pool.get_or_insert_with(HashMap::new).remove(host)
    };
    // Split the budget so connect + read together stay inside it
    // (1.0.41): a fresh socket gets connect<=budget/2 and the
    // remainder for TLS+response; a reused pooled socket gets
    // the whole budget for read/write.
    let connect_cap = (budget / 2).min(Duration::from_secs(3));
    let pooled = io.is_some();
    if io.is_none() {
        io = Some(tls_connect_timed(
            host,
            connect_cap,
            budget
                .saturating_sub(connect_cap)
                .max(Duration::from_millis(200)),
        )?);
    }
    let mut io = io.unwrap();
    if pooled {
        io.get_mut().set_read_timeout(Some(budget)).ok();
        io.get_mut().set_write_timeout(Some(budget)).ok();
    }
    let mut hdrs: Vec<(String, String)> = headers.to_vec();
    hdrs.push(("Connection".into(), "keep-alive".into()));
    let result = write_request(&mut io, method, host, path_and_query, &hdrs, body)
        .and_then(|_| read_http_response_framed(&mut io));
    match result {
        Ok(resp) => {
            let close = resp
                .headers
                .get("connection")
                .map(|v| v.to_lowercase().contains("close"))
                .unwrap_or(false);
            if !close {
                let mut pool = poison_lock(&HTTPS_POOL);
                pool.get_or_insert_with(HashMap::new).insert(host.to_string(), io);
            }
            Ok(resp)
        }
        Err(e) => Err(e), // evicted: not returned to pool
    }
}

pub struct DownloadOutcome {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub bytes_written: u64,
}

/// Stream an HTTPS GET body to `out` without buffering it in memory.
/// Only a 200 body is written; redirects/errors return status+headers
/// so the caller can follow `Location`. `max_bytes` is a hard cap:
/// exceeding it (declared Content-Length or actual bytes) is an error
/// naming the cap, and the caller must discard the partial output.
pub fn https_download(
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    max_bytes: u64,
    out: &mut dyn Write,
) -> Result<DownloadOutcome, String> {
    let io = tls_connect(host)?;
    let mut reader = BufReader::with_capacity(64 * 1024, io);
    write_request(reader.get_mut(), "GET", host, path_and_query, headers, None)?;
    // Read header block (bounded).
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = reader
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("Reading download headers failed: {e}"))?;
        if n == 0 {
            return Err("Download connection closed before headers".into());
        }
        head.extend_from_slice(&line);
        if head.len() > 64 * 1024 {
            return Err("Download response headers too large".into());
        }
        if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
            break;
        }
    }
    let head_text = String::from_utf8_lossy(&head).to_string();
    let mut lines = head_text.lines();
    let status: u16 = lines
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Download sent an invalid HTTP status")?;
    let mut resp_headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            resp_headers.insert(k.trim().to_lowercase(), v.trim().to_owned());
        }
    }
    if status != 200 {
        return Ok(DownloadOutcome { status, headers: resp_headers, bytes_written: 0 });
    }
    let written = stream_body(&mut reader, &resp_headers, max_bytes, out)?;
    Ok(DownloadOutcome { status, headers: resp_headers, bytes_written: written })
}

/// Copy an HTTP body (Content-Length, chunked, or read-to-EOF) to
/// `out` in bounded chunks, enforcing `max_bytes`.
fn stream_body<R: BufRead>(
    reader: &mut R,
    headers: &HashMap<String, String>,
    max_bytes: u64,
    out: &mut dyn Write,
) -> Result<u64, String> {
    let mut written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    let mut push = |chunk: &[u8], written: &mut u64, out: &mut dyn Write| -> Result<(), String> {
        if *written + chunk.len() as u64 > max_bytes {
            return Err(format!(
                "download exceeds the {} MiB safety cap; refusing",
                max_bytes / (1024 * 1024)
            ));
        }
        out.write_all(chunk)
            .map_err(|e| format!("Writing download failed: {e}"))?;
        *written += chunk.len() as u64;
        Ok(())
    };
    if headers
        .get("transfer-encoding")
        .map(|v| v.contains("chunked"))
        .unwrap_or(false)
    {
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).map_err(|e| format!("Reading download failed: {e}"))? == 0 {
                return Err("Download ended inside a chunk header".into());
            }
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16)
                .map_err(|_| "Download sent an invalid chunk size")?;
            if size == 0 {
                break;
            }
            let mut remaining = size;
            while remaining > 0 {
                let want = remaining.min(buf.len());
                let n = reader
                    .read(&mut buf[..want])
                    .map_err(|e| format!("Reading download failed: {e}"))?;
                if n == 0 {
                    return Err("Download ended early (truncated chunk)".into());
                }
                push(&buf[..n], &mut written, out)?;
                remaining -= n;
            }
            // trailing CRLF after each chunk
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).map_err(|_| "Download ended after a chunk")?;
        }
        return Ok(written);
    }
    if let Some(len) = headers.get("content-length").and_then(|v| v.parse::<u64>().ok()) {
        if len > max_bytes {
            return Err(format!(
                "download is {} MiB, over the {} MiB safety cap; refusing",
                len / (1024 * 1024),
                max_bytes / (1024 * 1024)
            ));
        }
        let mut remaining = len;
        while remaining > 0 {
            let want = (remaining as usize).min(buf.len());
            let n = reader
                .read(&mut buf[..want])
                .map_err(|e| format!("Reading download failed: {e}"))?;
            if n == 0 {
                return Err(format!(
                    "Download ended early: got {written} of {len} bytes"
                ));
            }
            push(&buf[..n], &mut written, out)?;
            remaining -= n as u64;
        }
        return Ok(written);
    }
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Reading download failed: {e}"))?;
        if n == 0 {
            break;
        }
        push(&buf[..n], &mut written, out)?;
    }
    Ok(written)
}

fn parse_http_response(raw: &[u8]) -> Result<HttpResponse, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Platform sent an invalid HTTP response")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Platform sent an invalid HTTP status")?;
    let mut headers = HashMap::new();
    let mut set_cookies = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim().to_owned();
            if k == "set-cookie" {
                set_cookies.push(v.clone());
            }
            headers.insert(k, v);
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if headers
        .get("transfer-encoding")
        .map(|v| v.contains("chunked"))
        .unwrap_or(false)
    {
        body = decode_chunked(&body);
    }
    Ok(HttpResponse {
        status,
        headers,
        set_cookies,
        body,
    })
}

fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(nl) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = String::from_utf8_lossy(&data[pos..pos + nl]).to_string();
        let Ok(size) = usize::from_str_radix(size_str.trim().split(';').next().unwrap_or(""), 16)
        else {
            break;
        };
        pos += nl + 2;
        if size == 0 {
            break;
        }
        let end = (pos + size).min(data.len());
        out.extend_from_slice(&data[pos..end]);
        pos = end + 2;
    }
    out
}

pub fn absorb_set_cookies(session: &mut Session, resp: &HttpResponse) {
    for sc in &resp.set_cookies {
        if let Some(pair) = sc.split(';').next() {
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim();
                if !k.is_empty() && !v.trim().is_empty() {
                    session.cookies.insert(k.to_owned(), v.trim().to_owned());
                }
            }
        }
    }
}

// ---------- generic protobuf wire decoding ----------

#[derive(Clone, Debug)]
pub enum ProtoValue {
    Varint(u64),
    Bytes(Vec<u8>),
    Fixed32(u32),
    Fixed64(u64),
}

pub fn proto_decode(data: &[u8]) -> Vec<(u32, ProtoValue)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    fn varint(data: &[u8], pos: &mut usize) -> Option<u64> {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            if *pos >= data.len() || shift >= 64 {
                return None;
            }
            let b = data[*pos];
            *pos += 1;
            result |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Some(result);
            }
            shift += 7;
        }
    }
    while pos < data.len() {
        let Some(tag) = varint(data, &mut pos) else {
            break;
        };
        let field = (tag >> 3) as u32;
        let wire = tag & 7;
        if field == 0 {
            break;
        }
        match wire {
            0 => match varint(data, &mut pos) {
                Some(v) => out.push((field, ProtoValue::Varint(v))),
                None => break,
            },
            2 => {
                let Some(len) = varint(data, &mut pos) else {
                    break;
                };
                let len = len as usize;
                if pos + len > data.len() {
                    break;
                }
                out.push((field, ProtoValue::Bytes(data[pos..pos + len].to_vec())));
                pos += len;
            }
            5 => {
                if pos + 4 > data.len() {
                    break;
                }
                out.push((
                    field,
                    ProtoValue::Fixed32(u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap())),
                ));
                pos += 4;
            }
            1 => {
                if pos + 8 > data.len() {
                    break;
                }
                out.push((
                    field,
                    ProtoValue::Fixed64(u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap())),
                ));
                pos += 8;
            }
            _ => break,
        }
    }
    out
}

pub fn proto_string(fields: &[(u32, ProtoValue)], field: u32) -> Option<String> {
    fields.iter().find_map(|(f, v)| {
        if *f == field {
            if let ProtoValue::Bytes(b) = v {
                return String::from_utf8(b.clone()).ok();
            }
        }
        None
    })
}
pub fn proto_varint(fields: &[(u32, ProtoValue)], field: u32) -> Option<u64> {
    fields.iter().find_map(|(f, v)| {
        if *f == field {
            if let ProtoValue::Varint(n) = v {
                return Some(*n);
            }
        }
        None
    })
}
pub fn proto_bytes<'a>(fields: &'a [(u32, ProtoValue)], field: u32) -> Option<&'a [u8]> {
    fields.iter().find_map(|(f, v)| {
        if *f == field {
            if let ProtoValue::Bytes(b) = v {
                return Some(b.as_slice());
            }
        }
        None
    })
}

pub fn proto_encode_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    encode_varint(out, ((field as u64) << 3) | 0);
    encode_varint(out, value);
}
pub fn proto_encode_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    encode_varint(out, ((field as u64) << 3) | 2);
    encode_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}
fn encode_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn social_kind_share_vs_follow() {
        // displayText guidance key mentioning share -> share.
        let mut body = Vec::new();
        proto_encode_bytes_field(&mut body, 1, b"pm_mt_guidance_share");
        assert_eq!(social_kind(&body), "share");
        let mut body2 = Vec::new();
        proto_encode_bytes_field(&mut body2, 1, b"pm_mt_guidance_follow");
        assert_eq!(social_kind(&body2), "follow");
    }

    #[test]
    fn euler_fetch_builds_ws_url() {
        let mut body = Vec::new();
        proto_encode_bytes_field(&mut body, 2, b"12345");
        proto_encode_bytes_field(&mut body, 5, b"ext-abc");
        // Real ProtoMessageFetchResult fields: 7 route_params map,
        // 10 push_server (8 is heartbeat_duration, NOT the URL --
        // the old fixture invented that and hid the HTTP 200 bug).
        let mut route = Vec::new();
        proto_encode_bytes_field(&mut route, 1, b"wrss");
        proto_encode_bytes_field(&mut route, 2, b"route-val");
        proto_encode_bytes_field(&mut body, 7, &route);
        proto_encode_bytes_field(&mut body, 10, b"wss://webcast-ws.example.com/ws");
        let url = build_ws_url_from_fetch(&body, "999").unwrap();
        assert!(url.starts_with("wss://webcast-ws.example.com/ws?aid=1988"), "{url}");
        for needle in [
            "app_name=tiktok_web", "identity=audience", "live_id=12",
            "version_code=180800", "wrss=route-val", "compress=gzip",
            "room_id=999", "cursor=12345", "internal_ext=ext-abc",
            "resp_content_type=protobuf",
        ] {
            assert!(url.contains(needle), "missing {needle}: {url}");
        }
        assert!(url.ends_with("&version_code=270000"), "{url}");
        // No cursor / no push_server = error, never a guessed URL.
        let mut bare = Vec::new();
        proto_encode_bytes_field(&mut bare, 10, b"wss://x.example/ws");
        assert_eq!(build_ws_url_from_fetch(&bare, "999"), None);
    }

    #[test]
    fn push_frames_match_connector_shape() {
        // payload_type field 7, payload 8, encoding 6="pb"
        let enter = super::enter_room_frame(999);
        let f = super::proto_decode(&enter);
        assert_eq!(super::proto_string(&f, 7).as_deref(), Some("im_enter_room"));
        assert_eq!(super::proto_string(&f, 6).as_deref(), Some("pb"));
        let payload = super::proto_decode(super::proto_bytes(&f, 8).unwrap());
        assert_eq!(super::proto_varint(&payload, 1), Some(999));
        assert_eq!(super::proto_varint(&payload, 4), Some(12));
        assert_eq!(super::proto_string(&payload, 5).as_deref(), Some("audience"));
        let hb = super::heartbeat_frame(999, 3);
        let hf = super::proto_decode(&hb);
        assert_eq!(super::proto_string(&hf, 7).as_deref(), Some("hb"));
        let hp = super::proto_decode(super::proto_bytes(&hf, 8).unwrap());
        assert_eq!(super::proto_varint(&hp, 2), Some(3));
    }

    #[test]
    fn live_seq_cursor_survives_ring_cap() {
        let feed = super::LiveFeed::new();
        for i in 0..305 {
            feed.push("chat", "u", &format!("m{i}"));
        }
        let st = poison_lock(&feed.state);
        assert_eq!(st.events.len(), 300);
        let fresh: Vec<u64> = st
            .events
            .iter()
            .filter(|e| e.seq > 300)
            .map(|e| e.seq)
            .collect();
        assert_eq!(fresh, vec![301, 302, 303, 304, 305]);
    }

    #[test]
    fn im_fetch_refusal_is_exact_and_fatal() {
        // Ximena's real LIVE 2026-12-26: HTTP 200, 0 bytes.
        let e = super::im_fetch_refusal("7300000000000000000", 200, "-", &[]);
        assert!(e.contains("im/fetch HTTP 200, 0 bytes"));
        assert!(!e.contains("7300000000000000000"), "room id must never be displayed");
        assert!(e.contains("request signing"));
        assert!(e.contains("LIVE/stream kamu tetap jalan"));
        // Deterministic refusal: no reconnect spam.
        assert!(super::live_feed_error_is_fatal(&e));
        assert!(super::live_feed_error_is_fatal("HTTP 403"));
        assert!(!super::live_feed_error_is_fatal(
            "Websocket connect failed: timed out"
        ));
    }

    #[test]
    fn backoff_caps_at_30s() {
        assert_eq!(super::backoff_delay(1).as_secs(), 10);
        assert_eq!(super::backoff_delay(2).as_secs(), 20);
        assert_eq!(super::backoff_delay(3).as_secs(), 40);
        assert_eq!(super::backoff_delay(9).as_secs(), 60);
    }

    #[test]
    fn stream_body_content_length_over_8mib_and_cap() {
        // Regression 2026-12-26: 18.6 MiB installer hit the 8 MiB
        // platform JSON cap. Streaming path must accept >8 MiB under
        // its own 64 MiB cap and refuse over-cap honestly.
        let data = vec![7u8; 18 * 1024 * 1024 + 123];
        let mut headers = HashMap::new();
        headers.insert("content-length".to_string(), data.len().to_string());
        let mut out = Vec::new();
        let n = stream_body(&mut &data[..], &headers, 64 * 1024 * 1024, &mut out).unwrap();
        assert_eq!(n, data.len() as u64);
        assert_eq!(out, data);
        let mut out2 = Vec::new();
        let err = stream_body(&mut &data[..], &headers, 8 * 1024 * 1024, &mut out2).unwrap_err();
        assert!(err.contains("safety cap"), "{err}");
        assert!(out2.is_empty());
    }

    #[test]
    fn stream_body_chunked_and_truncated() {
        let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let mut headers = HashMap::new();
        headers.insert("transfer-encoding".to_string(), "chunked".to_string());
        let mut out = Vec::new();
        let n = stream_body(&mut &raw[..], &headers, 1024, &mut out).unwrap();
        assert_eq!(n, 11);
        assert_eq!(out, b"hello world");
        let mut h2 = HashMap::new();
        h2.insert("content-length".to_string(), "100".to_string());
        let mut out2 = Vec::new();
        assert!(stream_body(&mut &b"short"[..], &h2, 1024, &mut out2)
            .unwrap_err()
            .contains("ended early"));
    }

    use super::*;

    #[test]
    fn cookie_parse_and_protobuf_roundtrip() {
        let s = Session::from_cookie_header("sessionid=abc123; tt_csrf_token=xyz").unwrap();
        assert!(s.is_logged_in());
        assert!(Session::from_cookie_header("foo=bar").is_err());
        let mut buf = Vec::new();
        proto_encode_bytes_field(&mut buf, 3, b"hello chat");
        proto_encode_varint_field(&mut buf, 7, 12345);
        let fields = proto_decode(&buf);
        assert_eq!(proto_string(&fields, 3).as_deref(), Some("hello chat"));
        assert_eq!(proto_varint(&fields, 7), Some(12345));
    }

    #[test]
    fn qr_status_and_response_parse() {
        for (raw, want) in [
            ("new", QrStatus::New),
            ("scanned", QrStatus::Scanned),
            ("confirmed", QrStatus::Confirmed),
            ("success", QrStatus::Confirmed),
            ("expired", QrStatus::Expired),
            ("???", QrStatus::Unknown),
        ] {
            let json = serde_json::json!({"data": {"status": raw}});
            assert_eq!(parse_qr_status(&json), want, "{raw}");
        }
        // Real get_qrcode shape: qrcode_index_url, escaped slashes.
        let json = serde_json::json!({"data": {
            "token": "tok-fixture",
            "qrcode_index_url": "https:\\/\\/www.tiktok.com\\/login\\/qrcode?token=tok-fixture"
        }});
        let (token, url) = parse_qrcode_response(&json).unwrap();
        assert_eq!(token, "tok-fixture");
        assert_eq!(url, "https://www.tiktok.com/login/qrcode?token=tok-fixture");
        // Refusal surfaces the platform message, no fake QR.
        let json = serde_json::json!({"data": {}, "message": "verify failed"});
        assert!(parse_qrcode_response(&json)
            .unwrap_err()
            .contains("verify failed"));
    }

    #[test]
    fn room_response_user_room_id_and_string_status() {
        // Proven live shape 2026-12-26: roomId only at data.user.roomId.
        let json = serde_json::json!({"data": {
            "liveRoom": {"status": 2},
            "user": {"roomId": "7300000000000000001"}
        }, "message": "success"});
        assert_eq!(
            parse_room_response(&json, "someone").unwrap(),
            "7300000000000000001"
        );
        // Status as string, ended room.
        let json = serde_json::json!({"data": {
            "liveRoom": {"status": "4", "roomId": "123"},
            "user": {"roomId": "123"}
        }});
        assert!(parse_room_response(&json, "someone")
            .unwrap_err()
            .contains("not LIVE"));
        // String status live still resolves.
        let json = serde_json::json!({"data": {
            "liveRoom": {"status": "2"},
            "user": {"roomId": "456"}
        }});
        assert_eq!(parse_room_response(&json, "someone").unwrap(), "456");
        // 1.0.46: roomId present but not LIVE yet -> refuse, never
        // join a stale/recommended room.
        let json = serde_json::json!({"data": {
            "liveRoom": {"status": 0, "roomId": "789"},
            "user": {"roomId": "789", "uniqueId": "someone"}
        }});
        assert!(parse_room_response(&json, "someone")
            .unwrap_err()
            .contains("not LIVE"));
        // Response naming another account -> refuse their room.
        let json = serde_json::json!({"data": {
            "liveRoom": {"status": 2, "roomId": "999"},
            "user": {"roomId": "999", "uniqueId": "pcdiyofficial2"}
        }});
        assert!(parse_room_response(&json, "someone").is_err());
    }

    #[test]
    fn qr_error_code_7_is_rate_limited() {
        // Proven 2026-12-26 first-poll response (server AND laptop).
        let json = serde_json::json!({
            "message": "error",
            "data": {"error_code": 7,
                     "description": "Maximum number of attempts reached. Try again later."}
        });
        assert_eq!(
            parse_qr_status(&json),
            QrStatus::RateLimited(
                "Maximum number of attempts reached. Try again later.".into()
            )
        );
        // error_code as string also handled.
        let json = serde_json::json!({"data": {"error_code": "7"}});
        assert!(matches!(parse_qr_status(&json), QrStatus::RateLimited(_)));
    }

    #[test]
    fn session_values_never_in_qr_errors() {
        // Redaction: error strings built from platform JSON must not
        // echo cookie/session material we hold.
        let mut session = Session::default();
        session
            .cookies
            .insert("sessionid".into(), "super-secret-value".into());
        let json = serde_json::json!({"data": {}, "message": "nope"});
        let err = parse_qrcode_response(&json).unwrap_err();
        assert!(!err.contains("super-secret-value"));
        assert!(!format!("{:?}", session.username).contains("super-secret"));
    }

    #[test]
    fn qr_request_shape_matches_reference_interface() {
        // Regression 2026-12-26: error_code 7 even from residential
        // IP. Bare paths: only next+aid (+token on check), no SDK
        // params.
        assert_eq!(
            qr_get_qrcode_path(),
            "/passport/web/get_qrcode/?next=https%3A%2F%2Fwww.tiktok.com&aid=1459"
        );
        assert_eq!(
            qr_check_path("tok fixture"),
            "/passport/web/check_qrconnect/?next=https%3A%2F%2Fwww.tiktok.com&token=tok+fixture&aid=1459"
        );
        for path in [qr_get_qrcode_path(), &qr_check_path("t")] {
            assert!(!path.contains("account_sdk_source"));
            assert!(!path.contains("sdk_version"));
            assert!(!path.contains("language="));
        }
        // Check headers: ONLY ttwid+passport_csrf_token cookies in
        // order + CSRF header; no Referer/Origin/other cookies.
        let mut session = Session::default();
        for (k, v) in [
            ("msToken", "m"), ("tt_csrf_token", "t"),
            ("passport_csrf_token", "csrf-fixture"),
            ("ttwid", "ttwid-fixture"), ("sessionid", "s"),
        ] {
            session.cookies.insert(k.into(), v.into());
        }
        let headers = qr_check_headers(&session);
        assert_eq!(
            headers,
            vec![
                ("User-Agent".to_string(), QR_USER_AGENT.to_string()),
                ("Accept".to_string(), "application/json, text/javascript".to_string()),
                ("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string()),
                ("Cookie".to_string(),
                 "ttwid=ttwid-fixture; passport_csrf_token=csrf-fixture".to_string()),
                ("x-tt-passport-csrf-token".to_string(), "csrf-fixture".to_string()),
            ]
        );
        assert_eq!(QR_POLL_MS, 700);
    }


    #[test]
    fn qr_gate_locks_hand_rolled_qr_behind_cooldown() {
        // Regression 2026-12-26: user reached the hand-rolled QR
        // panel and burned attempts into "Maximum number of
        // attempts reached". After a rate-limit the gate must stay
        // locked for the full cooldown, across app restarts (the
        // deadline is persisted in the profile).
        let now = 1_700_000_000;
        assert_eq!(qr_gate(0, now), QrGate::Allowed);
        assert_eq!(qr_gate(now, now), QrGate::Allowed);
        let until = qr_cooldown_until(now, QR_RATE_LIMIT_COOLDOWN_SECS);
        assert_eq!(
            qr_gate(until, now),
            QrGate::CoolingDown { remaining_secs: 600 }
        );
        assert_eq!(
            qr_gate(until, now + 599),
            QrGate::CoolingDown { remaining_secs: 1 }
        );
        assert_eq!(qr_gate(until, now + 600), QrGate::Allowed);
        assert!(QR_RATE_LIMIT_COOLDOWN_SECS >= 600);
        assert!(QR_RETRY_COOLDOWN_SECS >= 60);
    }

    #[test]
    fn qr_without_csrf_is_never_shown() {
        // passport_csrf_token not issued => phone confirm refused;
        // showing/polling that QR only burns attempts.
        assert_eq!(qr_start_decision(true), QrStartDecision::AbortNoCsrf);
        assert_eq!(qr_start_decision(false), QrStartDecision::Show);
    }

    #[test]
    fn chunked_decode() {
        assert_eq!(
            decode_chunked(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"),
            b"Wikipedia"
        );
    }
}

// ---------- live feed (chat / gifts / follows / likes / viewers) ----------

#[derive(Clone, Debug)]
pub struct LiveEvent {
    /// Monotonic sequence; consumers cursor on this, not Vec length
    /// (ring is capped at 300, length stops growing).
    pub seq: u64,
    pub kind: String, // chat, gift, follow, like, join, system
    pub user: String,
    pub text: String,
    /// Real gift id for `kind == "gift"` events (0 = not a gift /
    /// unknown). Lets Viewer Wishes match gifts exactly instead of
    /// guessing from chat text.
    pub gift_id: u64,
    /// Repeat/combo count carried by the gift message (0 = n/a).
    pub gift_count: u64,
    /// Coin/diamond value per gift when known from the room gift
    /// catalog (0 = unknown; never invented).
    pub diamond_count: u64,
    /// Viewer profile-photo URL when the event carries one.
    pub avatar_url: String,
    /// Real gift name when known ("" = unknown, never invented).
    pub gift_name: String,
    /// True when this event came from the initial history batch
    /// of a (re)connect, not from the live stream (1.0.41).
    /// Consumers that react (Adi AI co-host, TTS, alerts, gift
    /// goal) MUST skip history events; the feed panel may show
    /// them. History is never forwarded as a fresh event.
    pub history: bool,
}

impl LiveEvent {
    /// Gift-goal coins this event may add (1.0.41): unknown
    /// diamond value (0) or history adds ZERO — never invent
    /// 1 coin per gift.
    pub fn goal_coins(&self) -> u64 {
        if self.history || self.kind != "gift" {
            0
        } else {
            self.diamond_count
                .saturating_mul(self.gift_count.max(1))
        }
    }
}

#[derive(Default)]
pub struct LiveState {
    /// Recent event keys for dedupe (kind|user|text) with arrival
    /// time: the same event can arrive via initial batch + live
    /// websocket, or two overlapping connections (Ximena 00:39:
    /// chat/share/join all doubled in the feed).
    pub recent_keys: Vec<(String, std::time::Instant)>,
    pub events: Vec<LiveEvent>,
    pub next_seq: u64,
    pub viewers: u64,
    pub likes: u64,
    pub connected: bool,
    pub room_id: String,
    pub status: String,
}

#[derive(Clone, Default)]
pub struct LiveFeed {
    pub state: Arc<std::sync::Mutex<LiveState>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    generation: Arc<std::sync::atomic::AtomicU64>,
}
impl LiveFeed {
    pub fn new() -> Self {
        Self::default()
    }
    fn is_duplicate(st: &mut LiveState, kind: &str, user: &str, text: &str) -> bool {
        if matches!(kind, "system" | "like") {
            return false;
        }
        let key = format!("{kind}|{}|{}", user.to_ascii_lowercase(), text.trim().to_ascii_lowercase());
        let now = std::time::Instant::now();
        st.recent_keys.retain(|(_, at)| now.duration_since(*at) < std::time::Duration::from_secs(15));
        if st.recent_keys.iter().any(|(k, _)| *k == key) {
            return true;
        }
        st.recent_keys.push((key, now));
        false
    }
    fn push_inner(
        &self,
        kind: &str,
        user: &str,
        text: &str,
        history: bool,
    ) -> Option<u64> {
        let mut st = poison_lock(&self.state);
        if Self::is_duplicate(&mut st, kind, user, text) {
            return None;
        }
        st.next_seq += 1;
        let seq = st.next_seq;
        st.events.push(LiveEvent {
            seq,
            kind: kind.into(),
            user: user.into(),
            text: text.into(),
            gift_id: 0,
            gift_count: 0,
            diamond_count: 0,
            avatar_url: String::new(),
            gift_name: String::new(),
            history,
        });
        if st.events.len() > 300 {
            let excess = st.events.len() - 300;
            st.events.drain(..excess);
        }
        Some(seq)
    }
    pub fn push(&self, kind: &str, user: &str, text: &str) {
        let _ = self.push_inner(kind, user, text, false);
    }
    /// Push and return the new event's seq (`None` when deduped),
    /// so callers mutate exactly that event (1.0.41).
    pub fn push_seq(&self, kind: &str, user: &str, text: &str) -> Option<u64> {
        self.push_inner(kind, user, text, false)
    }
    /// Initial-history variant: flagged `history`, never fresh.
    pub fn push_history(&self, kind: &str, user: &str, text: &str) -> Option<u64> {
        self.push_inner(kind, user, text, true)
    }
    fn mutate_seq(&self, seq: u64, f: impl FnOnce(&mut LiveEvent)) {
        let mut st = poison_lock(&self.state);
        if let Some(e) = st.events.iter_mut().find(|e| e.seq == seq) {
            f(e);
        }
    }
    pub fn push_with_avatar(&self, kind: &str, user: &str, text: &str, avatar_url: &str) {
        self.push_with_avatar_history(kind, user, text, avatar_url, false);
    }
    pub fn push_with_avatar_history(
        &self,
        kind: &str,
        user: &str,
        text: &str,
        avatar_url: &str,
        history: bool,
    ) {
        // Dedupe returns None: the PREVIOUS event must not be
        // mutated with this duplicate's avatar (1.0.41).
        if let Some(seq) = self.push_inner(kind, user, text, history) {
            if !avatar_url.is_empty() {
                let avatar_url = avatar_url.to_string();
                self.mutate_seq(seq, |e| e.avatar_url = avatar_url);
            }
        }
    }
    /// Record a real gift event with its platform gift id/count so
    /// Viewer Wishes and Alert Box can match on ids, not text.
    pub fn push_gift_full(&self, user: &str, gift_id: u64, gift_count: u64, diamond_count: u64, gift_name: &str, avatar_url: &str) {
        self.push_gift_full_history(user, gift_id, gift_count, diamond_count, gift_name, avatar_url, false);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn push_gift_full_history(
        &self,
        user: &str,
        gift_id: u64,
        gift_count: u64,
        diamond_count: u64,
        gift_name: &str,
        avatar_url: &str,
        history: bool,
    ) {
        // Only the event this call actually inserted (by seq) is
        // enriched; a deduped gift touches nothing (1.0.41).
        if let Some(seq) =
            self.push_gift_inner(user, gift_id, gift_count, diamond_count, history)
        {
            let gift_name = gift_name.to_string();
            let avatar_url = avatar_url.to_string();
            self.mutate_seq(seq, |e| {
                if !gift_name.is_empty() {
                    e.text = format!("sent {gift_name} x{}", gift_count.max(1));
                    e.gift_name = gift_name;
                }
                if !avatar_url.is_empty() {
                    e.avatar_url = avatar_url;
                }
            });
        }
    }
    pub fn push_gift(&self, user: &str, gift_id: u64, gift_count: u64, diamond_count: u64) {
        let _ = self.push_gift_inner(user, gift_id, gift_count, diamond_count, false);
    }
    /// Gift push returning the inserted seq (`None` = deduped).
    pub fn push_gift_seq(
        &self,
        user: &str,
        gift_id: u64,
        gift_count: u64,
        diamond_count: u64,
    ) -> Option<u64> {
        self.push_gift_inner(user, gift_id, gift_count, diamond_count, false)
    }
    fn push_gift_inner(
        &self,
        user: &str,
        gift_id: u64,
        gift_count: u64,
        diamond_count: u64,
        history: bool,
    ) -> Option<u64> {
        let mut st = poison_lock(&self.state);
        if Self::is_duplicate(&mut st, "gift", user, &format!("{gift_id}x{gift_count}")) {
            return None;
        }
        st.next_seq += 1;
        let seq = st.next_seq;
        st.events.push(LiveEvent {
            seq,
            kind: "gift".into(),
            user: user.into(),
            text: format!("sent gift #{gift_id} x{}", gift_count.max(1)),
            gift_id,
            gift_count: gift_count.max(1),
            diamond_count,
            avatar_url: String::new(),
            gift_name: String::new(),
            history,
        });
        if st.events.len() > 300 {
            let excess = st.events.len() - 300;
            st.events.drain(..excess);
        }
        Some(seq)
    }
    pub fn disconnect(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut st = poison_lock(&self.state);
        st.connected = false;
        st.status = "Disconnected".into();
        // 1.0.46 clean stop: forget the room so a later connect
        // can never silently rejoin this (possibly ended or
        // someone else's) room as the known-room fallback.
        st.room_id.clear();
    }
    /// Connect to the live room of `username` (own account) and stream
    /// chat/gift/follow/like/viewer events over the webcast websocket.
    pub fn connect(&self, session: Session, username: String) {
        let known = poison_lock(&self.state).room_id.clone();
        self.connect_room(session, username, known);
    }

    /// Connect, preferring a room id we already know (from
    /// Create LIVE Room) over re-resolving it by username.
    pub fn connect_room(&self, session: Session, username: String, known_room_id: String) {
        // Generation guard: a rapid disconnect->connect must not revive
        // the old thread; only the newest generation may push events.
        let gen = self
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        self.stop.store(false, std::sync::atomic::Ordering::SeqCst);
        let feed = self.clone();
        std::thread::spawn(move || {
            let alive = |feed: &LiveFeed| {
                feed.generation.load(std::sync::atomic::Ordering::SeqCst) == gen
                    && !feed.stop.load(std::sync::atomic::Ordering::SeqCst)
            };
            feed.push(
                "system",
                "",
                &format!("Connecting to @{username} live room..."),
            );
            let mut attempt: u32 = 0;
            loop {
                if !alive(&feed) {
                    return;
                }
                // Connector technique (AdiLive/teddytravolta): room id is
                // resolved fresh from the username every connect. A room
                // id remembered from Create LIVE Room can be a previous
                // LIVE's room; signing that room makes the ws upgrade
                // answer HTTP 200 (refused) -- proven 2026-12-26.
                let resolved = resolve_room_id(&session, &username).or_else(|e| {
                    // 1.0.46: never fall back to a remembered room
                    // when the platform says we are not LIVE -- that
                    // stale room is how another room's comments
                    // kept arriving before our LIVE appeared. The
                    // known room only covers transient resolve
                    // failures (network), not not-live answers.
                    if known_room_id.trim().is_empty()
                        || known_room_id == "0"
                        || live_feed_error_is_fatal(&e)
                    {
                        Err(e)
                    } else {
                        Ok(known_room_id.clone())
                    }
                });
                let result: Result<WsExit, (String, bool)> = match resolved {
                    Ok(room_id) => {
                        {
                            let mut st = poison_lock(&feed.state);
                            st.room_id = room_id.clone();
                            st.status = "Room found, opening event stream...".into();
                        }
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            run_webcast_ws(&feed, &session, &room_id)
                        })) {
                            Ok(r) => r,
                            Err(_) => Err((
                                "Live event thread panicked; reconnecting".into(),
                                false,
                            )),
                        }
                    }
                    Err(e) => Err((e, false)),
                };
                if !alive(&feed) {
                    return;
                }
                // 1.0.41: a clean websocket close reconnects too
                // (only manual stop / fatal errors end the feed),
                // and a connection that proved stable (handshake +
                // first frame, or 20 s connected) resets the
                // attempt counter instead of marching to the cap
                // across unrelated drops hours apart.
                let (msg, stable, fatal) = match result {
                    Ok(exit) => (
                        "Live event stream closed".to_string(),
                        exit.stable,
                        false,
                    ),
                    Err((e, stable)) => {
                        let fatal = live_feed_error_is_fatal(&e);
                        (e, stable, fatal)
                    }
                };
                // 1.0.46: "not LIVE yet" right after Start is
                // normal while TikTok takes time to show the LIVE.
                // Wait and re-resolve our own room every 5 s (up to
                // ~2 min) instead of joining a remembered room or
                // giving up before the LIVE appears.
                let not_live_yet = {
                    let l = msg.to_lowercase();
                    l.contains("not live") || l.contains("no live room")
                };
                let decision = if not_live_yet && attempt < 24 {
                    Some((attempt + 1, std::time::Duration::from_secs(5)))
                } else {
                    feed_reconnect_decision(attempt, stable, fatal)
                };
                match decision {
                    None => {
                        {
                            let mut st = poison_lock(&feed.state);
                            st.connected = false;
                            st.status = msg.clone();
                        }
                        feed.push(
                            "system",
                            "",
                            &format!("Live event stream ended: {msg}"),
                        );
                        return;
                    }
                    Some((next_attempt, delay)) => {
                        attempt = next_attempt;
                        {
                            let mut st = poison_lock(&feed.state);
                            st.connected = false;
                            st.status = msg.clone();
                        }
                        feed.push(
                            "system",
                            "",
                            &format!(
                                "Live stream dropped ({msg}); reconnecting in {}s...",
                                delay.as_secs()
                            ),
                        );
                        let until = std::time::Instant::now() + delay;
                        while std::time::Instant::now() < until {
                            if !alive(&feed) {
                                return;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(200));
                        }
                    }
                }
            }
        });
    }
}

/// Reconnect backoff: 1,2,4,... capped 30s (deterministic, tested).
pub fn backoff_delay(attempt: u32) -> std::time::Duration {
    // teddytravolta reconnect: 10s doubling to 60s cap (signed
    // URLs expire ~30s, so every retry re-signs from scratch).
    let secs = (10u64 << attempt.saturating_sub(1).min(3)).min(60);
    std::time::Duration::from_secs(secs)
}

/// How one websocket session ended (1.0.41). `stable` = handshake
/// succeeded and at least one real frame arrived (or the socket
/// stayed connected 20 s+), so the reconnect attempt counter
/// resets instead of accumulating across unrelated drops.
#[derive(Clone, Copy, Debug, Default)]
pub struct WsExit {
    pub stable: bool,
}

/// Reconnect decision (1.0.41), pure + tested: fatal errors stop;
/// a stable session resets attempts to 1; clean closes reconnect
/// like drops; more than 8 consecutive unstable failures stop.
pub fn feed_reconnect_decision(
    attempt: u32,
    stable: bool,
    fatal: bool,
) -> Option<(u32, std::time::Duration)> {
    if fatal {
        return None;
    }
    let next = if stable { 1 } else { attempt + 1 };
    if next > 8 {
        None
    } else {
        Some((next, backoff_delay(next)))
    }
}

fn auth_headers(session: &Session) -> Vec<(String, String)> {
    vec![
        ("Cookie".into(), session.cookie_header()),
        ("Referer".into(), "https://www.tiktok.com/".into()),
    ]
}

pub fn resolve_room_id(session: &Session, username: &str) -> Result<String, String> {
    let user = username.trim().trim_start_matches('@');
    if user.is_empty() {
        return Err("Sign in first so AdiStudio knows your username.".into());
    }
    let path = format!(
        "/api-live/user/room/?aid=1988&app_language=en&app_name=tiktok_web&browser_language=en-US&browser_name=Mozilla&browser_platform=Win32&browser_version=5.0&channel=tiktok_web&cookie_enabled=true&device_platform=web_pc&focus_state=true&from_page=user&history_len=2&is_fullscreen=false&is_page_visible=true&language=en&os=windows&priority_region=&referer=&region=ID&screen_height=1080&screen_width=1920&sourceType=54&tz_name=Asia%2FJakarta&uniqueId={user}&webcast_language=en"
    );
    let resp = https_request("GET", "www.tiktok.com", &path, &auth_headers(session), None)?;
    let json = resp.json()?;
    parse_room_response(&json, user)
}

/// Parse api-live/user/room response. Proven live shape 2026-12-26:
/// liveRoom.status=2 and roomId ONLY at data.user.roomId; status may
/// arrive as a string ("2"/"4").
pub fn parse_room_response(json: &serde_json::Value, user: &str) -> Result<String, String> {
    let data = &json["data"];
    let room_id = data["liveRoom"]["roomId"]
        .as_str()
        .or_else(|| data["roomId"].as_str())
        .or_else(|| data["liveRoom"]["id"].as_str())
        .or_else(|| data["user"]["roomId"].as_str())
        .unwrap_or("")
        .to_owned();
    let status = data["liveRoom"]["status"]
        .as_i64()
        .or_else(|| {
            data["liveRoom"]["status"]
                .as_str()
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(0);
    if room_id.is_empty() || room_id == "0" {
        return Err(format!(
            "No live room for @{user} yet. Start LIVE first (Manage Broadcast), then connect Live Feed. Platform said: {}",
            json["message"].as_str().unwrap_or("no room")
        ));
    }
    // 1.0.46 own-room only: if the response names a different
    // account, never join that room -- comments from someone
    // else's LIVE must not reach Pak Guru.
    let resp_user = data["user"]["uniqueId"]
        .as_str()
        .or_else(|| data["user"]["unique_id"].as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches('@');
    if !resp_user.is_empty() && !resp_user.eq_ignore_ascii_case(user) {
        return Err(format!(
            "No live room for @{user} yet (platform answered for another account). Start LIVE first, then connect Live Feed."
        ));
    }
    // Status 2 = LIVE now (proven shape). Any other status with a
    // roomId is a not-yet/ended room: joining it can land in a
    // stale or recommended room, so refuse instead.
    if status != 2 {
        return Err(format!("@{user} is not LIVE right now (room status {status})."));
    }
    Ok(room_id)
}

/// Errors retrying cannot heal: auth, not-live, and the
/// signing-protected im/fetch refusal (HTTP 200, empty body,
/// proven on Ximena's LIVE 2026-12-26). Retrying those only
/// spams the feed with "reconnecting in 1s/2s/4s...".
pub fn live_feed_error_is_fatal(e: &str) -> bool {
    let l = e.to_lowercase();
    e.contains("401")
        || e.contains("403")
        || l.contains("not live")
        || l.contains("no live room")
        || l.contains("im/fetch")
        || l.contains("request signing")
}

/// Exact, untruncated im/fetch refusal for the feed/status.
/// Never includes cookies or stream keys.
pub fn im_fetch_refusal(room_id: &str, status: u16, content_type: &str, body: &[u8]) -> String {
    let preview: String = String::from_utf8_lossy(body)
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect();
    let preview = if preview.trim().is_empty() {
        "empty body".to_string()
    } else {
        format!("body starts: {preview}")
    };
    format!(
        "Chat Live Feed tidak tersambung: platform menolak membuka stream chat (im/fetch HTTP {status}, {} bytes, content-type {content_type}, {preview}). Endpoint ini butuh request signing yang tidak bisa dibuat AdiStudio secara clean-room, jadi chat/gift tidak bisa dibaca dari sini dan tidak ditampilkan palsu. LIVE/stream kamu tetap jalan; pantau chat sementara dari HP/app resmi.",
        body.len()
    )
}


/// Technique ported from the MIT teddytravolta project (which uses
/// tiktok-live-connector): the webcast websocket URL is obtained
/// from the Euler Stream signing service with ONLY the room id --
/// the account session is never sent to the third party. The
/// response is the same ProtoMessageFetchResult protobuf; its
/// x-set-tt-cookie header carries the cookies for the ws handshake.
/// Attribution: klucilla/teddytravolta (MIT), isaackogan Euler Stream.
fn fetch_ws_url_euler(room_id: &str) -> Result<(String, String, Vec<Vec<u8>>, u64), String> {
    let path = format!(
        "/webcast/fetch/?client=ttlive-node&room_id={room_id}"
    );
    let resp = https_request(
        "GET",
        "tiktok.eulerstream.com",
        &path,
        &[("User-Agent".into(), USER_AGENT.into())],
        None,
    )?;
    if resp.status == 429 {
        return Err("Sign server rate limit reached. Try again later.".into());
    }
    if resp.status != 200 {
        return Err(format!(
            "Sign server refused (HTTP {}). Chat/gift cannot connect right now.",
            resp.status
        ));
    }
    let cookies = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-set-tt-cookie"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let parsed = parse_fetch_result(&resp.body);
    let ws_url = build_ws_url_from_fetch(&resp.body, room_id)
        .ok_or("Sign server response had no websocket URL")?;
    Ok((ws_url, cookies, parsed.messages, parsed.heartbeat_ms))
}

/// Default webcast ws query params, same set/values as
/// tiktok-live-connector DEFAULT_WS_CLIENT_PARAMS (the library
/// AdiLive/teddytravolta use). AdiStudio previously sent only
/// room_id/resp_content_type/cursor/internal_ext/route -- the
/// upgrade was refused with HTTP 200 on a real LIVE.
pub fn ws_client_params() -> Vec<(&'static str, &'static str)> {
    vec![
        ("aid", "1988"),
        ("app_language", "en"),
        ("app_name", "tiktok_web"),
        ("browser_language", "en-US"),
        ("browser_name", "Mozilla"),
        ("browser_online", "true"),
        ("browser_platform", "Win32"),
        ("browser_version", "5.0"),
        ("client_enter", "1"),
        ("cookie_enabled", "true"),
        ("device_platform", "web"),
        ("did_rule", "3"),
        ("heartbeat_duration", "0"),
        ("history_comment_count", "6"),
        ("identity", "audience"),
        ("last_rtt", "150"),
        ("live_id", "12"),
        ("resp_content_type", "protobuf"),
        ("screen_height", "1080"),
        ("screen_width", "1920"),
        ("sup_ws_ds_opt", "1"),
        ("tz_name", "Asia/Jakarta"),
        ("update_version_code", "2.0.0"),
        ("version_code", "180800"),
        ("webcast_language", "en"),
        ("ws_direct", "0"),
    ]
}

/// Parsed ProtoMessageFetchResult connection fields.
/// Field numbers confirmed against real responses:
/// 1 messages, 2 cursor, 5 internal_ext, 7 route_params (map),
/// 8 heartbeat_duration, 9 need_ack, 10 push_server.
pub struct FetchResult {
    pub cursor: String,
    pub internal_ext: String,
    pub route: Vec<(String, String)>,
    pub heartbeat_ms: u64,
    pub need_ack: bool,
    pub push_server: String,
    pub messages: Vec<Vec<u8>>,
}
pub fn parse_fetch_result(body: &[u8]) -> FetchResult {
    let mut r = FetchResult {
        cursor: String::new(),
        internal_ext: String::new(),
        route: Vec::new(),
        heartbeat_ms: 0,
        need_ack: false,
        push_server: String::new(),
        messages: Vec::new(),
    };
    for (f, v) in proto_decode(body) {
        match (f, v) {
            (1, ProtoValue::Bytes(b)) => r.messages.push(b),
            (2, ProtoValue::Bytes(b)) => r.cursor = String::from_utf8_lossy(&b).into_owned(),
            (5, ProtoValue::Bytes(b)) => {
                r.internal_ext = String::from_utf8_lossy(&b).into_owned()
            }
            (7, ProtoValue::Bytes(b)) => {
                let entry = proto_decode(&b);
                let k = proto_string(&entry, 1).unwrap_or_default();
                let val = proto_string(&entry, 2).unwrap_or_default();
                if !k.is_empty() {
                    r.route.push((k, val));
                }
            }
            (8, ProtoValue::Varint(n)) => r.heartbeat_ms = n,
            (9, ProtoValue::Varint(n)) => r.need_ack = n != 0,
            (10, ProtoValue::Bytes(b)) => {
                r.push_server = String::from_utf8_lossy(&b).into_owned()
            }
            _ => {}
        }
    }
    r
}

/// Build the webcast ws URL exactly like the connector:
/// push_server + DEFAULT_WS_CLIENT_PARAMS + dynamic params
/// (route_params, compress=gzip, room_id, internal_ext, cursor)
/// + append "&version_code=270000".
pub fn build_ws_url_from_fetch(body: &[u8], room_id: &str) -> Option<String> {
    let r = parse_fetch_result(body);
    if r.push_server.is_empty() || r.cursor.is_empty() {
        return None;
    }
    let mut params: Vec<(String, String)> = ws_client_params()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    for (k, v) in &r.route {
        params.push((k.clone(), v.clone()));
    }
    params.push(("compress".into(), "gzip".into()));
    params.push(("room_id".into(), room_id.to_string()));
    params.push(("internal_ext".into(), r.internal_ext.clone()));
    params.push(("cursor".into(), r.cursor.clone()));
    let query = params
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let sep = if r.push_server.contains('?') { "&" } else { "?" };
    Some(format!(
        "{}{sep}{query}&version_code=270000",
        r.push_server
    ))
}

/// Fetch webcast websocket URL + cursor via im/fetch (publicly
/// documented webcast protocol shape).
fn fetch_ws_url(session: &Session, room_id: &str) -> Result<(String, String, Vec<Vec<u8>>, u64), String> {
    // Euler signing first (teddytravolta technique, no session sent);
    // signed im/fetch with own session only as fallback.
    match fetch_ws_url_euler(room_id) {
        Ok(pair) => return Ok(pair),
        Err(euler_err) => {
            let _ = euler_err;
        }
    }
    let path = format!(
        "/webcast/im/fetch/?aid=1988&app_language=en&app_name=tiktok_web&browser_language=en-US&browser_name=Mozilla&browser_platform=Win32&channel=tiktok_web&cookie_enabled=true&device_platform=web_pc&history_comment_count=6&identity=audience&internal_ext=&is_fullscreen=false&is_page_visible=true&language=en&last_rtt=0&live_id=12&os=windows&priority_region=&region=ID&resp_content_type=protobuf&room_id={room_id}&screen_height=1080&screen_width=1920&tz_name=Asia%2FJakarta&webcast_language=en&webcast_sdk_version=1.3.0"
    );
    let resp = https_request(
        "GET",
        "webcast.tiktok.com",
        &path,
        &auth_headers(session),
        None,
    )?;
    if resp.status != 200 {
        return Err(format!(
            "Live event stream refused (HTTP {}). Session may be expired or protocol changed; sign in again.",
            resp.status
        ));
    }
    let parsed = parse_fetch_result(&resp.body);
    let ws_url = build_ws_url_from_fetch(&resp.body, room_id).unwrap_or_default();
    if ws_url.is_empty() {
        // Proven 2026-12-26 on a real LIVE: unsigned im/fetch
        // returns HTTP 200 with a 0-byte body (signing-protected).
        let ct = resp
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.as_str())
            .unwrap_or("-");
        return Err(im_fetch_refusal(room_id, resp.status, ct, &resp.body));
    }
    Ok((
        ws_url,
        session.cookie_header(),
        parsed.messages,
        parsed.heartbeat_ms,
    ))
}

fn run_webcast_ws(
    feed: &LiveFeed,
    session: &Session,
    room_id: &str,
) -> Result<WsExit, (String, bool)> {
    {
        let mut st = poison_lock(&feed.state);
        st.status = "Signing live event websocket (Euler)...".into();
    }
    let (ws_url, ws_cookies, initial_messages, heartbeat_ms) =
        fetch_ws_url(session, room_id).map_err(|e| (e, false))?;
    // parse wss://host/path?query
    let rest = ws_url.trim_start_matches("wss://");
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let tcp = TcpStream::connect((host, 443))
        .map_err(|e| (format!("Websocket connect failed: {e}"), false))?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| ("Invalid websocket host".to_string(), false))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| (format!("TLS failed: {e}"), false))?;
    let mut io = rustls::StreamOwned::new(conn, tcp);
    let key = base64_encode(&[7u8; 16]);
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: echo-protocol\r\nUser-Agent: {USER_AGENT}\r\nCookie: {}\r\n\r\n",
        ws_cookies
    );
    io.write_all(req.as_bytes())
        .map_err(|e| (e.to_string(), false))?;
    io.flush().ok();
    // read handshake headers
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
        match io.read(&mut byte) {
            Ok(0) => {
                return Err(("Websocket closed during handshake".into(), false))
            }
            Ok(_) => head.push(byte[0]),
            Err(e) => {
                return Err((format!("Websocket handshake failed: {e}"), false))
            }
        }
    }
    let head_text = String::from_utf8_lossy(&head).into_owned();
    if !head_text.lines().next().unwrap_or("").contains("101") {
        // TikTok puts the exact refusal reason in Handshake-Msg.
        let reason = head_text
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("handshake-msg") {
                    Some(v.trim().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        return Err((format!(
            "Live event websocket refused at handshake: {}{}",
            head_text.lines().next().unwrap_or(""),
            if reason.is_empty() {
                String::new()
            } else {
                format!(" ({reason})")
            }
        ), false));
    }
    let connected_at = std::time::Instant::now();
    let mut got_frame = false;
    {
        let mut st = poison_lock(&feed.state);
        st.connected = true;
        st.status = "Live Feed connected".into();
    }
    feed.push("system", "", "Live Feed connected.");
    // Initial batch from the signing response is HISTORY
    // (1.0.41): flagged as such so Adi AI/TTS/alerts never react
    // to it as fresh events. Then im_enter_room + hb.
    for msg in &initial_messages {
        dispatch_webcast_message(feed, msg, true);
    }
    let room_num: u64 = room_id.parse().unwrap_or(0);
    let _ = ws_write_frame(&mut io, 2, &enter_room_frame(room_num));
    let hb_interval = if heartbeat_ms >= 1000 {
        Duration::from_millis(heartbeat_ms)
    } else {
        Duration::from_secs(10)
    };
    let mut hb_seq: u64 = 0;
    let mut last_hb = std::time::Instant::now() - hb_interval;
    let mut last_frame = std::time::Instant::now();
    // frame loop with fragment reassembly (FIN in opcode 0x80 bit)
    let mut frag: Vec<u8> = Vec::new();
    let mut frag_opcode: u8 = 0;
    while !feed.stop.load(std::sync::atomic::Ordering::SeqCst) {
        let frame = ws_read_frame(&mut io).map_err(|e| {
            (
                e,
                got_frame || connected_at.elapsed() >= Duration::from_secs(20),
            )
        })?;
        let Some((raw_opcode, payload)) = frame else {
            break;
        };
        if last_hb.elapsed() >= hb_interval {
            hb_seq += 1;
            let _ = ws_write_frame(&mut io, 2, &heartbeat_frame(room_num, hb_seq));
            last_hb = std::time::Instant::now();
        }
        if last_frame.elapsed() > Duration::from_secs(35) {
            return Err((
                "Live event websocket silent 35s, reconnecting".into(),
                got_frame || connected_at.elapsed() >= Duration::from_secs(20),
            ));
        }
        if raw_opcode == 0xFF {
            continue;
        }
        last_frame = std::time::Instant::now();
        got_frame = true;
        let fin = raw_opcode & 0x80 != 0;
        let opcode = raw_opcode & 0x0f;
        match opcode {
            0 => {
                frag.extend_from_slice(&payload);
                if fin {
                    let full = std::mem::take(&mut frag);
                    if frag_opcode == 2 {
                        if let Some(ack) = handle_push_frame(feed, &full) {
                            let _ = ws_write_frame(&mut io, 2, &ack);
                        }
                    }
                    frag_opcode = 0;
                }
            }
            1 | 2 if !fin => {
                frag_opcode = opcode;
                frag = payload;
            }
            2 => {
                if let Some(ack) = handle_push_frame(feed, &payload) {
                    let _ = ws_write_frame(&mut io, 2, &ack);
                }
            }
            9 => {
                let _ = ws_write_frame(&mut io, 10, &payload);
            }
            8 => break,
            _ => {}
        }
    }
    // Clean close (or manual stop): caller reconnects unless the
    // feed was stopped; stable resets its attempt counter.
    Ok(WsExit {
        stable: got_frame || connected_at.elapsed() >= Duration::from_secs(20),
    })
}

pub(crate) fn ws_read_frame(io: &mut impl Read) -> Result<Option<(u8, Vec<u8>)>, String> {
    let mut h = [0u8; 2];
    match io.read_exact(&mut h) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        // Quiet chat is not a dead socket: sentinel opcode 0xFF lets the
        // caller send a heartbeat ping and keep reading.
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            return Ok(Some((0xFF, Vec::new())));
        }
        Err(e) => return Err(format!("Websocket read failed: {e}")),
    }
    let opcode = (h[0] & 0x0f) | if h[0] & 0x80 != 0 { 0x80 } else { 0 };
    let masked = h[1] & 0x80 != 0;
    let mut len = (h[1] & 0x7f) as u64;
    if len == 126 {
        let mut b = [0u8; 2];
        io.read_exact(&mut b).map_err(|e| e.to_string())?;
        len = u16::from_be_bytes(b) as u64;
    } else if len == 127 {
        let mut b = [0u8; 8];
        io.read_exact(&mut b).map_err(|e| e.to_string())?;
        len = u64::from_be_bytes(b);
    }
    if len > 16 * 1024 * 1024 {
        return Err("Websocket frame too large".into());
    }
    let mut mask = [0u8; 4];
    if masked {
        io.read_exact(&mut mask).map_err(|e| e.to_string())?;
    }
    let mut payload = vec![0u8; len as usize];
    io.read_exact(&mut payload).map_err(|e| e.to_string())?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok(Some((opcode, payload)))
}

pub(crate) fn ws_write_frame(io: &mut impl Write, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut out = vec![0x80 | opcode];
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    if payload.len() < 126 {
        out.push(0x80 | payload.len() as u8);
    } else if payload.len() < 65536 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        out.push(b ^ mask[i % 4]);
    }
    io.write_all(&out).map_err(|e| e.to_string())?;
    io.flush().ok();
    Ok(())
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 0xf) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// PushFrame: 2=payloadType, 8=payload. Payload (Response): 1=messages
/// repeated {1=type, 2=payload}. Message payloads parsed by type.
fn proto_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    proto_varint_raw(out, ((field as u64) << 3) | 0);
    proto_varint_raw(out, value);
}
fn proto_varint_raw(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let b = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}
fn proto_bytes_field(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    proto_varint_raw(out, ((field as u64) << 3) | 2);
    proto_varint_raw(out, data.len() as u64);
    out.extend_from_slice(data);
}
/// WebcastPushFrame: 6 payload_encoding="pb", 7 payload_type, 8 payload
/// (2 log_id for ack).
pub fn push_frame(payload_type: &str, payload: &[u8], log_id: u64) -> Vec<u8> {
    let mut out = Vec::new();
    if log_id != 0 {
        proto_varint_field(&mut out, 2, log_id);
    }
    proto_bytes_field(&mut out, 6, b"pb");
    proto_bytes_field(&mut out, 7, payload_type.as_bytes());
    proto_bytes_field(&mut out, 8, payload);
    out
}
/// WebcastImEnterRoomMessage: 1 room_id, 4 live_id=12,
/// 5 identity="audience", 6 cursor="".
pub fn enter_room_frame(room_id: u64) -> Vec<u8> {
    let mut payload = Vec::new();
    proto_varint_field(&mut payload, 1, room_id);
    proto_varint_field(&mut payload, 4, 12);
    proto_bytes_field(&mut payload, 5, b"audience");
    proto_bytes_field(&mut payload, 6, b"");
    push_frame("im_enter_room", &payload, 0)
}
/// HeartBeatMessage: 1 room_id, 2 send_packet_seq_id.
pub fn heartbeat_frame(room_id: u64, seq: u64) -> Vec<u8> {
    let mut payload = Vec::new();
    proto_varint_field(&mut payload, 1, room_id);
    proto_varint_field(&mut payload, 2, seq);
    push_frame("hb", &payload, 0)
}
fn dispatch_webcast_message(feed: &LiveFeed, msg: &[u8], history: bool) {
    let mf = proto_decode(msg);
    let Some(mtype) = proto_string(&mf, 1) else {
        return;
    };
    let Some(body) = proto_bytes(&mf, 2) else {
        return;
    };
    handle_live_message(feed, &mtype, body, history);
}
/// Returns an ack frame to send when the batch asks for one.
fn handle_push_frame(feed: &LiveFeed, data: &[u8]) -> Option<Vec<u8>> {
    let fields = proto_decode(data);
    // payload_type is field 7 (was wrongly read from field 2 = log_id,
    // so no msg frame ever dispatched).
    if proto_string(&fields, 7).as_deref() != Some("msg") {
        return None;
    }
    let log_id = proto_varint(&fields, 2).unwrap_or(0);
    let mut payload = proto_bytes(&fields, 8)?.to_vec();
    // compress_type=gzip header (field 5 entries) or gzip magic
    let gzipped = payload.starts_with(&[0x1f, 0x8b])
        || fields.iter().any(|(f, v)| {
            *f == 5
                && matches!(v, ProtoValue::Bytes(b) if String::from_utf8_lossy(b).contains("gzip"))
        });
    if gzipped {
        use std::io::Read as _;
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(&payload[..])
            .read_to_end(&mut out)
            .is_ok()
        {
            payload = out;
        }
    }
    let result = parse_fetch_result(&payload);
    for msg in &result.messages {
        dispatch_webcast_message(feed, msg, false);
    }
    if result.need_ack {
        let ack_payload = if result.internal_ext.is_empty() {
            b"-".to_vec()
        } else {
            result.internal_ext.into_bytes()
        };
        return Some(push_frame("ack", &ack_payload, log_id));
    }
    None
}

fn user_name(body_fields: &[(u32, ProtoValue)], field: u32) -> String {
    // User message: 2=nickname? 3=uniqueId (varies); collect strings
    if let Some(user) = proto_bytes(body_fields, field) {
        let uf = proto_decode(user);
        if let Some(n) = proto_string(&uf, 3) {
            if !n.is_empty() {
                return n;
            }
        }
        if let Some(n) = proto_string(&uf, 2) {
            if !n.is_empty() {
                return n;
            }
        }
    }
    "viewer".into()
}

/// "share" when the social message guidance key mentions sharing,
/// otherwise "follow" (displayText key technique).
pub fn social_kind(body: &[u8]) -> &'static str {
    fn scan(data: &[u8], depth: usize) -> bool {
        if depth > 4 {
            return false;
        }
        for (_, v) in proto_decode(data) {
            if let ProtoValue::Bytes(b) = v {
                if let Ok(text) = String::from_utf8(b.clone()) {
                    let lower = text.to_ascii_lowercase();
                    if lower.contains("share") && (lower.contains("guidance") || lower.contains("pm_mt") || lower.len() < 40) {
                        return true;
                    }
                }
                if scan(&b, depth + 1) {
                    return true;
                }
            }
        }
        false
    }
    if scan(body, 0) {
        "share"
    } else {
        "follow"
    }
}

/// Viewer profile-photo URL inside a User message: scan nested
/// strings for an https avatar CDN URL (avatarThumb url_list).
fn user_avatar(body_fields: &[(u32, ProtoValue)], field: u32) -> String {
    fn scan(data: &[u8], depth: usize) -> Option<String> {
        if depth > 5 { return None; }
        for (_, v) in proto_decode(data) {
            if let ProtoValue::Bytes(b) = v {
                if let Ok(t) = String::from_utf8(b.clone()) {
                    let t = t.trim();
                    if t.starts_with("https://") && (t.contains("avatar") || t.contains("tiktokcdn") || t.contains("muscdn")) {
                        return Some(t.to_string());
                    }
                }
                if let Some(u) = scan(&b, depth + 1) { return Some(u); }
            }
        }
        None
    }
    proto_bytes(body_fields, field).and_then(|u| scan(u, 0)).unwrap_or_default()
}

/// Known gift display names scanned from the gift message body
/// (giftDetails struct). Unknown gifts stay "" - never invented.
fn gift_name_scan(body: &[u8]) -> String {
    const NAMES: &[&str] = &["Rose","Finger Heart","Heart Me","Doughnut","Donut","Paper Crane","Galaxy","Lion","TikTok Universe","Castle","Sports Car","Rocket","Perfume","Hand Hearts","GG","Ice Cream Cone","Cap","Sunglasses","Coral","Whale Diving","Drama Queen"];
    fn scan(data: &[u8], depth: usize) -> Option<String> {
        if depth > 5 { return None; }
        for (_, v) in proto_decode(data) {
            if let ProtoValue::Bytes(b) = v {
                if let Ok(t) = String::from_utf8(b.clone()) {
                    let t = t.trim();
                    if NAMES.iter().any(|n| n.eq_ignore_ascii_case(t)) {
                        return Some(t.to_string());
                    }
                }
                if let Some(n) = scan(&b, depth + 1) { return Some(n); }
            }
        }
        None
    }
    scan(body, 0).unwrap_or_default()
}

fn handle_live_message(feed: &LiveFeed, mtype: &str, body: &[u8], history: bool) {
    let f = proto_decode(body);
    match mtype {
        "WebcastChatMessage" => {
            let user = user_name(&f, 2);
            let text = proto_string(&f, 3).unwrap_or_default();
            if !text.is_empty() {
                feed.push_with_avatar_history("chat", &user, &text, &user_avatar(&f, 2), history);
            }
        }
        "WebcastGiftMessage" => {
            let user = user_name(&f, 7);
            let gift_id = proto_varint(&f, 2).unwrap_or(0);
            let count = proto_varint(&f, 5).unwrap_or(1);
            // diamond_count stays 0 here: the value comes from the
            // room gift catalog (fetch_gift_catalog), not a guess.
            feed.push_gift_full_history(&user, gift_id, count, 0, &gift_name_scan(body), &user_avatar(&f, 7), history);
        }
        "WebcastSocialMessage" => {
            // Follow vs share is decided by common.displayText.key
            // (tiktok-live-connector dispatcher technique): scan the
            // message strings for the guidance key.
            let user = user_name(&f, 2);
            let kind = social_kind(body);
            let text = if kind == "share" {
                "shared the LIVE"
            } else {
                "followed the host"
            };
            feed.push_with_avatar_history(kind, &user, text, &user_avatar(&f, 2), history);
        }
        "WebcastLikeMessage" => {
            let count = proto_varint(&f, 2).unwrap_or(1);
            let total = proto_varint(&f, 3).unwrap_or(0);
            {
                let mut st = poison_lock(&feed.state);
                if total > 0 {
                    st.likes = total;
                } else {
                    st.likes += count;
                }
            }
            // User is field 5; Adi AI aggregates bursts, never spams.
            let user = user_name(&f, 5);
            if history {
                let _ = feed.push_history("like", &user, &count.to_string());
            } else {
                feed.push("like", &user, &count.to_string());
            }
        }
        "WebcastMemberMessage" => {
            let user = user_name(&f, 2);
            feed.push_with_avatar_history("join", &user, "joined", &user_avatar(&f, 2), history);
        }
        "WebcastRoomUserSeqMessage" => {
            if let Some(viewers) = proto_varint(&f, 3).or_else(|| proto_varint(&f, 2)) {
                poison_lock(&feed.state).viewers = viewers;
            }
        }
        _ => {}
    }
}

// ---------- account / QR login / broadcast / boost ----------

pub fn fetch_account(session: &mut Session) -> Result<String, String> {
    let path =
        "/passport/web/account/info/?aid=1459&account_sdk_source=web&sdk_version=2.1.8&language=en";
    let resp = https_request("GET", "www.tiktok.com", path, &auth_headers(session), None)?;
    absorb_set_cookies(session, &resp);
    let json = resp.json()?;
    let data = &json["data"];
    let username = data["username"]
        .as_str()
        .or_else(|| data["unique_id"].as_str())
        .unwrap_or("")
        .to_owned();
    if username.is_empty() {
        return Err(format!(
            "Session not accepted by platform (HTTP {}). It may be expired; sign in again. {}",
            resp.status,
            json["message"].as_str().unwrap_or("")
        ));
    }
    session.username = username.clone();
    session.user_id = data["user_id_str"]
        .as_str()
        .or_else(|| data["user_id"].as_str())
        .unwrap_or("")
        .to_owned();
    session.display_name = data["screen_name"].as_str().unwrap_or(&username).to_owned();
    Ok(format!("@{username}"))
}

pub struct QrLogin {
    pub token: String,
    pub qr_url: String,
    pub session: Session,
    pub created: std::time::Instant,
    /// True when the platform never issued passport_csrf_token
    /// (proven 2026-12-26): phone confirm is then
    /// refused ("Couldn't log in"), UI must warn honestly.
    pub csrf_missing: bool,
    pub consecutive_errors: u32,
}

/// QR codes live ~60s on the web login page; refresh before that.
pub const QR_TTL_SECS: u64 = 55;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QrStatus {
    New,
    Scanned,
    Confirmed,
    Expired,
    Unknown,
    /// Platform rate-limit/risk refusal (error_code 7, proven
    /// 2026-12-26, "Maximum number of attempts reached"). This is
    /// an attempt cooldown: polling/scanning more only extends it,
    /// so the login thread must STOP and lock QR behind a cooldown.
    RateLimited(String),
    /// Local network/parse hiccup, not a platform refusal. Polling
    /// may continue briefly within the single QR's lifetime.
    Transient(String),
}

/// Parse check_qrconnect status. Platform values seen in open-source
/// references: new / scanned / confirmed / expired (success alias).
pub fn parse_qr_status(json: &serde_json::Value) -> QrStatus {
    let error_code = json["data"]["error_code"]
        .as_i64()
        .or_else(|| json["data"]["error_code"].as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    if error_code == 7 {
        let desc = json["data"]["description"]
            .as_str()
            .unwrap_or("Maximum number of attempts reached. Try again later.")
            .to_owned();
        return QrStatus::RateLimited(desc);
    }
    match json["data"]["status"].as_str().unwrap_or("") {
        "new" | "waiting" | "pending" => QrStatus::New,
        "scanned" => QrStatus::Scanned,
        "confirmed" | "success" => QrStatus::Confirmed,
        "expired" | "expire" | "timeout" => QrStatus::Expired,
        _ => QrStatus::Unknown,
    }
}

/// Extract (token, qr_url) from a get_qrcode response. The real
/// field is `qrcode_index_url`; older code read `qrcode`, which is
/// why QR login always failed.
pub fn parse_qrcode_response(json: &serde_json::Value) -> Result<(String, String), String> {
    let data = &json["data"];
    let token = data["token"].as_str().unwrap_or("").to_owned();
    let qr_url = data["qrcode_index_url"]
        .as_str()
        .or_else(|| data["qrcode"].as_str())
        .or_else(|| data["qr_url"].as_str())
        .unwrap_or("")
        .replace("\\/", "/");
    if token.is_empty() || qr_url.is_empty() {
        let msg = json["message"]
            .as_str()
            .or_else(|| data["message"].as_str())
            .unwrap_or("respons tanpa qrcode");
        return Err(format!(
            "Platform menolak membuat QR: {msg}. Pakai cara utama: Login di Jendela TikTok."
        ));
    }
    Ok((token, qr_url))
}

/// Reference QR interface (interface facts only, own code; proven
/// necessary 2026-12-26 when error_code 7 also occurred from a
/// residential laptop IP): bare POST get_qrcode with ONLY
/// next+aid=1459, passport_csrf_token from its Set-Cookie, ttwid
/// from /login/qrcode afterwards, then check_qrconnect on web-va
/// carrying ONLY ttwid+passport_csrf_token cookies plus the
/// x-tt-passport-csrf-token header. Extra SDK params, all-cookie
/// headers, Referer/Origin, seed-first order, and a www fallback
/// poll were our deviations and triggered error_code 7
/// ("Maximum number of attempts reached") from the first poll.
pub fn qr_get_qrcode_path() -> &'static str {
    "/passport/web/get_qrcode/?next=https%3A%2F%2Fwww.tiktok.com&aid=1459"
}

pub fn qr_check_path(token: &str) -> String {
    format!(
        "/passport/web/check_qrconnect/?next=https%3A%2F%2Fwww.tiktok.com&token={}&aid=1459",
        url_encode(token)
    )
}

/// Check-poll headers: cookie-only (ttwid + passport_csrf_token,
/// in that order) + CSRF header. No Referer/Origin, no other
/// cookies (msToken/tt_csrf_token/etc. must not be sent).
/// Header shape of the proven reference implementation
/// (RESEARCH_111_QR.md): Firefox UA, JSON Accept, form
/// Content-Type even on the GET check.
pub const QR_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:129.0) Gecko/20100101 Firefox/129.0";
pub fn qr_base_headers() -> Vec<(String, String)> {
    vec![
        ("User-Agent".into(), QR_USER_AGENT.into()),
        ("Accept".into(), "application/json, text/javascript".into()),
        ("Content-Type".into(), "application/x-www-form-urlencoded".into()),
    ]
}

pub fn qr_check_headers(session: &Session) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for name in ["ttwid", "passport_csrf_token"] {
        if let Some(v) = session.cookies.get(name) {
            pairs.push(format!("{name}={v}"));
        }
    }
    let mut headers = qr_base_headers();
    if !pairs.is_empty() {
        headers.push(("Cookie".into(), pairs.join("; ")));
    }
    if let Some(csrf) = session.cookies.get("passport_csrf_token") {
        headers.push(("x-tt-passport-csrf-token".into(), csrf.clone()));
    }
    headers
}

/// Reference poll cadence.
pub const QR_POLL_MS: u64 = 700;

/// Hand-rolled QR login is the legacy fallback, not the main path
/// (main path: isolated TikTok login window + automatic session
/// import). One QR per explicit user action: no auto-refresh, and
/// a platform rate-limit locks it behind a long cooldown so the
/// user is never invited to scan repeatedly into a refusal.
pub const QR_RATE_LIMIT_COOLDOWN_SECS: u64 = 600;
/// Short lockout after a QR expires / cannot be issued, so a new
/// attempt is a deliberate action after a pause, not a reflex.
pub const QR_RETRY_COOLDOWN_SECS: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrGate {
    Allowed,
    CoolingDown { remaining_secs: u64 },
}

pub fn qr_gate(cooldown_until_unix: i64, now_unix: i64) -> QrGate {
    if cooldown_until_unix > now_unix {
        QrGate::CoolingDown {
            remaining_secs: (cooldown_until_unix - now_unix) as u64,
        }
    } else {
        QrGate::Allowed
    }
}

pub fn qr_cooldown_until(now_unix: i64, cooldown_secs: u64) -> i64 {
    now_unix + cooldown_secs as i64
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrStartDecision {
    Show,
    /// Platform never issued passport_csrf_token: phone confirm is
    /// refused (proven 2026-12-26), so do not even show/poll a QR.
    AbortNoCsrf,
}

pub fn qr_start_decision(csrf_missing: bool) -> QrStartDecision {
    if csrf_missing {
        QrStartDecision::AbortNoCsrf
    } else {
        QrStartDecision::Show
    }
}


/// Decisive QR diagnostic for status/Self-Test: cookie NAMES only
/// (never values), whether passport_csrf_token was issued, hosts.
/// error_code 7 with csrf=tidak means the platform never bound the
/// token to a passport session for this IP (cooldown/risk), not a
/// rendering problem; csrf=ya + error 7 points at attempt cooldown
/// from repeated scans.
pub fn qr_diag(qr: &QrLogin) -> String {
    let mut names: Vec<&str> = qr.session.cookies.keys().map(|k| k.as_str()).collect();
    names.sort_unstable();
    format!(
        "diag QR: cookie=[{}], passport_csrf_token={}, get=www.tiktok.com, check=web-va.tiktok.com, aid=1459",
        names.join(","),
        if qr.csrf_missing { "TIDAK diterbitkan" } else { "ya" }
    )
}

/// Start QR login in reference order: bare POST get_qrcode first
/// (passport_csrf_token arrives as Set-Cookie), then GET
/// /login/qrcode to obtain ttwid. Only ttwid is taken from the
/// second response so it cannot clobber the passport CSRF token.
pub fn qr_login_start() -> Result<QrLogin, String> {
    let mut session = Session::default();
    let headers = qr_base_headers();
    let resp = https_request("POST", "www.tiktok.com", qr_get_qrcode_path(), &headers, Some(b""))?;
    absorb_set_cookies(&mut session, &resp);
    let json = resp.json().map_err(|e| {
        format!("QR login tidak tersedia ({e}). Pakai cara utama: Login di Jendela TikTok.")
    })?;
    let (token, qr_url) = parse_qrcode_response(&json)?;
    if !session.cookies.contains_key("ttwid") {
        if let Ok(resp) = https_request("GET", "www.tiktok.com", "/login/qrcode", &qr_base_headers(), None) {
            for sc in &resp.set_cookies {
                if let Some(pair) = sc.split(';').next() {
                    if let Some((k, v)) = pair.split_once('=') {
                        if k.trim() == "ttwid" && !v.trim().is_empty() {
                            session
                                .cookies
                                .insert("ttwid".into(), v.trim().to_owned());
                        }
                    }
                }
            }
        }
    }
    let csrf_missing = !session.cookies.contains_key("passport_csrf_token");
    Ok(QrLogin {
        token,
        qr_url,
        session,
        created: std::time::Instant::now(),
        csrf_missing,
        consecutive_errors: 0,
    })
}

pub enum QrPoll {
    Waiting(QrStatus),
    Confirmed(Session),
    Expired,
}

/// Poll QR status on web-va (where check_qrconnect lives), carrying
/// the seed cookies + passport CSRF header. On confirm, sessionid
/// arrives as a Set-Cookie on this response.
pub fn qr_login_poll(qr: &mut QrLogin) -> Result<QrPoll, String> {
    if qr.created.elapsed().as_secs() >= QR_TTL_SECS {
        return Ok(QrPoll::Expired);
    }
    let path = qr_check_path(&qr.token);
    let headers = qr_check_headers(&qr.session);
    // web-va only: a www fallback doubles poll attempts and was
    // part of the error_code 7 trigger. Never fall back.
    let resp = match https_request("GET", "web-va.tiktok.com", &path, &headers, None) {
        Ok(r) => r,
        Err(e) => {
            // Transient network error: keep polling within this
            // single QR's lifetime; fail after 20 in a row.
            qr.consecutive_errors += 1;
            if qr.consecutive_errors >= 20 {
                return Err(format!(
                    "QR poll gagal terus ({e}). Pakai Login Otomatis dari Browser."
                ));
            }
            return Ok(QrPoll::Waiting(QrStatus::Transient(format!(
                "Menunggu platform... ({e})"
            ))));
        }
    };
    absorb_set_cookies(&mut qr.session, &resp);
    if qr.session.cookies.contains_key("passport_csrf_token") {
        qr.csrf_missing = false;
    }
    let json = match resp.json() {
        Ok(j) => j,
        Err(e) => {
            qr.consecutive_errors += 1;
            if qr.consecutive_errors >= 20 {
                return Err(format!(
                    "QR poll gagal terus ({e}). Pakai Login Otomatis dari Browser."
                ));
            }
            return Ok(QrPoll::Waiting(QrStatus::Transient(
                "Menunggu platform...".into(),
            )));
        }
    };
    qr.consecutive_errors = 0;
    match parse_qr_status(&json) {
        QrStatus::Confirmed => {
            let mut session = qr.session.clone();
            if !session.is_logged_in() {
                return Err(
                    "QR terkonfirmasi tapi platform tidak mengirim session. Coba lagi, atau pakai Login Otomatis dari Browser."
                        .into(),
                );
            }
            fetch_account(&mut session)?;
            Ok(QrPoll::Confirmed(session))
        }
        QrStatus::Expired => Ok(QrPoll::Expired),
        // Unknown status: keep waiting within this QR's lifetime.
        // error_code 7 (RateLimited) is returned as-is; the caller
        // stops and cools down instead of polling through it.
        QrStatus::Unknown => Ok(QrPoll::Waiting(QrStatus::New)),
        status => Ok(QrPoll::Waiting(status)),
    }
}

pub struct BroadcastInfo {
    pub room_id: String,
    pub rtmp_url: String,
    pub stream_key: String,
    pub message: String,
}

/// Category names the platform accepts on room/create. Adi typed
/// "Edukasi" (1.0.48 screenshot): free-text Indonesian category /
/// topic can make the platform answer without a push URL, so map
/// the known names and drop unknown free text on the retry below.
pub fn normalize_broadcast_category(category: &str) -> String {
    match category.trim().to_ascii_lowercase().as_str() {
        "game" | "gaming" | "permainan" => "Game".into(),
        "music" | "musik" => "Music".into(),
        "chat" | "ngobrol" | "obrolan" => "Chat".into(),
        "education" | "edukasi" | "pendidikan" | "belajar" => "Education".into(),
        "" => String::new(),
        other => {
            // Keep a title-cased known-looking value, never guess IDs.
            let mut c = other.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Find an RTMP push URL anywhere in a platform JSON payload
/// (room/create and room/info nest it differently per region /
/// account: stream_url.rtmp_push_url, rtmps_push_url, push_url).
pub fn find_push_url(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Object(map) => {
            for key in ["rtmp_push_url", "rtmps_push_url", "push_url"] {
                if let Some(u) = map.get(key).and_then(|v| v.as_str()) {
                    let u = u.trim();
                    if u.starts_with("rtmp://") || u.starts_with("rtmps://") {
                        return Some(u.to_owned());
                    }
                }
            }
            // Prefer the main portrait stream_url over any nested
            // secondary canvas.
            if let Some(u) = map.get("stream_url").and_then(find_push_url) {
                return Some(u);
            }
            map.values().find_map(find_push_url)
        }
        serde_json::Value::Array(items) => items.iter().find_map(find_push_url),
        _ => None,
    }
}

fn broadcast_room_id(json: &serde_json::Value) -> String {
    let data = &json["data"];
    for v in [
        &data["id_str"],
        &data["id"],
        &data["room_id_str"],
        &data["room_id"],
        &data["room"]["id_str"],
        &data["room"]["id"],
    ] {
        if let Some(s) = v.as_str() {
            if !s.trim().is_empty() && s.trim() != "0" {
                return s.trim().to_owned();
            }
        }
        if let Some(n) = v.as_u64() {
            if n > 0 {
                return n.to_string();
            }
        }
    }
    String::new()
}

fn split_push_url(push: &str) -> (String, String) {
    match push.rfind('/') {
        Some(i) if i + 1 < push.len() => {
            (push[..i].to_owned(), push[i + 1..].to_owned())
        }
        _ => (push.to_owned(), String::new()),
    }
}

struct CreateAttempt {
    info: Option<BroadcastInfo>,
    room_id: String,
    detail: String,
}

fn create_broadcast_attempt(
    session: &Session,
    title: &str,
    category: &str,
    topic: &str,
) -> Result<CreateAttempt, String> {
    let body = format!(
        "title={}&live_room_mode=0&hashtag_id=&game_tag_id=&anchor_replay=0&category={}&topic={}",
        url_encode(title),
        url_encode(category),
        url_encode(topic)
    );
    let mut headers = auth_headers(session);
    headers.push((
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    ));
    let resp = https_request(
        "POST",
        "webcast.tiktok.com",
        "/webcast/room/create/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
        &headers,
        Some(body.as_bytes()),
    )?;
    let status = resp.status;
    let json = resp.json()?;
    let room_id = broadcast_room_id(&json);
    let mut push = find_push_url(&json).unwrap_or_default();
    // Room created but push URL omitted from this response shape:
    // ask room/info for the same room before giving up (1.0.49).
    if push.is_empty() && !room_id.is_empty() {
        if let Ok(info_push) = room_info_push_url(session, &room_id) {
            push = info_push;
        }
    }
    if push.is_empty() {
        let code = json["status_code"].as_i64().unwrap_or(-1);
        let msg = json["message"]
            .as_str()
            .or_else(|| json["data"]["message"].as_str())
            .unwrap_or("no push url");
        return Ok(CreateAttempt {
            info: None,
            room_id,
            detail: format!("HTTP {status}, status_code {code}: {msg}"),
        });
    }
    let (rtmp_url, stream_key) = split_push_url(&push);
    Ok(CreateAttempt {
        info: Some(BroadcastInfo {
            room_id: room_id.clone(),
            rtmp_url,
            stream_key,
            message: "LIVE room created by platform".into(),
        }),
        room_id,
        detail: String::new(),
    })
}

fn room_info_push_url(session: &Session, room_id: &str) -> Result<String, String> {
    let path = format!(
        "/webcast/room/info/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en&room_id={}",
        url_encode(room_id)
    );
    let resp = https_request(
        "GET",
        "webcast.tiktok.com",
        &path,
        &auth_headers(session),
        None,
    )?;
    let json = resp.json()?;
    find_push_url(&json).ok_or_else(|| "room/info returned no push url".into())
}

/// Create a LIVE room for own account; returns push URL/key the
/// platform grants. Eligibility is the platform's decision.
/// Method 1 (automatic) stays exactly this; 1.0.49 only makes it
/// harder to fail spuriously: category names are normalized, the
/// push URL is read from every known response nesting (plus
/// room/info), and one clean retry without category/topic runs
/// when the first attempt created no room at all. When the
/// platform still grants nothing, the light official path is
/// TikTok LIVE Center in a browser (livecenter.tiktok.com ->
/// Go LIVE -> official Server URL + Stream Key when eligible)
/// pasted into Method 3 manual RTMP; no heavy LIVE Studio
/// install needed. Punished (10018) accounts are told plainly
/// to check account status and wait; nothing is bypassed.
pub fn create_broadcast(
    session: &Session,
    title: &str,
    category: &str,
    topic: &str,
) -> Result<BroadcastInfo, String> {
    let category = normalize_broadcast_category(category);
    let first = create_broadcast_attempt(session, title, &category, topic.trim())?;
    if let Some(info) = first.info {
        return Ok(info);
    }
    // Punished (status_code 10018): the account itself is
    // temporarily restricted from LIVE by the platform. No
    // retry, no workaround: hammering create-room while
    // punished helps nothing and AdiStudio never bypasses a
    // platform punishment (Ximena 2026-12-30).
    if first.detail.contains("10018") || first.detail.to_ascii_lowercase().contains("punished") {
        return Err(format!(
            "Akun sedang dibatasi LIVE sementara oleh TikTok (punished, {}). Ini bukan error AdiStudio dan tidak bisa diakali. Cek status akun di aplikasi TikTok (Profil > Pengaturan > Status akun / LIVE), tunggu sampai batasannya selesai, lalu coba lagi. Jalur resmi ringan tanpa LIVE Studio: buka livecenter.tiktok.com di browser, Go LIVE, salin Server URL + Stream Key resmi kalau akunmu eligible, tempel di Metode 3 (RTMP manual) Manage Broadcast. Selama punished, jalur resmi mana pun tetap ditolak platform.",
            first.detail
        ));
    }
    // Clean retry only when no room exists yet: retrying after a
    // room was created would collide with that living room.
    if first.room_id.is_empty() && (!category.is_empty() || !topic.trim().is_empty()) {
        let retry = create_broadcast_attempt(session, title, "", "")?;
        if let Some(info) = retry.info {
            return Ok(info);
        }
        return Err(format!(
            "Platform did not grant a stream key ({}; clean retry: {}). Jalur resmi ringan tanpa LIVE Studio: buka livecenter.tiktok.com di browser, Go LIVE, salin Server URL + Stream Key resmi kalau akun eligible, tempel di Metode 3 (RTMP manual). AdiStudio tidak bisa bypass eligibility platform.",
            first.detail, retry.detail
        ));
    }
    Err(format!(
        "Platform did not grant a stream key ({}). Jalur resmi ringan tanpa LIVE Studio: buka livecenter.tiktok.com di browser, Go LIVE, salin Server URL + Stream Key resmi kalau akun eligible, tempel di Metode 3 (RTMP manual). AdiStudio tidak bisa bypass eligibility platform.",
        first.detail
    ))
}

pub fn update_broadcast(
    session: &Session,
    room_id: &str,
    title: &str,
    category: &str,
    topic: &str,
) -> Result<String, String> {
    let body = format!(
        "room_id={}&title={}&category={}&topic={}",
        url_encode(room_id),
        url_encode(title),
        url_encode(category),
        url_encode(topic)
    );
    let mut headers = auth_headers(session);
    headers.push((
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    ));
    let resp = https_request(
        "POST",
        "webcast.tiktok.com",
        "/webcast/room/update/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
        &headers,
        Some(body.as_bytes()),
    )?;
    let json = resp.json()?;
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code == 0 {
        Ok("Broadcast updated".into())
    } else {
        Err(format!(
            "Broadcast update refused: {}",
            json["message"].as_str().unwrap_or("unknown")
        ))
    }
}

/// End the LIVE room on the platform with the owner's own session
/// (1.0.32: Stop Streaming must stop now, not wait for the push
/// timeout). Tries the documented finish_abnormal endpoint; the
/// caller disconnects RTMP immediately regardless of the result.
pub fn finish_broadcast(session: &Session, room_id: &str) -> Result<String, String> {
    if room_id.trim().is_empty() {
        return Err("room id kosong".into());
    }
    let body = format!("room_id={}", url_encode(room_id));
    let mut headers = auth_headers(session);
    headers.push(("Content-Type".into(), "application/x-www-form-urlencoded".into()));
    let resp = https_request(
        "POST",
        "webcast.tiktok.com",
        "/webcast/room/finish_abnormal/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
        &headers,
        Some(body.as_bytes()),
    )?;
    let json = resp.json()?;
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code == 0 {
        Ok("LIVE room finished on platform".into())
    } else {
        Err(format!(
            "Platform finish refused: {}",
            json["message"].as_str().unwrap_or("unknown")
        ))
    }
}

pub fn boost_status(session: &Session) -> Result<String, String> {
    let resp = https_request(
        "GET",
        "www.tiktok.com",
        "/api-live/promote/status/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
        &auth_headers(session),
        None,
    )?;
    let json = resp.json()?;
    let msg = json["message"].as_str().unwrap_or("");
    let data = &json["data"];
    if data.is_null() || (data.as_object().map(|o| o.is_empty()).unwrap_or(false)) {
        return Ok(format!(
            "Platform returned no active Boost/promotion for this account{}",
            if msg.is_empty() {
                ".".to_owned()
            } else {
                format!(": {msg}")
            }
        ));
    }
    Ok(format!("Boost status from platform: {}", data.to_string()))
}

pub fn send_chat(session: &Session, room_id: &str, text: &str) -> Result<String, String> {
    if room_id.is_empty() {
        return Err("Connect Live Feed first (needs a live room).".into());
    }
    let body = format!(
        "room_id={}&content={}&aid=1988",
        url_encode(room_id),
        url_encode(text)
    );
    let mut headers = auth_headers(session);
    headers.push((
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    ));
    // Direct to TikTok only; session cookie is never sent to any
    // third-party sign/chat service.
    let resp = https_request(
        "POST",
        "webcast.tiktok.com",
        "/webcast/room/chat/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
        &headers,
        Some(body.as_bytes()),
    )?;
    let json = resp.json()?;
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code == 0 {
        Ok("Sent".into())
    } else {
        Err(format!(
            "Chat send refused: {}",
            json["message"].as_str().unwrap_or("unknown")
        ))
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------- gap closure: Boost / Viewer Wishes / signing plumbing /
// ---------- mid-live metadata (see PLATFORM_GAP.md for evidence) ----------
//
// Honest scope, per research in PLATFORM_GAP.md:
// * Boost/Promote purchase is a paid official product (18+, LIVE
//   needs 1,000 followers). There is no public purchase API and
//   AdiStudio never automates payment: it validates a plan, requires
//   an explicit typed confirmation, then hands off to the official
//   Promote surface (web URL / QR payload / in-app steps) where the
//   user pays TikTok themselves.
// * Viewer Wishes officially maps 2-6 distinct Gifts to content
//   options with a viewer-facing Gift bar. No public endpoint to
//   publish that bar was found, so AdiStudio models the wishes
//   locally from REAL gift events (ids/counts) and says so; it does
//   not claim viewers see an AdiStudio-published bar.
// * X-Bogus/X-Gnarly are obfuscated, version-pinned anti-bot
//   signatures. Public reimplementations are reverse-engineered
//   ports; copying/porting them is not clean-room. AdiStudio does
//   NOT implement those ciphers and never sends the session to a
//   third-party signer. What is implemented cleanly: msToken /
//   verifyFp handling from the user's own session, consistent web
//   client parameters, and honest classification of signing refusals.
// * Mid-live metadata edit: no publicly documented endpoint. The
//   update call below is the same best-effort room/update shape as
//   before, now validated + parsed honestly; a refusal is surfaced,
//   never faked as success.

/// Official Promote web surface (quoted in TikTok Business Help
/// Center "How to find Promote in-app and on web"). Payment happens
/// there / in the TikTok app, never inside AdiStudio.
pub const BOOST_OFFICIAL_WEB_URL: &str = "https://www.tiktok.com/promote/web/main";
/// Phrase the user must type to confirm they understand the next
/// step is a real paid purchase on TikTok's own surface.
pub const BOOST_CONFIRM_PHRASE: &str = "BOOST";
pub const BOOST_MIN_AGE_YEARS: u32 = 18;
pub const BOOST_LIVE_MIN_FOLLOWERS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoostGoal {
    BoostLiveViews,
    BoostLiveFollowers,
    BoostAccount,
    GetLeads,
    GetSales,
}
impl BoostGoal {
    pub fn label(&self) -> &'static str {
        match self {
            BoostGoal::BoostLiveViews => "Boost LIVE: more LIVE views",
            BoostGoal::BoostLiveFollowers => "Boost LIVE: more LIVE followers",
            BoostGoal::BoostAccount => "Boost account",
            BoostGoal::GetLeads => "Get leads",
            BoostGoal::GetSales => "Get sales",
        }
    }
    pub fn is_live(&self) -> bool {
        matches!(
            self,
            BoostGoal::BoostLiveViews | BoostGoal::BoostLiveFollowers
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoostAudience {
    pub location: String,
    pub interests: Vec<String>,
    /// Minimum targeted age; must be >= 18 when set.
    pub age_min: Option<u32>,
    pub gender: String,
}

/// A user-chosen promotion plan. Budget/duration are what the user
/// intends to select on TikTok's surface; AdiStudio does not know
/// TikTok's pack prices (no public endpoint) and never invents them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoostPlan {
    pub goal: BoostGoal,
    /// Budget in minor currency units (e.g. cents / sen), > 0.
    pub budget_minor: u64,
    pub currency: String,
    pub duration_minutes: u32,
    pub audience: BoostAudience,
    /// True when the user picked a ready-made pack on TikTok's
    /// surface instead of custom budget/duration/audience.
    pub use_promotion_pack: bool,
}
impl BoostPlan {
    pub fn validate(&self) -> Result<(), String> {
        if self.budget_minor == 0 {
            return Err("Boost budget must be more than 0. TikTok shows the real pack prices on its own Promote page.".into());
        }
        if self.currency.trim().len() != 3 {
            return Err("Boost currency must be a 3-letter code (e.g. IDR, USD).".into());
        }
        if self.duration_minutes == 0 {
            return Err("Boost duration must be at least 1 minute; TikTok may require a longer minimum on its Promote page.".into());
        }
        if let Some(age) = self.audience.age_min {
            if age < BOOST_MIN_AGE_YEARS {
                return Err("Boost audience age_min must be 18 or older.".into());
            }
        }
        Ok(())
    }
    pub fn summary(&self) -> String {
        format!(
            "{} | budget {} {} (minor units) | {} min{}",
            self.goal.label(),
            self.budget_minor,
            self.currency.trim().to_uppercase(),
            self.duration_minutes,
            if self.use_promotion_pack {
                " | promotion pack"
            } else {
                " | custom"
            }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoostEligibility {
    Eligible,
    Ineligible(String),
    /// AdiStudio cannot see age/follower count reliably; TikTok
    /// decides on its own surface. Never assume eligible.
    Unknown(String),
}

/// Official rules: Promote needs 18+; promoting a LIVE needs at
/// least 1,000 followers (TikTok Business Help Center).
pub fn boost_live_eligibility(age_years: Option<u32>, followers: Option<u64>) -> BoostEligibility {
    match (age_years, followers) {
        (Some(age), _) if age < BOOST_MIN_AGE_YEARS => BoostEligibility::Ineligible(
            "Promote requires you to be at least 18 years old.".into(),
        ),
        (_, Some(f)) if f < BOOST_LIVE_MIN_FOLLOWERS => BoostEligibility::Ineligible(format!(
            "Boosting a LIVE requires at least {BOOST_LIVE_MIN_FOLLOWERS} followers (account has {f})."
        )),
        (Some(_), Some(_)) => BoostEligibility::Eligible,
        _ => BoostEligibility::Unknown(
            "AdiStudio cannot verify age/follower count; TikTok checks eligibility (18+, 1,000 followers for LIVE) on its Promote page.".into(),
        ),
    }
}

/// Explicit user confirmation gate. Constructing this is the only
/// way to obtain a purchase handoff, and it still does not pay:
/// it only produces the official link/steps for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoostPurchaseConfirmation {
    plan: BoostPlan,
}
impl BoostPurchaseConfirmation {
    pub fn new(plan: BoostPlan, typed_phrase: &str) -> Result<Self, String> {
        plan.validate()?;
        if typed_phrase.trim() != BOOST_CONFIRM_PHRASE {
            return Err(format!(
                "Type {BOOST_CONFIRM_PHRASE} to confirm you understand this opens TikTok's paid Promote page. AdiStudio never pays for you."
            ));
        }
        Ok(Self { plan })
    }
    pub fn plan(&self) -> &BoostPlan {
        &self.plan
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoostHandoff {
    pub official_url: String,
    /// Same official URL, for rendering as a QR the user scans with
    /// their phone (in-app Promote: icon above Go LIVE, or Share >
    /// Promote during LIVE).
    pub qr_payload: String,
    pub summary: String,
    pub steps: Vec<String>,
}

/// Build the lawful purchase handoff. No payment automation, no
/// session leaves this machine: the URL carries no credentials.
pub fn boost_purchase_handoff(confirmation: &BoostPurchaseConfirmation) -> BoostHandoff {
    BoostHandoff {
        official_url: BOOST_OFFICIAL_WEB_URL.into(),
        qr_payload: BOOST_OFFICIAL_WEB_URL.into(),
        summary: confirmation.plan.summary(),
        steps: vec![
            "Open the official Promote page (link/QR) logged in as yourself, or in the TikTok app tap Promote above Go LIVE (before LIVE) / Share > Promote (during LIVE).".into(),
            "Choose the Boost LIVE goal, then a promotion pack or custom budget/duration/audience matching your plan.".into(),
            "Review TikTok's real price and pay on TikTok's surface. The promotion starts after TikTok approves it.".into(),
        ],
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoostStatus {
    pub summary: String,
    /// Some(true/false) only when the platform payload says so.
    pub active: Option<bool>,
    pub official_url: String,
}

/// Pure parser for a promote-status payload (offline-testable).
pub fn parse_boost_status_json(json: &serde_json::Value) -> BoostStatus {
    let data = &json["data"];
    let msg = json["message"].as_str().unwrap_or("");
    let active = data["is_active"]
        .as_bool()
        .or_else(|| data["active"].as_bool())
        .or_else(|| {
            data["status"]
                .as_str()
                .map(|s| s.eq_ignore_ascii_case("active"))
        });
    let summary = if data.is_null() || data.as_object().map(|o| o.is_empty()).unwrap_or(false) {
        format!(
            "Platform returned no active Boost/promotion for this account{}",
            if msg.is_empty() {
                ".".to_owned()
            } else {
                format!(": {msg}")
            }
        )
    } else {
        format!("Boost status from platform: {data}")
    };
    BoostStatus {
        summary,
        active,
        official_url: BOOST_OFFICIAL_WEB_URL.into(),
    }
}

/// Detailed Boost status. Same endpoint as `boost_status`; a
/// refusal/signing error is returned honestly, not hidden.
pub fn boost_status_detailed(session: &Session) -> Result<BoostStatus, String> {
    let path = prepare_platform_path(
        session,
        "/api-live/promote/status/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
    );
    let resp = https_request("GET", "www.tiktok.com", &path, &auth_headers(session), None)?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Boost status"));
    }
    Ok(parse_boost_status_json(&resp.json()?))
}

// ----- Viewer Wishes (local model over real gift events) -----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WishGiftBarLayout {
    Vertical,
    Horizontal,
}
/// Official layout rule: gaming/landscape = vertical only;
/// supported portrait Group LIVE = horizontal.
pub fn recommended_wish_layout(
    is_gaming_or_landscape: bool,
    is_portrait_group: bool,
) -> WishGiftBarLayout {
    if is_portrait_group && !is_gaming_or_landscape {
        WishGiftBarLayout::Horizontal
    } else {
        WishGiftBarLayout::Vertical
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WishOption {
    /// Content option viewers vote for (dance, song, action...).
    pub label: String,
    pub gift_id: u64,
    pub gift_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WishStanding {
    pub label: String,
    pub gift_id: u64,
    pub gift_name: String,
    pub points: u64,
    pub gift_count: u64,
}

/// Viewer Wishes state. Officially 2-6 wishes, each bound to a
/// distinct Gift, started once LIVE ("Start now"). Points here are
/// a local tally from real gift events (diamond value x count when
/// the catalog value is known, else count); TikTok's own points
/// formula is not public, so the UI must label this as local.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerWishes {
    pub options: Vec<WishOption>,
    pub layout: WishGiftBarLayout,
    pub started: bool,
    points: HashMap<u64, u64>,
    counts: HashMap<u64, u64>,
}
impl ViewerWishes {
    pub fn new(options: Vec<WishOption>, layout: WishGiftBarLayout) -> Result<Self, String> {
        if !(2..=6).contains(&options.len()) {
            return Err("Viewer Wishes needs 2 to 6 wishes, each with a distinct Gift.".into());
        }
        let mut seen = std::collections::HashSet::new();
        for o in &options {
            if o.label.trim().is_empty() {
                return Err("Every wish needs a label describing the content option.".into());
            }
            if o.gift_id == 0 {
                return Err(format!("Wish '{}' has no gift selected.", o.label));
            }
            if !seen.insert(o.gift_id) {
                return Err("Each wish must use a distinct Gift.".into());
            }
        }
        Ok(Self {
            options,
            layout,
            started: false,
            points: HashMap::new(),
            counts: HashMap::new(),
        })
    }
    /// "Start now": only meaningful once LIVE; caller gates that.
    pub fn start(&mut self) {
        self.started = true;
    }
    /// Apply one real gift. Returns true when it matched a wish.
    /// Gifts before start, or for unmapped gift ids, are ignored.
    pub fn apply_gift(&mut self, gift_id: u64, gift_count: u64, diamond_count: u64) -> bool {
        if !self.started || !self.options.iter().any(|o| o.gift_id == gift_id) {
            return false;
        }
        let count = gift_count.max(1);
        // Unknown diamond value adds ZERO points (1.0.41): the
        // gift count is real and tallied, but coins are never
        // invented as 1-per-gift.
        let pts = diamond_count.saturating_mul(count);
        *self.points.entry(gift_id).or_default() += pts;
        *self.counts.entry(gift_id).or_default() += count;
        true
    }
    pub fn apply_event(&mut self, event: &LiveEvent) -> bool {
        // History gifts (initial batch) never vote (1.0.41).
        !event.history
            && event.kind == "gift"
            && self.apply_gift(event.gift_id, event.gift_count, event.diamond_count)
    }
    /// Standings, most points first (stable by option order on ties).
    pub fn leaderboard(&self) -> Vec<WishStanding> {
        let mut rows: Vec<WishStanding> = self
            .options
            .iter()
            .map(|o| WishStanding {
                label: o.label.clone(),
                gift_id: o.gift_id,
                gift_name: o.gift_name.clone(),
                points: *self.points.get(&o.gift_id).unwrap_or(&0),
                gift_count: *self.counts.get(&o.gift_id).unwrap_or(&0),
            })
            .collect();
        rows.sort_by(|a, b| b.points.cmp(&a.points));
        rows
    }
}

/// Rebuild wishes from already-received real events (e.g. after the
/// panel reopens). Chat text alone never counts as a wish vote:
/// officially viewers vote by sending the matching Gift.
pub fn wishes_from_events(
    options: Vec<WishOption>,
    layout: WishGiftBarLayout,
    events: &[LiveEvent],
) -> Result<ViewerWishes, String> {
    let mut wishes = ViewerWishes::new(options, layout)?;
    wishes.start();
    for e in events {
        wishes.apply_event(e);
    }
    Ok(wishes)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GiftInfo {
    pub id: u64,
    pub name: String,
    pub diamond_count: u64,
}

/// Pure parser for a room gift-catalog payload (offline-testable).
/// Accepts the shapes the webcast gift list is publicly observed to
/// use; unknown shapes yield an empty list, never invented gifts.
pub fn parse_gift_catalog_json(json: &serde_json::Value) -> Vec<GiftInfo> {
    let list = json["data"]["gifts"]
        .as_array()
        .or_else(|| json["data"].as_array())
        .or_else(|| json["gifts"].as_array());
    let Some(list) = list else { return Vec::new() };
    list.iter()
        .filter_map(|g| {
            let id = g["id"]
                .as_u64()
                .or_else(|| g["id"].as_str().and_then(|s| s.parse().ok()))?;
            if id == 0 {
                return None;
            }
            Some(GiftInfo {
                id,
                name: g["name"].as_str().unwrap_or("").to_owned(),
                diamond_count: g["diamond_count"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// Fetch the room's real gift catalog (id/name/diamond value) for
/// the user's own LIVE room, so wishes can bind to real gifts.
/// Session goes only to TikTok. Signing/eligibility refusals are
/// surfaced honestly.
pub fn fetch_gift_catalog(session: &Session, room_id: &str) -> Result<Vec<GiftInfo>, String> {
    if room_id.trim().is_empty() {
        return Err("Connect Live Feed first (needs a live room) to load the gift catalog.".into());
    }
    let path = prepare_platform_path(
        session,
        &format!(
            "/webcast/gift/list/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en&room_id={}",
            url_encode(room_id.trim())
        ),
    );
    let resp = https_request(
        "GET",
        "webcast.tiktok.com",
        &path,
        &auth_headers(session),
        None,
    )?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Gift catalog"));
    }
    let gifts = parse_gift_catalog_json(&resp.json()?);
    if gifts.is_empty() {
        return Err("Platform returned no gift catalog for this room (protocol may have changed or gifts are not enabled). No gifts are invented.".into());
    }
    Ok(gifts)
}

// ----- clean signing plumbing (no obfuscated ciphers) -----

impl Session {
    /// msToken from the user's own session cookies, if present.
    pub fn ms_token(&self) -> Option<&str> {
        self.cookies
            .get("msToken")
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
    }
    /// verifyFp is carried by the s_v_web_id cookie on tiktok.com.
    pub fn verify_fp(&self) -> Option<&str> {
        self.cookies
            .get("s_v_web_id")
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
    }
}

/// Absorb a rotated msToken from a TikTok response (Set-Cookie).
/// The token stays in the local protected session; never logged.
pub fn absorb_ms_token(session: &mut Session, resp: &HttpResponse) {
    absorb_set_cookies(session, resp);
}

/// Append query params (url-encoded), choosing ?/& correctly and
/// skipping keys already present in the path.
pub fn append_query_params(path: &str, params: &[(String, String)]) -> String {
    let mut out = path.to_owned();
    for (k, v) in params {
        if out.contains(&format!("{k}=")) {
            continue;
        }
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(&format!("{}={}", url_encode(k), url_encode(v)));
    }
    out
}

/// Consistent web-client parameters matching USER_AGENT, plus the
/// session's own msToken/verifyFp when present. This is the clean,
/// documented part of request preparation; X-Bogus/X-Gnarly
/// generation is deliberately NOT implemented (see PLATFORM_GAP.md).
pub fn web_client_params(session: &Session) -> Vec<(String, String)> {
    let mut params = vec![
        ("aid".into(), "1988".into()),
        ("app_name".into(), "tiktok_web".into()),
        ("device_platform".into(), "web_pc".into()),
        ("browser_name".into(), "Mozilla".into()),
        ("browser_platform".into(), "Win32".into()),
        ("browser_language".into(), "en-US".into()),
        ("language".into(), "en".into()),
        ("os".into(), "windows".into()),
        ("cookie_enabled".into(), "true".into()),
        ("screen_width".into(), "1920".into()),
        ("screen_height".into(), "1080".into()),
        ("tz_name".into(), "Asia/Jakarta".into()),
    ];
    if let Some(token) = session.ms_token() {
        params.push(("msToken".into(), token.to_owned()));
    }
    if let Some(fp) = session.verify_fp() {
        params.push(("verifyFp".into(), fp.to_owned()));
    }
    params
}

/// Prepare a platform path: ensure msToken/verifyFp from the user's
/// own session are attached (only ever sent to TikTok hosts by the
/// callers in this module).
pub fn prepare_platform_path(session: &Session, path: &str) -> String {
    let mut params = Vec::new();
    if let Some(token) = session.ms_token() {
        params.push(("msToken".into(), token.to_owned()));
    }
    if let Some(fp) = session.verify_fp() {
        params.push(("verifyFp".into(), fp.to_owned()));
    }
    append_query_params(path, &params)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningRequirement {
    /// Platform demands X-Bogus/X-Gnarly-style anti-bot signing.
    AntiBotSignature,
    /// Session missing/expired rather than a signing problem.
    SessionRejected,
}

/// Classify a refusal so the UI can be honest about WHY a call
/// failed instead of showing a generic error or fake success.
pub fn classify_signing_error(status: u16, body_text: &str) -> Option<SigningRequirement> {
    let lower = body_text.to_lowercase();
    if lower.contains("x-bogus")
        || lower.contains("x-gnarly")
        || lower.contains("signature")
        || lower.contains("sign")
            && (lower.contains("invalid")
                || lower.contains("required")
                || lower.contains("missing"))
    {
        return Some(SigningRequirement::AntiBotSignature);
    }
    if status == 401 || lower.contains("session") && lower.contains("expired") {
        return Some(SigningRequirement::SessionRejected);
    }
    if status == 403 {
        // Unsigned webcast calls are commonly refused with a bare
        // 403; treat it as the signing wall, stated as likely.
        return Some(SigningRequirement::AntiBotSignature);
    }
    None
}

pub fn signing_error_message(req: SigningRequirement, what: &str) -> String {
    match req {
        SigningRequirement::AntiBotSignature => format!(
            "{what} was refused by the platform, likely because it requires anti-bot request signing (X-Bogus/X-Gnarly) that AdiStudio does not forge and will not outsource to a third-party signer with your session. Nothing was faked; use the official TikTok surface for this action."
        ),
        SigningRequirement::SessionRejected => format!(
            "{what} was refused because the session is missing or expired. Sign in again as yourself."
        ),
    }
}

// ----- Manage Broadcast metadata (mid-live edit) -----

/// Official LIVE Studio limits: title up to 32 characters, LIVE
/// introduction up to 150 characters.
pub const BROADCAST_TITLE_MAX_CHARS: usize = 32;
pub const BROADCAST_INTRO_MAX_CHARS: usize = 150;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastMetadata {
    pub title: String,
    pub category: String,
    pub topic: String,
    pub introduction: String,
}
impl BroadcastMetadata {
    pub fn validate(&self) -> Result<(), String> {
        if self.title.trim().is_empty() {
            return Err("Broadcast title must not be empty.".into());
        }
        if self.title.chars().count() > BROADCAST_TITLE_MAX_CHARS {
            return Err(format!(
                "Broadcast title is {} characters; TikTok LIVE titles allow up to {BROADCAST_TITLE_MAX_CHARS}.",
                self.title.chars().count()
            ));
        }
        if self.introduction.chars().count() > BROADCAST_INTRO_MAX_CHARS {
            return Err(format!(
                "LIVE introduction allows up to {BROADCAST_INTRO_MAX_CHARS} characters."
            ));
        }
        Ok(())
    }
    /// Form body for room create/update (url-encoded).
    pub fn form_body(&self, room_id: &str) -> String {
        format!(
            "room_id={}&title={}&category={}&topic={}&introduction={}",
            url_encode(room_id),
            url_encode(self.title.trim()),
            url_encode(self.category.trim()),
            url_encode(self.topic.trim()),
            url_encode(self.introduction.trim())
        )
    }
}

/// Pure parser for a room-update payload (offline-testable).
pub fn parse_broadcast_update_json(json: &serde_json::Value) -> Result<String, String> {
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code == 0 {
        Ok("Broadcast updated".into())
    } else {
        Err(format!(
            "Broadcast update refused by platform: {}",
            json["message"].as_str().unwrap_or("unknown")
        ))
    }
}

/// Pure parser for a room-info payload (offline-testable).
pub fn parse_broadcast_metadata_json(json: &serde_json::Value) -> BroadcastMetadata {
    let data = &json["data"];
    let room = if data["room"].is_object() {
        &data["room"]
    } else {
        data
    };
    BroadcastMetadata {
        title: room["title"].as_str().unwrap_or("").to_owned(),
        category: room["category"].as_str().unwrap_or("").to_owned(),
        topic: room["topic"].as_str().unwrap_or("").to_owned(),
        introduction: room["introduction"]
            .as_str()
            .or_else(|| room["live_introduction"].as_str())
            .unwrap_or("")
            .to_owned(),
    }
}

/// Read current room metadata for the user's own room.
pub fn fetch_broadcast_metadata(
    session: &Session,
    room_id: &str,
) -> Result<BroadcastMetadata, String> {
    if room_id.trim().is_empty() {
        return Err("No live room yet. Start LIVE first, then edit Manage Broadcast.".into());
    }
    let path = prepare_platform_path(
        session,
        &format!(
            "/webcast/room/info/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en&room_id={}",
            url_encode(room_id.trim())
        ),
    );
    let resp = https_request(
        "GET",
        "webcast.tiktok.com",
        &path,
        &auth_headers(session),
        None,
    )?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Reading broadcast metadata"));
    }
    Ok(parse_broadcast_metadata_json(&resp.json()?))
}

/// Mid-live metadata edit. No publicly documented endpoint exists;
/// this posts the validated metadata to the room/update shape and
/// surfaces the platform's real answer (including signing or
/// eligibility refusals). It never reports success it did not get.
pub fn update_broadcast_metadata(
    session: &Session,
    room_id: &str,
    metadata: &BroadcastMetadata,
) -> Result<String, String> {
    if room_id.trim().is_empty() {
        return Err("No live room yet. Start LIVE first, then edit Manage Broadcast.".into());
    }
    metadata.validate()?;
    let body = metadata.form_body(room_id.trim());
    let mut headers = auth_headers(session);
    headers.push((
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    ));
    let path = prepare_platform_path(
        session,
        "/webcast/room/update/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
    );
    let resp = https_request(
        "POST",
        "webcast.tiktok.com",
        &path,
        &headers,
        Some(body.as_bytes()),
    )?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Broadcast metadata update"));
    }
    parse_broadcast_update_json(&resp.json()?)
}

// ----- LIVE Goal (official goal bar) + mid-live title (1.0.4) -----
// Endpoint/payload FACTS from clean-license references (see
// RESEARCH_104_PLATFORM.md + THIRD_PARTY_NOTICES.md):
// * HadesVks/Projecto-9x (MIT): webcast/goal/commit/ (status=2
//   active, status=4 cancel, max 3 subgoals {id,type,target},
//   description <=80 chars; >3 subgoals rejected status_code
//   10014), webcast/goal/pin/ {room_id, goal_id, sub_goal_id,
//   type}, webcast/goal/get/ ?type=1&goal_scene=1&room_id=..
//   Response: data.goal / data.ongoing_goal {id_str, description,
//   sub_goals[{id_str, pin_info{pin_ready_time}}]}.
//   Only payload facts were taken; none of that repo's
//   multi-account/stealth code or behaviour is used here.
// * PedroZamecki/streamerz (MIT): POST webcast/room/update_room/
//   JSON {title, room_id} changes the title (author notes live
//   acceptance was still unverified on a real broadcast).
// AdiStudio sends these unsigned with the user's OWN session +
// msToken from that session only (no signer, no third party).
// The platform may refuse (signing/eligibility/region); refusals
// are surfaced verbatim, never faked. Unofficial: account risk.

pub const LIVE_GOAL_STATUS_ACTIVE: i64 = 2;
pub const LIVE_GOAL_STATUS_CANCEL: i64 = 4;
pub const LIVE_GOAL_MAX_SUBGOALS: usize = 3;
pub const LIVE_GOAL_DESCRIPTION_MAX: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveGoalSubgoal {
    /// gift id the subgoal tracks
    pub gift_id: u64,
    /// subgoal type (1 = gift, as used by the reference payload)
    pub kind: i64,
    pub target: u64,
}
impl LiveGoalSubgoal {
    pub fn validate(&self) -> Result<(), String> {
        if self.gift_id == 0 {
            return Err("LIVE Goal subgoal needs a gift id (pick a gift first).".into());
        }
        if self.target == 0 || self.target > 999_999 {
            return Err("LIVE Goal target must be between 1 and 999999.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveGoalState {
    pub goal_id: String,
    pub description: String,
    pub status: i64,
    /// (sub_goal_id, gift_id, target, current) as reported, best effort
    pub subgoals: Vec<(String, u64, u64, u64)>,
    pub pinned_sub_goal_id: String,
}
impl LiveGoalState {
    pub fn summary(&self) -> String {
        if self.goal_id.is_empty() {
            return "No active LIVE Goal reported by the platform.".into();
        }
        let subs = self
            .subgoals
            .iter()
            .map(|(id, gift, target, current)| format!("sub {id}: gift {gift} {current}/{target}"))
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "LIVE Goal {} (status {}): {}{}",
            self.goal_id,
            self.status,
            self.description,
            if subs.is_empty() {
                String::new()
            } else {
                format!(" [{subs}]")
            }
        )
    }
}

fn numeric_id(value: &serde_json::Value) -> String {
    value
        .as_str()
        .map(|s| s.to_owned())
        .or_else(|| value.as_i64().map(|n| n.to_string()))
        .or_else(|| value.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

/// Pure payload builder for goal/commit (offline-testable).
pub fn live_goal_commit_payload(
    room_id: &str,
    description: &str,
    subgoals: &[LiveGoalSubgoal],
    status: i64,
    goal_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let room: u64 = room_id
        .trim()
        .parse()
        .map_err(|_| "No live room yet. Go LIVE / Connect Live Feed first.".to_string())?;
    if room == 0 {
        return Err("No live room yet. Go LIVE / Connect Live Feed first.".into());
    }
    if status != LIVE_GOAL_STATUS_ACTIVE && status != LIVE_GOAL_STATUS_CANCEL {
        return Err(format!(
            "Unsupported LIVE Goal status {status} (2=active, 4=cancel)."
        ));
    }
    if subgoals.len() > LIVE_GOAL_MAX_SUBGOALS {
        return Err(format!(
            "LIVE Goal allows at most {LIVE_GOAL_MAX_SUBGOALS} subgoals; the platform rejects more (status_code 10014)."
        ));
    }
    if status == LIVE_GOAL_STATUS_ACTIVE && subgoals.is_empty() {
        return Err("Add at least one subgoal (gift + target) for the LIVE Goal.".into());
    }
    for sg in subgoals {
        sg.validate()?;
    }
    let description: String = description
        .trim()
        .chars()
        .take(LIVE_GOAL_DESCRIPTION_MAX)
        .collect();
    let mut payload = serde_json::json!({
        "room_id": room,
        "room_id_str": room.to_string(),
        "type": 1,
        "status": status,
        "description": description,
    });
    if let Some(gid) = goal_id.filter(|g| !g.trim().is_empty()) {
        let gid_num: u64 = gid
            .trim()
            .parse()
            .map_err(|_| "Invalid LIVE Goal id.".to_string())?;
        payload["goal_id"] = serde_json::json!(gid_num);
        payload["goal_id_str"] = serde_json::json!(gid_num.to_string());
    }
    if !subgoals.is_empty() {
        payload["subgoals"] = serde_json::Value::Array(
            subgoals
                .iter()
                .map(|sg| {
                    serde_json::json!({
                        "id": sg.gift_id,
                        "type": sg.kind,
                        "target": sg.target,
                    })
                })
                .collect(),
        );
    }
    Ok(payload)
}

/// Pure payload builder for goal/pin (offline-testable).
pub fn live_goal_pin_payload(
    room_id: &str,
    goal_id: &str,
    sub_goal_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let room: u64 = room_id
        .trim()
        .parse()
        .map_err(|_| "No live room yet. Go LIVE / Connect Live Feed first.".to_string())?;
    let goal: u64 = goal_id
        .trim()
        .parse()
        .map_err(|_| "No LIVE Goal id yet. Create or refresh the goal first.".to_string())?;
    let mut payload = serde_json::json!({
        "room_id": room,
        "room_id_str": room.to_string(),
        "goal_id": goal,
        "goal_id_str": goal.to_string(),
        "type": 1,
    });
    if let Some(sg) = sub_goal_id.filter(|g| !g.trim().is_empty()) {
        let sg_num: u64 = sg
            .trim()
            .parse()
            .map_err(|_| "Invalid sub-goal id.".to_string())?;
        payload["sub_goal_id"] = serde_json::json!(sg_num);
        payload["sub_goal_id_str"] = serde_json::json!(sg_num.to_string());
    }
    Ok(payload)
}

/// Pure parser for goal/get + goal/commit responses (offline-testable).
pub fn parse_live_goal_json(json: &serde_json::Value) -> Result<LiveGoalState, String> {
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code != 0 {
        let msg = json["data"]["message"]
            .as_str()
            .or_else(|| json["data"]["prompts"].as_str())
            .or_else(|| json["message"].as_str())
            .unwrap_or("unknown");
        return Err(format!(
            "LIVE Goal refused by platform (status_code={code}): {msg}"
        ));
    }
    let data = &json["data"];
    let goal = if data["ongoing_goal"].is_object() {
        &data["ongoing_goal"]
    } else if data["goal"].is_object() {
        &data["goal"]
    } else {
        data
    };
    let mut state = LiveGoalState {
        goal_id: numeric_id(&goal["id_str"]).if_empty_then(|| numeric_id(&goal["id"])),
        description: goal["description"].as_str().unwrap_or("").to_owned(),
        status: goal["status"].as_i64().unwrap_or(0),
        ..Default::default()
    };
    if let Some(subs) = goal["sub_goals"]
        .as_array()
        .or_else(|| goal["subgoals"].as_array())
    {
        for item in subs {
            let sub_id = numeric_id(&item["id_str"]).if_empty_then(|| numeric_id(&item["id"]));
            let gift_id = item["gift_id"]
                .as_u64()
                .or_else(|| item["id"].as_u64())
                .unwrap_or(0);
            let target = item["target"].as_u64().unwrap_or(0);
            let current = item["current"]
                .as_u64()
                .or_else(|| item["count"].as_u64())
                .or_else(|| item["progress"].as_u64())
                .unwrap_or(0);
            if item["pin_info"]["is_pinned"].as_bool() == Some(true) {
                state.pinned_sub_goal_id = sub_id.clone();
            }
            state.subgoals.push((sub_id, gift_id, target, current));
        }
    }
    Ok(state)
}

trait IfEmptyThen {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String;
}
impl IfEmptyThen for String {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String {
        if self.is_empty() {
            f()
        } else {
            self
        }
    }
}

fn goal_post(
    session: &Session,
    path: &str,
    payload: &serde_json::Value,
    what: &str,
) -> Result<LiveGoalState, String> {
    let mut headers = auth_headers(session);
    headers.push(("Content-Type".into(), "application/json".into()));
    let full = prepare_platform_path(
        session,
        &format!("{path}?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en"),
    );
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let resp = https_request("POST", "webcast.tiktok.com", &full, &headers, Some(&body))?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, what));
    }
    parse_live_goal_json(&resp.json()?)
}

/// Create/activate (status=2) or cancel (status=4) the official
/// LIVE Goal for the user's own live room. Unofficial; refusal
/// (signing/eligibility/region) is returned honestly.
pub fn commit_live_goal(
    session: &Session,
    room_id: &str,
    description: &str,
    subgoals: &[LiveGoalSubgoal],
    status: i64,
    goal_id: Option<&str>,
) -> Result<LiveGoalState, String> {
    let payload = live_goal_commit_payload(room_id, description, subgoals, status, goal_id)?;
    goal_post(
        session,
        "/webcast/goal/commit/",
        &payload,
        "LIVE Goal update",
    )
}

pub fn pin_live_goal(
    session: &Session,
    room_id: &str,
    goal_id: &str,
    sub_goal_id: Option<&str>,
) -> Result<LiveGoalState, String> {
    let payload = live_goal_pin_payload(room_id, goal_id, sub_goal_id)?;
    goal_post(session, "/webcast/goal/pin/", &payload, "LIVE Goal pin")
}

pub fn fetch_live_goal(session: &Session, room_id: &str) -> Result<LiveGoalState, String> {
    let room = room_id.trim();
    if room.is_empty() {
        return Err("No live room yet. Go LIVE / Connect Live Feed first.".into());
    }
    let path = prepare_platform_path(
        session,
        &format!(
            "/webcast/goal/get/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en&type=1&goal_scene=1&room_id={}",
            url_encode(room)
        ),
    );
    let resp = https_request(
        "GET",
        "webcast.tiktok.com",
        &path,
        &auth_headers(session),
        None,
    )?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Reading LIVE Goal"));
    }
    parse_live_goal_json(&resp.json()?)
}

/// Pure payload builder for room/update_room (offline-testable).
pub fn update_room_title_payload(room_id: &str, title: &str) -> Result<serde_json::Value, String> {
    let room = room_id.trim();
    if room.is_empty() {
        return Err("No live room yet. Go LIVE / Connect Live Feed first.".into());
    }
    let title = title.trim();
    if title.is_empty() {
        return Err("Broadcast title must not be empty.".into());
    }
    if title.chars().count() > BROADCAST_TITLE_MAX_CHARS {
        return Err(format!(
            "Broadcast title is {} characters; TikTok LIVE titles allow up to {BROADCAST_TITLE_MAX_CHARS}.",
            title.chars().count()
        ));
    }
    // room_id as number when numeric (streamerz fact), else string.
    let room_value = match room.parse::<u64>() {
        Ok(n) => serde_json::json!(n),
        Err(_) => serde_json::json!(room),
    };
    Ok(serde_json::json!({ "title": title, "room_id": room_value }))
}

/// Pure parser for an update_room response (offline-testable).
pub fn parse_update_room_json(json: &serde_json::Value) -> Result<String, String> {
    let code = json["status_code"].as_i64().unwrap_or(-1);
    if code == 0 {
        Ok("Title updated on the platform (update_room accepted).".into())
    } else {
        let msg = json["data"]["message"]
            .as_str()
            .or_else(|| json["message"].as_str())
            .unwrap_or("unknown");
        Err(format!(
            "Mid-live title update refused by platform (status_code={code}): {msg}. Title may only be changeable before LIVE or in the official app; nothing was faked."
        ))
    }
}

/// Mid-live title update, first path: POST webcast/room/update_room/
/// {title, room_id} (streamerz MIT fact; live acceptance still
/// unverified until tested on the user's own LIVE). On success the
/// new title is verified via room/info when readable. Category /
/// topic have no such endpoint and are not claimed.
pub fn update_room_title_mid_live(
    session: &Session,
    room_id: &str,
    title: &str,
) -> Result<String, String> {
    let payload = update_room_title_payload(room_id, title)?;
    let mut headers = auth_headers(session);
    headers.push(("Content-Type".into(), "application/json".into()));
    let path = prepare_platform_path(
        session,
        "/webcast/room/update_room/?aid=1988&app_name=tiktok_web&device_platform=web_pc&language=en",
    );
    let body = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let resp = https_request("POST", "webcast.tiktok.com", &path, &headers, Some(&body))?;
    if let Some(req) = classify_signing_error(resp.status, &resp.text()) {
        return Err(signing_error_message(req, "Mid-live title update"));
    }
    let msg = parse_update_room_json(&resp.json()?)?;
    // Verify via room/info when possible; a read failure does not
    // undo the accepted update, it is reported alongside.
    match fetch_broadcast_metadata(session, room_id) {
        Ok(meta) if !meta.title.is_empty() => Ok(format!(
            "{msg} Verified title now reads: \"{}\"",
            meta.title
        )),
        Ok(_) => Ok(format!(
            "{msg} (room/info returned no title to verify against)"
        )),
        Err(e) => Ok(format!("{msg} (could not verify via room/info: {e})")),
    }
}

/// Signing posture, stated in UI/README (1.0.4): there is no
/// clean-room X-Bogus/X-Gnarly signer; deobfuscation-derived ports
/// are not copied and the session is never sent to a third-party
/// signer. Read paths run unsigned; only the user's own session
/// msToken/verifyFp are attached, only to TikTok hosts.
pub const SIGNING_POSTURE: &str = "No request signer: AdiStudio does not forge X-Bogus/X-Gnarly signatures and never sends your session to a third-party signer. Read paths (Live Feed, room/goal reads) run unsigned with only your own session msToken; signing-protected writes may be refused by the platform and the refusal is shown honestly.";

#[cfg(test)]
mod platform_gap_tests {
    use super::*;

    fn plan() -> BoostPlan {
        BoostPlan {
            goal: BoostGoal::BoostLiveViews,
            budget_minor: 50_000,
            currency: "IDR".into(),
            duration_minutes: 60,
            audience: BoostAudience::default(),
            use_promotion_pack: false,
        }
    }

    #[test]
    fn boost_eligibility_and_confirmation_gate() {
        assert_eq!(
            boost_live_eligibility(Some(20), Some(1_500)),
            BoostEligibility::Eligible
        );
        assert!(matches!(
            boost_live_eligibility(Some(17), Some(9_999)),
            BoostEligibility::Ineligible(_)
        ));
        assert!(matches!(
            boost_live_eligibility(Some(30), Some(999)),
            BoostEligibility::Ineligible(_)
        ));
        assert!(matches!(
            boost_live_eligibility(None, None),
            BoostEligibility::Unknown(_)
        ));
        // No handoff without the explicit typed phrase.
        assert!(BoostPurchaseConfirmation::new(plan(), "yes").is_err());
        let ok = BoostPurchaseConfirmation::new(plan(), BOOST_CONFIRM_PHRASE).unwrap();
        let handoff = boost_purchase_handoff(&ok);
        assert_eq!(
            handoff.official_url,
            "https://www.tiktok.com/promote/web/main"
        );
        assert_eq!(handoff.qr_payload, handoff.official_url);
        assert!(!handoff.official_url.contains("session"));
        let mut bad = plan();
        bad.budget_minor = 0;
        assert!(bad.validate().is_err());
        bad = plan();
        bad.audience.age_min = Some(16);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn boost_status_parse() {
        let none = parse_boost_status_json(&serde_json::json!({"message": "ok", "data": {}}));
        assert_eq!(none.active, None);
        assert!(none.summary.contains("no active Boost"));
        let active = parse_boost_status_json(&serde_json::json!({"data": {"is_active": true}}));
        assert_eq!(active.active, Some(true));
    }

    #[test]
    fn viewer_wishes_rules_and_points() {
        let opts = vec![
            WishOption {
                label: "Dance".into(),
                gift_id: 1,
                gift_name: "Rose".into(),
            },
            WishOption {
                label: "Song".into(),
                gift_id: 2,
                gift_name: "Heart".into(),
            },
        ];
        assert!(ViewerWishes::new(opts[..1].to_vec(), WishGiftBarLayout::Vertical).is_err());
        let dup = vec![opts[0].clone(), opts[0].clone()];
        assert!(ViewerWishes::new(dup, WishGiftBarLayout::Vertical).is_err());
        let mut w = ViewerWishes::new(opts, WishGiftBarLayout::Vertical).unwrap();
        assert!(!w.apply_gift(1, 3, 10)); // not started yet
        w.start();
        assert!(w.apply_gift(1, 3, 10)); // 30 points
        assert!(w.apply_gift(2, 5, 0)); // unknown value: zero points, count kept
        assert!(!w.apply_gift(99, 1, 100)); // unmapped gift
        let board = w.leaderboard();
        assert_eq!(board[0].label, "Dance");
        assert_eq!(board[0].points, 30);
        assert_eq!(board[1].points, 0, "unknown value must not invent coins");
        assert_eq!(board[1].gift_count, 5);
        assert_eq!(
            recommended_wish_layout(true, true),
            WishGiftBarLayout::Vertical
        );
        assert_eq!(
            recommended_wish_layout(false, true),
            WishGiftBarLayout::Horizontal
        );
    }

    #[test]
    fn gift_catalog_and_metadata_parse() {
        let gifts = parse_gift_catalog_json(&serde_json::json!({
            "data": {"gifts": [
                {"id": 5655, "name": "Rose", "diamond_count": 1},
                {"id": "7", "name": "Heart", "diamond_count": 5},
                {"id": 0, "name": "Bogus", "diamond_count": 9}
            ]}
        }));
        assert_eq!(gifts.len(), 2);
        assert_eq!(gifts[0].name, "Rose");
        assert!(parse_gift_catalog_json(&serde_json::json!({"data": {}})).is_empty());
        let meta = parse_broadcast_metadata_json(&serde_json::json!({
            "data": {"room": {"title": "Halo", "topic": "Gaming", "live_introduction": "intro"}}
        }));
        assert_eq!(meta.title, "Halo");
        assert_eq!(meta.introduction, "intro");
        assert!(parse_broadcast_update_json(&serde_json::json!({"status_code": 0})).is_ok());
        assert!(parse_broadcast_update_json(
            &serde_json::json!({"status_code": 5, "message": "no"})
        )
        .is_err());
    }

    #[test]
    fn broadcast_push_url_variants_and_category() {
        // 1.0.49: no-push-url must not be a dead end from response
        // nesting or an Indonesian category name.
        assert_eq!(normalize_broadcast_category("Edukasi"), "Education");
        assert_eq!(normalize_broadcast_category("musik"), "Music");
        assert_eq!(normalize_broadcast_category(""), "");
        let a = serde_json::json!({"data":{"id_str":"42","stream_url":{"rtmp_push_url":"rtmp://push.example/stage/key1"}}});
        assert_eq!(find_push_url(&a).unwrap(), "rtmp://push.example/stage/key1");
        assert_eq!(broadcast_room_id(&a), "42");
        let b = serde_json::json!({"data":{"room":{"id":77},"stream_url":{"rtmps_push_url":"rtmps://push.example/stage/key2"}}});
        assert_eq!(find_push_url(&b).unwrap(), "rtmps://push.example/stage/key2");
        assert_eq!(broadcast_room_id(&b), "77");
        let none = serde_json::json!({"status_code":1,"message":"no push url","data":{}});
        assert!(find_push_url(&none).is_none());
        assert_eq!(split_push_url("rtmp://h/stage/k"),
            ("rtmp://h/stage".into(), "k".into()));
    }

    #[test]
    fn metadata_validation_limits() {
        let ok = BroadcastMetadata {
            title: "Live santai".into(),
            ..Default::default()
        };
        assert!(ok.validate().is_ok());
        let long = BroadcastMetadata {
            title: "x".repeat(33),
            ..Default::default()
        };
        assert!(long.validate().is_err());
        let body = ok.form_body("123");
        assert!(body.contains("room_id=123"));
        assert!(body.contains("title=Live+santai"));
    }

    #[test]
    fn signing_plumbing_ms_token_and_classification() {
        let mut session = Session::default();
        session.cookies.insert("sessionid".into(), "secret".into());
        session.cookies.insert("msToken".into(), "tok123".into());
        session
            .cookies
            .insert("s_v_web_id".into(), "verify_abc".into());
        let path = prepare_platform_path(&session, "/webcast/room/update/?aid=1988");
        assert!(path.contains("msToken=tok123"));
        assert!(path.contains("verifyFp=verify_abc"));
        assert!(!path.contains("secret")); // session id never in URL
                                           // idempotent: no duplicate keys
        let again = prepare_platform_path(&session, &path);
        assert_eq!(again.matches("msToken=").count(), 1);
        assert_eq!(
            classify_signing_error(403, ""),
            Some(SigningRequirement::AntiBotSignature)
        );
        assert_eq!(
            classify_signing_error(200, "invalid signature"),
            Some(SigningRequirement::AntiBotSignature)
        );
        assert_eq!(classify_signing_error(200, "{\"status_code\":0}"), None);
        let params = web_client_params(&session);
        assert!(params.iter().any(|(k, v)| k == "msToken" && v == "tok123"));
    }

    #[test]
    fn live_goal_payloads_and_parse() {
        let subs = vec![
            LiveGoalSubgoal {
                gift_id: 5655,
                kind: 1,
                target: 50,
            },
            LiveGoalSubgoal {
                gift_id: 5487,
                kind: 1,
                target: 15,
            },
        ];
        let payload =
            live_goal_commit_payload("123456", "Meta LIVE", &subs, LIVE_GOAL_STATUS_ACTIVE, None)
                .unwrap();
        assert_eq!(payload["room_id"], 123456);
        assert_eq!(payload["room_id_str"], "123456");
        assert_eq!(payload["type"], 1);
        assert_eq!(payload["status"], 2);
        assert_eq!(payload["subgoals"][0]["id"], 5655);
        assert_eq!(payload["subgoals"][0]["target"], 50);
        // cancel carries goal id + status 4
        let cancel =
            live_goal_commit_payload("123456", "", &[], LIVE_GOAL_STATUS_CANCEL, Some("987"))
                .unwrap();
        assert_eq!(cancel["status"], 4);
        assert_eq!(cancel["goal_id_str"], "987");
        // >3 subgoals rejected locally (platform: status_code 10014)
        let four = vec![subs[0].clone(); 4];
        assert!(live_goal_commit_payload("1", "x", &four, 2, None).is_err());
        assert!(live_goal_commit_payload("", "x", &subs, 2, None).is_err());
        assert!(live_goal_commit_payload("1", "x", &[], 2, None).is_err());
        // pin payload
        let pin = live_goal_pin_payload("123456", "987", Some("555")).unwrap();
        assert_eq!(pin["sub_goal_id_str"], "555");
        assert_eq!(pin["type"], 1);
        assert!(live_goal_pin_payload("123456", "", None).is_err());
        // parse commit/get sample responses
        let state = parse_live_goal_json(&serde_json::json!({
            "status_code": 0,
            "data": {"goal": {"id_str": "987", "description": "Meta LIVE", "status": 2,
                "sub_goals": [{"id_str": "555", "gift_id": 5655, "target": 50, "current": 3,
                               "pin_info": {"is_pinned": true}}]}}
        }))
        .unwrap();
        assert_eq!(state.goal_id, "987");
        assert_eq!(state.subgoals.len(), 1);
        assert_eq!(state.pinned_sub_goal_id, "555");
        assert!(state.summary().contains("3/50"));
        let ongoing = parse_live_goal_json(&serde_json::json!({
            "status_code": 0, "data": {"ongoing_goal": {"id": 42, "description": "d"}}
        }))
        .unwrap();
        assert_eq!(ongoing.goal_id, "42");
        // platform refusal surfaced with its code/message
        let err = parse_live_goal_json(&serde_json::json!({
            "status_code": 10014, "data": {"message": "too many subgoals"}
        }))
        .unwrap_err();
        assert!(err.contains("10014") && err.contains("too many"));
    }

    #[test]
    fn update_room_title_payload_and_parse() {
        let payload = update_room_title_payload("123456", "Judul baru").unwrap();
        assert_eq!(payload["title"], "Judul baru");
        assert_eq!(payload["room_id"], 123456);
        assert!(update_room_title_payload("", "x").is_err());
        assert!(update_room_title_payload("1", "   ").is_err());
        assert!(update_room_title_payload("1", &"x".repeat(33)).is_err());
        assert!(parse_update_room_json(&serde_json::json!({"status_code": 0})).is_ok());
        let err = parse_update_room_json(&serde_json::json!({
            "status_code": 7, "message": "not allowed"
        }))
        .unwrap_err();
        assert!(err.contains("not allowed"));
        // signing posture: no signer, own msToken only
        assert!(SIGNING_POSTURE.contains("never sends your session"));
    }
}

#[cfg(test)]
mod dedupe_tests {
    use super::*;
    #[test]
    fn feed_dedupes_double_events() {
        let feed = LiveFeed::new();
        feed.push("chat", "Rina", "halo bang");
        feed.push("chat", "Rina", "halo bang"); // websocket + initial batch
        feed.push("share", "Rina", "shared the LIVE");
        feed.push("share", "Rina", "shared the LIVE");
        feed.push("join", "Budi", "joined");
        feed.push("join", "Budi", "joined");
        feed.push_gift("Rina", 5655, 1, 1);
        feed.push_gift("Rina", 5655, 1, 1);
        feed.push_gift("Rina", 5655, 2, 1); // combo grows: distinct
        feed.push("chat", "Rina", "beda teks");
        let st = poison_lock(&feed.state);
        assert_eq!(st.events.len(), 6, "events: {:?}", st.events.iter().map(|e| &e.kind).collect::<Vec<_>>());
    }

    #[test]
    fn deduped_gift_and_avatar_never_mutate_previous_event() {
        let feed = LiveFeed::new();
        // First gift lands with its name/avatar.
        feed.push_gift_full("Rina", 5655, 1, 1, "Rose", "https://a/1.png");
        // Duplicate (same user/id/count) with DIFFERENT name/avatar
        // must be dropped without touching the first event.
        feed.push_gift_full("Rina", 5655, 1, 1, "Galaxy", "https://a/2.png");
        // Same for chat avatar enrichment.
        feed.push_with_avatar("chat", "Budi", "halo", "https://a/b1.png");
        feed.push_with_avatar("chat", "Budi", "halo", "https://a/b2.png");
        let st = poison_lock(&feed.state);
        assert_eq!(st.events.len(), 2);
        assert_eq!(st.events[0].gift_name, "Rose");
        assert_eq!(st.events[0].avatar_url, "https://a/1.png");
        assert_eq!(st.events[0].text, "sent Rose x1");
        assert_eq!(st.events[1].avatar_url, "https://a/b1.png");
        drop(st);
        // push returns seq / None on dedupe.
        assert!(feed.push_seq("chat", "Sari", "hai").is_some());
        assert!(feed.push_seq("chat", "Sari", "hai").is_none());
        assert!(feed.push_gift_seq("Sari", 7, 1, 5).is_some());
        assert!(feed.push_gift_seq("Sari", 7, 1, 5).is_none());
    }

    #[test]
    fn history_events_flagged_and_never_count_goal() {
        let feed = LiveFeed::new();
        let _ = feed.push_history("chat", "Rina", "pesan lama");
        feed.push_gift_full_history("Rina", 5655, 3, 10, "Rose", "", true);
        feed.push_gift_full("Budi", 5655, 2, 0, "Rose", ""); // unknown value
        feed.push_gift_full("Sari", 5655, 2, 10, "Rose", ""); // known value
        let st = poison_lock(&feed.state);
        assert!(st.events[0].history && st.events[1].history);
        assert!(!st.events[2].history && !st.events[3].history);
        // History gift: 0. Unknown value: 0. Known: 10 x 2.
        assert_eq!(st.events[1].goal_coins(), 0);
        assert_eq!(st.events[2].goal_coins(), 0);
        assert_eq!(st.events[3].goal_coins(), 20);
    }

    #[test]
    fn feed_reconnect_decision_resets_after_stable() {
        // Unstable failures climb, cap at 8.
        assert_eq!(feed_reconnect_decision(0, false, false).unwrap().0, 1);
        assert_eq!(feed_reconnect_decision(7, false, false).unwrap().0, 8);
        assert!(feed_reconnect_decision(8, false, false).is_none());
        // Stable session (first frame seen) resets to attempt 1,
        // even after many prior failures; clean close reconnects.
        let (next, delay) = feed_reconnect_decision(8, true, false).unwrap();
        assert_eq!(next, 1);
        assert_eq!(delay, backoff_delay(1));
        // Fatal never reconnects, stable or not.
        assert!(feed_reconnect_decision(0, true, true).is_none());
        assert!(feed_reconnect_decision(0, false, true).is_none());
    }
}
