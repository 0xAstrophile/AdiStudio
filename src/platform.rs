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
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CRYPT_INTEGER_BLOB,
        };
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB::default();
            if CryptProtectData(&input, None, None, None, None, 0, &mut output).is_ok() {
                let out = std::slice::from_raw_parts(
                    output.pbData,
                    output.cbData as usize,
                )
                .to_vec();
                windows::Win32::Foundation::LocalFree(Some(
                    windows::Win32::Foundation::HLOCAL(output.pbData as *mut _),
                ));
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
        use windows::Win32::Security::Cryptography::{
            CryptUnprotectData, CRYPT_INTEGER_BLOB,
        };
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB::default();
            if CryptUnprotectData(&input, None, None, None, None, 0, &mut output).is_ok() {
                let out = std::slice::from_raw_parts(
                    output.pbData,
                    output.cbData as usize,
                )
                .to_vec();
                windows::Win32::Foundation::LocalFree(Some(
                    windows::Win32::Foundation::HLOCAL(output.pbData as *mut _),
                ));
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

pub fn https_request(
    method: &str,
    host: &str,
    path_and_query: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<HttpResponse, String> {
    let tcp = TcpStream::connect((host, 443))
        .map_err(|e| format!("Could not connect to {host}: {e}"))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(15))).ok();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| "Invalid host")?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS setup failed: {e}"))?;
    let mut io = rustls::StreamOwned::new(conn, tcp);
    let mut req = format!(
        "{method} {path_and_query} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {USER_AGENT}\r\nAccept: application/json, text/plain, */*\r\nConnection: close\r\n"
    );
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
        io.write_all(b).map_err(|e| format!("Request failed: {e}"))?;
    }
    io.flush().ok();
    let mut raw = Vec::new();
    let _ = io.read_to_end(&mut raw);
    parse_http_response(&raw)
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
        let Some(tag) = varint(data, &mut pos) else { break };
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
                let Some(len) = varint(data, &mut pos) else { break };
                let len = len as usize;
                if pos + len > data.len() {
                    break;
                }
                out.push((field, ProtoValue::Bytes(data[pos..pos + len].to_vec())));
                pos += len;
            }
            5 => {
                if pos + 4 > data.len() { break; }
                out.push((
                    field,
                    ProtoValue::Fixed32(u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap())),
                ));
                pos += 4;
            }
            1 => {
                if pos + 8 > data.len() { break; }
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
    fn chunked_decode() {
        assert_eq!(decode_chunked(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }
}

// ---------- live feed (chat / gifts / follows / likes / viewers) ----------

#[derive(Clone, Debug)]
pub struct LiveEvent {
    pub kind: String, // chat, gift, follow, like, join, system
    pub user: String,
    pub text: String,
}

#[derive(Default)]
pub struct LiveState {
    pub events: Vec<LiveEvent>,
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
}
impl LiveFeed {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&self, kind: &str, user: &str, text: &str) {
        let mut st = self.state.lock().unwrap();
        st.events.push(LiveEvent {
            kind: kind.into(),
            user: user.into(),
            text: text.into(),
        });
        if st.events.len() > 300 {
            let excess = st.events.len() - 300;
            st.events.drain(..excess);
        }
    }
    pub fn disconnect(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let mut st = self.state.lock().unwrap();
        st.connected = false;
        st.status = "Disconnected".into();
    }
    /// Connect to the live room of `username` (own account) and stream
    /// chat/gift/follow/like/viewer events over the webcast websocket.
    pub fn connect(&self, session: Session, username: String) {
        self.stop.store(false, std::sync::atomic::Ordering::SeqCst);
        let feed = self.clone();
        std::thread::spawn(move || {
            feed.push("system", "", &format!("Connecting to @{username} live room..."));
            match resolve_room_id(&session, &username) {
                Ok(room_id) => {
                    {
                        let mut st = feed.state.lock().unwrap();
                        st.room_id = room_id.clone();
                        st.status = format!("Room {room_id} found, opening event stream...");
                    }
                    if let Err(e) = run_webcast_ws(&feed, &session, &room_id) {
                        feed.push("system", "", &format!("Live event stream ended: {e}"));
                        let mut st = feed.state.lock().unwrap();
                        st.connected = false;
                        st.status = e;
                    }
                }
                Err(e) => {
                    feed.push("system", "", &e);
                    let mut st = feed.state.lock().unwrap();
                    st.connected = false;
                    st.status = e;
                }
            }
        });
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
    let data = &json["data"];
    let room_id = data["liveRoom"]["roomId"]
        .as_str()
        .or_else(|| data["roomId"].as_str())
        .or_else(|| data["liveRoom"]["id"].as_str())
        .unwrap_or("")
        .to_owned();
    let status = data["liveRoom"]["status"].as_i64().unwrap_or(0);
    if room_id.is_empty() || room_id == "0" {
        return Err(format!(
            "No live room for @{user} yet. Start LIVE first (Manage Broadcast), then connect Live Feed. Platform said: {}",
            json["message"].as_str().unwrap_or("no room")
        ));
    }
    if status == 4 {
        return Err(format!("@{user} is not LIVE right now (room ended)."));
    }
    Ok(room_id)
}

/// Fetch webcast websocket URL + cursor via im/fetch (publicly
/// documented webcast protocol shape).
fn fetch_ws_url(session: &Session, room_id: &str) -> Result<(String, String), String> {
    let path = format!(
        "/webcast/im/fetch/?aid=1988&app_language=en&app_name=tiktok_web&browser_language=en-US&browser_name=Mozilla&browser_platform=Win32&channel=tiktok_web&cookie_enabled=true&device_platform=web_pc&history_comment_count=6&identity=audience&internal_ext=&is_fullscreen=false&is_page_visible=true&language=en&last_rtt=0&live_id=12&os=windows&priority_region=&region=ID&resp_content_type=protobuf&room_id={room_id}&screen_height=1080&screen_width=1920&tz_name=Asia%2FJakarta&webcast_language=en&webcast_sdk_version=1.3.0"
    );
    let resp = https_request("GET", "webcast.tiktok.com", &path, &auth_headers(session), None)?;
    if resp.status != 200 {
        return Err(format!(
            "Live event stream refused (HTTP {}). Session may be expired or protocol changed; sign in again.",
            resp.status
        ));
    }
    // protobuf WebcastResponse: field 10 = wsUrl? variants: parse all
    // strings and pick the wss:// one; field 2 = cursor, field 5 = internalExt
    let fields = proto_decode(&resp.body);
    let mut ws_url = String::new();
    let mut internal_ext = String::new();
    for (f, v) in &fields {
        if let ProtoValue::Bytes(b) = v {
            if let Ok(s) = String::from_utf8(b.clone()) {
                if s.starts_with("wss://") {
                    ws_url = s.clone();
                }
                if *f == 5 {
                    internal_ext = s;
                }
            }
        }
    }
    if ws_url.is_empty() {
        return Err(
            "Platform did not return a live event websocket (protocol may have changed or account is not eligible). No fake chat is shown."
                .into(),
        );
    }
    Ok((ws_url, internal_ext))
}

fn run_webcast_ws(feed: &LiveFeed, session: &Session, room_id: &str) -> Result<(), String> {
    let (ws_url, _ext) = fetch_ws_url(session, room_id)?;
    // parse wss://host/path?query
    let rest = ws_url.trim_start_matches("wss://");
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let tcp = TcpStream::connect((host, 443)).map_err(|e| format!("Websocket connect failed: {e}"))?;
    tcp.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| "Invalid websocket host")?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS failed: {e}"))?;
    let mut io = rustls::StreamOwned::new(conn, tcp);
    let key = base64_encode(&[7u8; 16]);
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {USER_AGENT}\r\nCookie: {}\r\n\r\n",
        session.cookie_header()
    );
    io.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    io.flush().ok();
    // read handshake headers
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
        match io.read(&mut byte) {
            Ok(0) => return Err("Websocket closed during handshake".into()),
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(format!("Websocket handshake failed: {e}")),
        }
    }
    if !String::from_utf8_lossy(&head).contains("101") {
        return Err(format!(
            "Live event websocket refused: {}",
            String::from_utf8_lossy(&head).lines().next().unwrap_or("")
        ));
    }
    {
        let mut st = feed.state.lock().unwrap();
        st.connected = true;
        st.status = "Live Feed connected".into();
    }
    feed.push("system", "", "Live Feed connected.");
    // frame loop
    while !feed.stop.load(std::sync::atomic::Ordering::SeqCst) {
        let Some((opcode, payload)) = ws_read_frame(&mut io)? else {
            break;
        };
        match opcode {
            2 => handle_push_frame(feed, &payload),
            9 => {
                let _ = ws_write_frame(&mut io, 10, &payload);
            }
            8 => break,
            _ => {}
        }
    }
    Ok(())
}

fn ws_read_frame(io: &mut impl Read) -> Result<Option<(u8, Vec<u8>)>, String> {
    let mut h = [0u8; 2];
    match io.read_exact(&mut h) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("Websocket read failed: {e}")),
    }
    let opcode = h[0] & 0x0f;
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

fn ws_write_frame(io: &mut impl Write, opcode: u8, payload: &[u8]) -> Result<(), String> {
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
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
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
fn handle_push_frame(feed: &LiveFeed, data: &[u8]) {
    let fields = proto_decode(data);
    let payload_type = proto_string(&fields, 2).unwrap_or_default();
    let Some(payload) = proto_bytes(&fields, 8) else {
        return;
    };
    if payload_type != "msg" {
        return;
    }
    let resp = proto_decode(payload);
    for (f, v) in &resp {
        if *f != 1 {
            continue;
        }
        let ProtoValue::Bytes(msg) = v else { continue };
        let mf = proto_decode(msg);
        let Some(mtype) = proto_string(&mf, 1) else { continue };
        let Some(body) = proto_bytes(&mf, 2) else { continue };
        handle_live_message(feed, &mtype, body);
    }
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

fn handle_live_message(feed: &LiveFeed, mtype: &str, body: &[u8]) {
    let f = proto_decode(body);
    match mtype {
        "WebcastChatMessage" => {
            let user = user_name(&f, 2);
            let text = proto_string(&f, 3).unwrap_or_default();
            if !text.is_empty() {
                feed.push("chat", &user, &text);
            }
        }
        "WebcastGiftMessage" => {
            let user = user_name(&f, 7);
            let gift_id = proto_varint(&f, 2).unwrap_or(0);
            let count = proto_varint(&f, 5).unwrap_or(1);
            feed.push("gift", &user, &format!("sent gift #{gift_id} x{count}"));
        }
        "WebcastSocialMessage" => {
            let user = user_name(&f, 2);
            feed.push("follow", &user, "followed / shared the LIVE");
        }
        "WebcastLikeMessage" => {
            let count = proto_varint(&f, 2).unwrap_or(1);
            let total = proto_varint(&f, 3).unwrap_or(0);
            let mut st = feed.state.lock().unwrap();
            if total > 0 {
                st.likes = total;
            } else {
                st.likes += count;
            }
        }
        "WebcastMemberMessage" => {
            let user = user_name(&f, 2);
            feed.push("join", &user, "joined");
        }
        "WebcastRoomUserSeqMessage" => {
            if let Some(viewers) = proto_varint(&f, 3).or_else(|| proto_varint(&f, 2)) {
                feed.state.lock().unwrap().viewers = viewers;
            }
        }
        _ => {}
    }
}

// ---------- account / QR login / broadcast / boost ----------

pub fn fetch_account(session: &mut Session) -> Result<String, String> {
    let path = "/passport/web/account/info/?aid=1459&account_sdk_source=web&sdk_version=2.1.8&language=en";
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
}

pub fn qr_login_start() -> Result<QrLogin, String> {
    let mut session = Session::default();
    // seed cookies
    if let Ok(resp) = https_request("GET", "www.tiktok.com", "/", &[], None) {
        absorb_set_cookies(&mut session, &resp);
    }
    let path = "/passport/web/get_qrcode/?aid=1459&account_sdk_source=web&sdk_version=2.1.8&language=en&verifyFp=&fp=";
    let resp = https_request("GET", "www.tiktok.com", path, &auth_headers(&session), None)?;
    absorb_set_cookies(&mut session, &resp);
    let json = resp.json().map_err(|e| {
        format!("QR login unavailable ({e}). Use Browser login (paste your own session cookie) instead.")
    })?;
    let data = &json["data"];
    let token = data["token"].as_str().unwrap_or("").to_owned();
    let qr_url = data["qrcode"].as_str().unwrap_or("").to_owned();
    if token.is_empty() || qr_url.is_empty() {
        return Err(format!(
            "QR login refused by platform: {}. Use Browser login instead.",
            json["message"].as_str().unwrap_or("no qrcode")
        ));
    }
    Ok(QrLogin {
        token,
        qr_url,
        session,
    })
}

/// Poll QR status. Ok(Some(session)) when scanned+confirmed.
pub fn qr_login_poll(qr: &mut QrLogin) -> Result<Option<Session>, String> {
    let path = format!(
        "/passport/web/check_qrconnect/?aid=1459&account_sdk_source=web&sdk_version=2.1.8&language=en&token={}",
        qr.token
    );
    let mut headers = auth_headers(&qr.session);
    if let Some(csrf) = qr.session.cookies.get("passport_csrf_token") {
        headers.push(("x-tt-passport-csrf-token".into(), csrf.clone()));
    }
    let resp = https_request("GET", "web-va.tiktok.com", &path, &headers, None)
        .or_else(|_| https_request("GET", "www.tiktok.com", &path, &headers, None))?;
    absorb_set_cookies(&mut qr.session, &resp);
    let json = resp.json()?;
    let status = json["data"]["status"].as_str().unwrap_or("");
    match status {
        "confirmed" | "success" => {
            let mut session = qr.session.clone();
            fetch_account(&mut session)?;
            Ok(Some(session))
        }
        "expired" => Err("QR code expired. Generate a new one.".into()),
        _ => Ok(None),
    }
}

pub struct BroadcastInfo {
    pub room_id: String,
    pub rtmp_url: String,
    pub stream_key: String,
    pub message: String,
}

/// Create a LIVE room for own account; returns push URL/key the
/// platform grants. Eligibility is the platform's decision.
pub fn create_broadcast(
    session: &Session,
    title: &str,
    category: &str,
    topic: &str,
) -> Result<BroadcastInfo, String> {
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
    let json = resp.json()?;
    let data = &json["data"];
    let room_id = data["id_str"]
        .as_str()
        .or_else(|| data["id"].as_str())
        .unwrap_or("")
        .to_owned();
    let push = data["stream_url"]["rtmp_push_url"]
        .as_str()
        .or_else(|| data["rtmp_push_url"].as_str())
        .unwrap_or("")
        .to_owned();
    if push.is_empty() {
        return Err(format!(
            "Platform did not grant a stream key (HTTP {}): {}. Your account may not be eligible for LIVE yet; AdiStudio cannot bypass that.",
            resp.status,
            json["message"].as_str().unwrap_or("no push url")
        ));
    }
    // split push url into server + key (last path segment)
    let (rtmp_url, stream_key) = match push.rfind('/') {
        Some(i) => (push[..i].to_owned(), push[i + 1..].to_owned()),
        None => (push.clone(), String::new()),
    };
    Ok(BroadcastInfo {
        room_id,
        rtmp_url,
        stream_key,
        message: "LIVE room created by platform".into(),
    })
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
