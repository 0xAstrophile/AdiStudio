//! Minimal RTMP/RTMPS publish client, written from scratch.
//! Supports: handshake, connect, createStream, publish, AVC + AAC FLV tags.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// Poison-tolerant lock (1.0.41): the sink error slot must stay
/// readable after any sender-thread panic.
pub(crate) fn poison_lock<T>(
    m: &std::sync::Mutex<T>,
) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct RtmpUrl {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub app: String,
    pub stream_key: String,
}

pub fn parse_url(url: &str, key_override: &str) -> Result<RtmpUrl, String> {
    let url = url.trim();
    let (tls, rest) = if let Some(r) = url.strip_prefix("rtmps://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("rtmp://") {
        (false, r)
    } else {
        return Err("Server URL must start with rtmp:// or rtmps://".into());
    };
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, p),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("Server URL has no host".into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (
            h.to_owned(),
            p.parse::<u16>().map_err(|_| "Invalid port in Server URL")?,
        ),
        _ => (authority.to_owned(), if tls { 443 } else { 1935 }),
    };
    let path = path.trim_matches('/');
    let key = key_override.trim();
    let (app, stream_key) = if !key.is_empty() {
        (path.to_owned(), key.to_owned())
    } else {
        match path.rsplit_once('/') {
            Some((a, k)) => (a.to_owned(), k.to_owned()),
            None => (path.to_owned(), String::new()),
        }
    };
    if app.is_empty() {
        return Err("Server URL has no application path (e.g. rtmp://host/live)".into());
    }
    if stream_key.is_empty() {
        return Err("Stream key is empty".into());
    }
    Ok(RtmpUrl {
        tls,
        host,
        port,
        app,
        stream_key,
    })
}

/// Error prefix for an explicit server publish rejection.
/// The engine must not auto-reconnect a dead room/key forever.
pub const PUBLISH_REJECTED_PREFIX: &str = "PUBLISH_REJECTED:";

pub fn is_publish_rejected(e: &str) -> bool {
    e.starts_with(PUBLISH_REJECTED_PREFIX)
}

#[derive(Debug, PartialEq)]
pub enum PublishVerdict {
    Started,
    Rejected(String),
}

/// Classify an AMF command payload from the publish phase.
pub fn publish_verdict(payload: &[u8]) -> Option<PublishVerdict> {
    let has = |needle: &[u8]| payload.windows(needle.len()).any(|w| w == needle);
    if has(b"NetStream.Publish.Start") {
        return Some(PublishVerdict::Started);
    }
    for code in [
        &b"NetStream.Publish.BadName"[..],
        b"NetStream.Publish.Failed",
        b"NetStream.Publish.Rejected",
        b"NetConnection.Connect.Rejected",
        b"NetConnection.Connect.Failed",
        b"_error",
    ] {
        if has(code) {
            return Some(PublishVerdict::Rejected(
                String::from_utf8_lossy(code).into_owned(),
            ));
        }
    }
    None
}

// ---------- AMF0 ----------
pub(crate) fn amf_string(out: &mut Vec<u8>, s: &str) {
    out.push(0x02);
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
pub(crate) fn amf_number(out: &mut Vec<u8>, n: f64) {
    out.push(0x00);
    out.extend_from_slice(&n.to_be_bytes());
}
pub(crate) fn amf_null(out: &mut Vec<u8>) {
    out.push(0x05);
}
fn amf_bool(out: &mut Vec<u8>, b: bool) {
    out.push(0x01);
    out.push(b as u8);
}
fn amf_object(out: &mut Vec<u8>, pairs: &[(&str, Amf)]) {
    out.push(0x03);
    for (k, v) in pairs {
        out.extend_from_slice(&(k.len() as u16).to_be_bytes());
        out.extend_from_slice(k.as_bytes());
        v.write(out);
    }
    out.extend_from_slice(&[0, 0, 0x09]);
}
enum Amf<'a> {
    S(&'a str),
    N(f64),
    B(bool),
}
impl Amf<'_> {
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Amf::S(s) => amf_string(out, s),
            Amf::N(n) => amf_number(out, *n),
            Amf::B(b) => amf_bool(out, *b),
        }
    }
}

// ---------- transport ----------
enum Transport {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}
impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Transport::Plain(s) => s.read(buf),
            Transport::Tls(s) => s.read(buf),
        }
    }
}
impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Transport::Plain(s) => s.write(buf),
            Transport::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Transport::Plain(s) => s.flush(),
            Transport::Tls(s) => s.flush(),
        }
    }
}

pub struct RtmpClient {
    io: Transport,
    chunk_size: usize,
    bytes_sent: u64,
    started: Instant,
    stream_id: u32,
    server_chunk_size: usize,
    /// 1.0.44: true only when the server answered
    /// NetStream.Publish.Start. A rejected publish (dead/expired
    /// room key) used to be swallowed, so the UI showed LIVE and
    /// sent bitrate into the void while TikTok showed nothing.
    publish_verified: bool,
    /// rolling bitrate window
    window: Vec<(Instant, u64)>,
}

fn read_exact_timeout(io: &mut Transport, buf: &mut [u8], deadline: Instant) -> Result<(), String> {
    let mut filled = 0;
    while filled < buf.len() {
        if Instant::now() > deadline {
            return Err("Timed out waiting for RTMP server".into());
        }
        match io.read(&mut buf[filled..]) {
            Ok(0) => return Err("RTMP server closed the connection".into()),
            Ok(n) => filled += n,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("RTMP read error: {e}")),
        }
    }
    Ok(())
}

impl RtmpClient {
    pub fn connect(url: &RtmpUrl) -> Result<Self, String> {
        let addr = format!("{}:{}", url.host, url.port);
        // Bounded connect: an unbounded TcpStream::connect could
        // hang Start Streaming for the OS timeout (minutes).
        let sock = std::net::ToSocketAddrs::to_socket_addrs(&addr.as_str())
            .map_err(|e| format!("Could not resolve {}: {e}", url.host))?
            .next()
            .ok_or_else(|| format!("Could not resolve {}", url.host))?;
        let tcp = TcpStream::connect_timeout(&sock, Duration::from_secs(5))
            .map_err(|e| format!("Could not connect to {}: {e}", url.host))?;
        tcp.set_nodelay(true).ok();
        tcp.set_read_timeout(Some(Duration::from_millis(500))).ok();
        tcp.set_write_timeout(Some(Duration::from_secs(5))).ok();
        let mut io = if url.tls {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let config = rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let server_name = rustls::pki_types::ServerName::try_from(url.host.clone())
                .map_err(|_| "Invalid host name for TLS")?;
            let conn = rustls::ClientConnection::new(std::sync::Arc::new(config), server_name)
                .map_err(|e| format!("TLS setup failed: {e}"))?;
            Transport::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
        } else {
            Transport::Plain(tcp)
        };

        // handshake C0+C1
        let mut c1 = vec![0u8; 1536];
        let t = Instant::now();
        let seed = t.elapsed().as_nanos() as u64 ^ (std::process::id() as u64) << 17;
        let mut x = seed.max(1);
        for b in c1.iter_mut().skip(8) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x >> 32) as u8;
        }
        let mut c0c1 = vec![3u8];
        c0c1.extend_from_slice(&c1);
        io.write_all(&c0c1)
            .map_err(|e| format!("RTMP handshake write failed: {e}"))?;
        io.flush().ok();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut s0s1s2 = vec![0u8; 1 + 1536 * 2];
        read_exact_timeout(&mut io, &mut s0s1s2, deadline)?;
        if s0s1s2[0] != 3 {
            return Err("RTMP server sent an invalid handshake".into());
        }
        // C2 = echo S1
        let s1 = s0s1s2[1..1 + 1536].to_vec();
        io.write_all(&s1)
            .map_err(|e| format!("RTMP handshake write failed: {e}"))?;
        io.flush().ok();

        let mut client = Self {
            io,
            chunk_size: 4096,
            bytes_sent: 0,
            started: Instant::now(),
            stream_id: 1,
            server_chunk_size: 128,
            publish_verified: false,
            window: Vec::new(),
        };
        // set chunk size
        client.send_message(2, 0, 0, 1, &4096u32.to_be_bytes())?;
        // connect
        let tc_url = format!(
            "{}://{}:{}/{}",
            if url.tls { "rtmps" } else { "rtmp" },
            url.host,
            url.port,
            url.app
        );
        let mut payload = Vec::new();
        amf_string(&mut payload, "connect");
        amf_number(&mut payload, 1.0);
        amf_object(
            &mut payload,
            &[
                ("app", Amf::S(&url.app)),
                ("type", Amf::S("nonprivate")),
                ("flashVer", Amf::S("FMLE/3.0 (compatible; AdiStudio)")),
                ("tcUrl", Amf::S(&tc_url)),
            ],
        );
        client.send_message(3, 0, 0, 20, &payload)?;
        client.wait_for("_result", Duration::from_secs(10))?;
        // createStream
        let mut payload = Vec::new();
        amf_string(&mut payload, "createStream");
        amf_number(&mut payload, 2.0);
        amf_null(&mut payload);
        client.send_message(3, 0, 0, 20, &payload)?;
        let stream_id = client.wait_create_stream(Duration::from_secs(10))?;
        client.stream_id = stream_id;
        // publish
        let mut payload = Vec::new();
        amf_string(&mut payload, "publish");
        amf_number(&mut payload, 0.0);
        amf_null(&mut payload);
        amf_string(&mut payload, &url.stream_key);
        amf_string(&mut payload, "live");
        client.send_message(8, 0, stream_id, 20, &payload)?;
        // 1.0.44: an explicit publish rejection is a hard failure
        // with a clear reason (dead room/key), never swallowed.
        // Silence within the window stays tolerated for servers
        // that only answer after first data, but is reported as
        // unverified instead of claimed as started.
        client.publish_verified = client.wait_publish(Duration::from_secs(6))?;
        client.started = Instant::now();
        Ok(client)
    }

    fn send_message(
        &mut self,
        csid: u32,
        timestamp: u32,
        stream_id: u32,
        msg_type: u8,
        payload: &[u8],
    ) -> Result<(), String> {
        self.send_message_parts(csid, timestamp, stream_id, msg_type, &[], payload)
    }

    /// Send `prefix ++ payload` as one RTMP message without
    /// copying either part (1.0.52): video/audio used to build
    /// a fresh Vec copying the whole encoded frame just to
    /// prepend 5/2 tag bytes, and every chunk allocated a
    /// header Vec. Headers are stack arrays now and chunk
    /// slices write straight from the caller's buffers --
    /// meaningful memory bandwidth on a Ryzen 3 at 30 fps.
    fn send_message_parts(
        &mut self,
        csid: u32,
        timestamp: u32,
        stream_id: u32,
        msg_type: u8,
        prefix: &[u8],
        payload: &[u8],
    ) -> Result<(), String> {
        let total = prefix.len() + payload.len();
        let mut first = true;
        let mut offset = 0usize;
        loop {
            let take = (total - offset).min(self.chunk_size);
            // fmt 0 first chunk, fmt 3 continuations.
            let mut header = [0u8; 16];
            let header_len = if first {
                header[0] = (csid & 0x3F) as u8;
                let ts = timestamp.min(0xFFFFFF);
                header[1..4].copy_from_slice(&ts.to_be_bytes()[1..]);
                header[4..7].copy_from_slice(&(total as u32).to_be_bytes()[1..]);
                header[7] = msg_type;
                header[8..12].copy_from_slice(&stream_id.to_le_bytes());
                first = false;
                if timestamp >= 0xFFFFFF {
                    header[12..16].copy_from_slice(&timestamp.to_be_bytes());
                    16
                } else {
                    12
                }
            } else {
                header[0] = 0xC0 | (csid & 0x3F) as u8;
                if timestamp >= 0xFFFFFF {
                    header[1..5].copy_from_slice(&timestamp.to_be_bytes());
                    5
                } else {
                    1
                }
            };
            // The chunk range [offset, offset+take) may span
            // the prefix/payload boundary: write at most two
            // slices, never a copy.
            let end = offset + take;
            let write = |io: &mut Transport| -> std::io::Result<()> {
                io.write_all(&header[..header_len])?;
                if offset < prefix.len() {
                    io.write_all(&prefix[offset..end.min(prefix.len())])?;
                }
                if end > prefix.len() {
                    let start = offset.saturating_sub(prefix.len());
                    io.write_all(&payload[start..end - prefix.len()])?;
                }
                Ok(())
            };
            write(&mut self.io).map_err(|e| format!("RTMP send failed: {e}"))?;
            self.bytes_sent += (header_len + take) as u64;
            offset += take;
            if offset >= total {
                break;
            }
        }
        self.io.flush().ok();
        Ok(())
    }

    /// Read one RTMP message (basic reassembly), returns (type, payload).
    fn read_message(&mut self, deadline: Instant) -> Result<Option<(u8, Vec<u8>)>, String> {
        // We only need command responses during setup; use a simple
        // per-chunk-stream reassembly with fmt 0/1/2/3 headers.
        use std::collections::HashMap;
        // state kept in a thread-local-ish way via static is ugly; instead
        // this function is only used during setup with a local map stored
        // on self through a helper struct would be cleaner, but setup
        // responses are small and arrive as fmt0/fmt1 mostly.
        let mut states: HashMap<u32, (u32, u8, Vec<u8>)> = HashMap::new();
        loop {
            if Instant::now() > deadline {
                return Ok(None);
            }
            let mut b0 = [0u8; 1];
            match self.io.read(&mut b0) {
                Ok(0) => return Err("RTMP server closed the connection".into()),
                Ok(_) => {}
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(e) => return Err(format!("RTMP read error: {e}")),
            }
            let fmt = b0[0] >> 6;
            let mut csid = (b0[0] & 0x3F) as u32;
            if csid == 0 {
                let mut b = [0u8; 1];
                read_exact_timeout(&mut self.io, &mut b, deadline)?;
                csid = 64 + b[0] as u32;
            } else if csid == 1 {
                let mut b = [0u8; 2];
                read_exact_timeout(&mut self.io, &mut b, deadline)?;
                csid = 64 + b[0] as u32 + 256 * b[1] as u32;
            }
            let (mut msg_len, mut msg_type, mut buf) =
                states.remove(&csid).unwrap_or((0, 0, Vec::new()));
            let mut ts = 0u32;
            match fmt {
                0 => {
                    let mut h = [0u8; 11];
                    read_exact_timeout(&mut self.io, &mut h, deadline)?;
                    ts = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                    msg_len = u32::from_be_bytes([0, h[3], h[4], h[5]]);
                    msg_type = h[6];
                    buf.clear();
                }
                1 => {
                    let mut h = [0u8; 7];
                    read_exact_timeout(&mut self.io, &mut h, deadline)?;
                    ts = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                    msg_len = u32::from_be_bytes([0, h[3], h[4], h[5]]);
                    msg_type = h[6];
                    buf.clear();
                }
                2 => {
                    let mut h = [0u8; 3];
                    read_exact_timeout(&mut self.io, &mut h, deadline)?;
                    ts = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                }
                _ => {}
            }
            if ts == 0xFFFFFF {
                let mut h = [0u8; 4];
                read_exact_timeout(&mut self.io, &mut h, deadline)?;
            }
            if msg_len == 0 {
                continue;
            }
            let want = (msg_len as usize - buf.len()).min(self.server_chunk_size);
            let mut chunk = vec![0u8; want];
            read_exact_timeout(&mut self.io, &mut chunk, deadline)?;
            buf.extend_from_slice(&chunk);
            if buf.len() >= msg_len as usize {
                // handle Set Chunk Size
                if msg_type == 1 && buf.len() >= 4 {
                    self.server_chunk_size =
                        (u32::from_be_bytes(buf[0..4].try_into().unwrap()) & 0x7FFF_FFFF) as usize;
                    continue;
                }
                return Ok(Some((msg_type, buf)));
            }
            states.insert(csid, (msg_len, msg_type, buf));
        }
    }

    fn wait_for(&mut self, needle: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.read_message(deadline)? {
                Some((20, payload)) | Some((17, payload)) => {
                    if payload
                        .windows(needle.len())
                        .any(|w| w == needle.as_bytes())
                    {
                        return Ok(());
                    }
                    if payload.windows(6).any(|w| w == b"_error") {
                        return Err("RTMP server rejected the connection".into());
                    }
                }
                Some(_) => {}
                None => return Err(format!("Timed out waiting for RTMP response ({needle})")),
            }
        }
    }

    /// Wait for the publish verdict. Ok(true) = Publish.Start,
    /// Ok(false) = server silent in window (unverified),
    /// Err(PUBLISH_REJECTED..) = explicit rejection.
    fn wait_publish(&mut self, timeout: Duration) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.read_message(deadline)? {
                Some((20, payload)) | Some((17, payload)) => {
                    if let Some(code) = publish_verdict(&payload) {
                        return match code {
                            PublishVerdict::Started => Ok(true),
                            PublishVerdict::Rejected(why) => Err(format!(
                                "{PUBLISH_REJECTED_PREFIX} server menolak publish ({why}). Room/stream key kemungkinan sudah mati atau kedaluwarsa — buat Room LIVE baru lalu Start lagi."
                            )),
                        };
                    }
                }
                Some(_) => {}
                None => return Ok(false),
            }
        }
    }

    pub fn publish_verified(&self) -> bool {
        self.publish_verified
    }

    /// @setDataFrame/onMetaData like OBS sends before the AVC/AAC
    /// headers, so ingest learns codec/size/fps up front instead
    /// of probing the first GOP (faster LIVE appearance).
    pub fn send_metadata(
        &mut self,
        width: u32,
        height: u32,
        fps: u32,
        video_kbps: u32,
        audio_kbps: u32,
    ) -> Result<(), String> {
        let mut payload = Vec::new();
        amf_string(&mut payload, "@setDataFrame");
        amf_string(&mut payload, "onMetaData");
        amf_object(
            &mut payload,
            &[
                ("width", Amf::N(width as f64)),
                ("height", Amf::N(height as f64)),
                ("framerate", Amf::N(fps as f64)),
                ("videocodecid", Amf::S("avc1")),
                ("videodatarate", Amf::N(video_kbps as f64)),
                ("audiocodecid", Amf::S("mp4a")),
                ("audiodatarate", Amf::N(audio_kbps as f64)),
                ("audiosamplerate", Amf::N(48_000.0)),
                ("audiochannels", Amf::N(2.0)),
                ("encoder", Amf::S("AdiStudio")),
            ],
        );
        self.send_message(5, 0, self.stream_id, 18, &payload)
    }

    fn wait_create_stream(&mut self, timeout: Duration) -> Result<u32, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.read_message(deadline)? {
                Some((20, payload)) => {
                    if payload.windows(7).any(|w| w == b"_result") {
                        // last AMF number in payload is the stream id
                        let mut id = 1u32;
                        let mut i = 0;
                        while i + 9 <= payload.len() {
                            if payload[i] == 0x00 {
                                let n =
                                    f64::from_be_bytes(payload[i + 1..i + 9].try_into().unwrap());
                                if n >= 1.0 && n < 1e9 && n.fract() == 0.0 {
                                    id = n as u32;
                                }
                                i += 9;
                            } else {
                                i += 1;
                            }
                        }
                        return Ok(id);
                    }
                }
                Some(_) => {}
                None => return Err("Timed out waiting for RTMP createStream".into()),
            }
        }
    }

    /// Send AVC sequence header (SPS/PPS).
    pub fn send_avc_header(&mut self, sps: &[u8], pps: &[u8]) -> Result<(), String> {
        if sps.len() < 4 {
            return Err("Invalid SPS from encoder".into());
        }
        let mut payload = vec![0x17, 0x00, 0, 0, 0];
        payload.push(1);
        payload.push(sps[1]);
        payload.push(sps[2]);
        payload.push(sps[3]);
        payload.push(0xFF);
        payload.push(0xE1);
        payload.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        payload.extend_from_slice(sps);
        payload.push(1);
        payload.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        payload.extend_from_slice(pps);
        self.send_message(6, 0, self.stream_id, 9, &payload)
    }

    pub fn send_aac_header(&mut self, asc: &[u8]) -> Result<(), String> {
        let mut payload = vec![0xAF, 0x00];
        payload.extend_from_slice(asc);
        self.send_message(7, 0, self.stream_id, 8, &payload)
    }

    /// avcc: length-prefixed NAL units
    pub fn send_video(&mut self, avcc: &[u8], pts_ms: u32, keyframe: bool) -> Result<(), String> {
        // FLV tag prefix; composition time offset 0 (no B-frames).
        let prefix = [if keyframe { 0x17 } else { 0x27 }, 0x01, 0, 0, 0];
        self.send_message_parts(6, pts_ms, self.stream_id, 9, &prefix, avcc)?;
        self.note_bytes();
        Ok(())
    }

    pub fn send_audio(&mut self, aac_au: &[u8], pts_ms: u32) -> Result<(), String> {
        self.send_message_parts(7, pts_ms, self.stream_id, 8, &[0xAF, 0x01], aac_au)?;
        self.note_bytes();
        Ok(())
    }

    fn note_bytes(&mut self) {
        let now = Instant::now();
        self.window.push((now, self.bytes_sent));
        self.window
            .retain(|(t, _)| now.duration_since(*t) < Duration::from_secs(3));
    }

    pub fn bitrate_kbps(&self) -> u32 {
        if self.window.len() < 2 {
            return 0;
        }
        let (t0, b0) = self.window[0];
        let (t1, b1) = *self.window.last().unwrap();
        let secs = t1.duration_since(t0).as_secs_f64();
        if secs <= 0.0 {
            return 0;
        }
        ((b1 - b0) as f64 * 8.0 / secs / 1000.0) as u32
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_verdict_classifies_start_and_rejection() {
        assert_eq!(
            publish_verdict(b"xxNetStream.Publish.Startyy"),
            Some(PublishVerdict::Started)
        );
        assert!(matches!(
            publish_verdict(b"onStatus NetStream.Publish.BadName"),
            Some(PublishVerdict::Rejected(_))
        ));
        assert!(matches!(
            publish_verdict(b"_error something"),
            Some(PublishVerdict::Rejected(_))
        ));
        assert_eq!(publish_verdict(b"NetStream.Play.Reset"), None);
        assert!(is_publish_rejected("PUBLISH_REJECTED: x"));
        assert!(!is_publish_rejected("Timed out"));
    }

    #[test]
    fn parse_urls() {
        let u = parse_url("rtmp://a.rtmp.youtube.com/live2", "key123").unwrap();
        assert_eq!(u.host, "a.rtmp.youtube.com");
        assert_eq!(u.port, 1935);
        assert_eq!(u.app, "live2");
        assert_eq!(u.stream_key, "key123");
        let u = parse_url("rtmps://live.tiktok.com/live/keyabc", "").unwrap();
        assert!(u.tls);
        assert_eq!(u.port, 443);
        assert_eq!(u.app, "live");
        assert_eq!(u.stream_key, "keyabc");
        assert!(parse_url("https://x/live", "k").is_err());
        assert!(parse_url("rtmp://host/live", "").is_err());
    }
}

// ---------- async send queue (1.0.34) ----------
// The engine used to write RTMP synchronously: one network stall
// blocked compose/encode/audio-drain and LIVE audio chopped while
// local playback was fine. A dedicated sender thread owns the
// socket now; the engine only enqueues. When the uplink cannot
// keep up, non-key VIDEO frames are dropped (counted) so audio
// always gets through; audio is never dropped by the queue.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub enum RtmpMsg {
    Metadata { width: u32, height: u32, fps: u32, video_kbps: u32, audio_kbps: u32 },
    AvcHeader { sps: Vec<u8>, pps: Vec<u8> },
    AacHeader { asc: Vec<u8> },
    Video { avcc: Vec<u8>, pts_ms: u32, keyframe: bool },
    Audio { au: Vec<u8>, pts_ms: u32 },
}

#[derive(Default, Clone)]
pub struct RtmpSinkStats {
    pub queued_bytes: usize,
    pub dropped_video: u64,
    pub sent_bitrate_kbps: u32,
    pub error: Option<String>,
    /// 1.0.52 monitoring: estimated time the current backlog
    /// needs to drain at the measured send bitrate.
    pub queue_latency_ms: u32,
    /// 1.0.52: adaptive send level 0 (normal) ..= 3 (shedding
    /// non-key video aggressively to protect audio/latency).
    pub adaptive_level: u8,
    /// High-water mark of queued_bytes since connect.
    pub peak_queued_bytes: usize,
    /// Payload bytes actually written by the sender thread.
    pub sent_payload_bytes: u64,
}

/// Drop non-key video above this backlog (~2 s at safe bitrate);
/// audio keeps flowing and timestamps stay monotonic.
pub const RTMP_VIDEO_DROP_BYTES: usize = 700_000;

/// Estimated drain time for `queued_bytes` at `sent_kbps`.
/// Before the first bitrate window exists, estimate against
/// the nominal safe bitrate instead of reporting 0/inf.
pub fn queue_latency_ms(queued_bytes: usize, sent_kbps: u32) -> u32 {
    let kbps = if sent_kbps == 0 { 2500 } else { sent_kbps } as u64;
    (queued_bytes as u64 * 8 / kbps).min(u32::MAX as u64) as u32
}

/// Adaptive send policy (1.0.52). Audit: there was NO adaptive
/// bitrate anywhere -- encoder bitrate is fixed at output
/// creation (engine/encode, out of this slice) and the sink
/// only dropped non-key video above a fixed 700 KB backlog,
/// so a degrading uplink accumulated ~2 s of latency before
/// shedding anything, then froze video until the queue
/// drained. This policy reacts to estimated queue LATENCY:
/// level rises immediately as latency grows (drop threshold
/// halves per level, effectively stepping the sent video
/// bitrate down), and recovers one level at a time only
/// after 2 s of clean (<350 ms) queue, so it cannot flap.
/// Audio and keyframes are never dropped by the policy.
/// Pure logic: caller supplies elapsed time, unit-testable.
/// True encoder-bitrate adaptation still needs engine wiring
/// (reported pending); this bounds latency/audio loss today.
#[derive(Default)]
pub struct AdaptiveSendPolicy {
    level: u8,
    clean_ms: u32,
}

impl AdaptiveSendPolicy {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn level(&self) -> u8 {
        self.level
    }
    /// Feed one observation; returns the (possibly new) level.
    pub fn update(&mut self, queued_bytes: usize, sent_kbps: u32, dt_ms: u32) -> u8 {
        let latency = queue_latency_ms(queued_bytes, sent_kbps);
        let target = if latency > 2000 {
            3
        } else if latency > 1200 {
            2
        } else if latency > 700 {
            1
        } else {
            0
        };
        if target > self.level {
            self.level = target;
            self.clean_ms = 0;
        } else if latency < 350 {
            self.clean_ms = self.clean_ms.saturating_add(dt_ms);
            if self.clean_ms >= 2000 && self.level > 0 {
                self.level -= 1;
                self.clean_ms = 0;
            }
        } else {
            // Mid-range latency: hold level, restart the
            // clean timer (hysteresis, no flapping).
            self.clean_ms = 0;
        }
        self.level
    }
    /// Non-key drop threshold at the current level: halves
    /// per level from the level-0 backlog cap.
    pub fn drop_threshold_bytes(&self) -> usize {
        RTMP_VIDEO_DROP_BYTES >> self.level
    }
    pub fn should_drop_nonkey(&self, queued_bytes: usize) -> bool {
        queued_bytes > self.drop_threshold_bytes()
    }
}

pub struct RtmpSink {
    tx: std::sync::mpsc::SyncSender<RtmpMsg>,
    queued: Arc<AtomicUsize>,
    dropped_video: Arc<AtomicU64>,
    bitrate: Arc<AtomicU64>,
    error: Arc<Mutex<Option<String>>>,
    alive: Arc<AtomicBool>,
    policy: Mutex<(AdaptiveSendPolicy, Instant)>,
    adaptive_level: Arc<AtomicU64>,
    peak_queued: Arc<AtomicUsize>,
    sent_payload: Arc<AtomicU64>,
}

impl RtmpSink {
    pub fn spawn(mut client: RtmpClient) -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<RtmpMsg>(1024);
        let queued = Arc::new(AtomicUsize::new(0));
        let dropped_video = Arc::new(AtomicU64::new(0));
        let bitrate = Arc::new(AtomicU64::new(0));
        let error = Arc::new(Mutex::new(None));
        let alive = Arc::new(AtomicBool::new(true));
        let sent_payload = Arc::new(AtomicU64::new(0));
        {
            let queued = queued.clone();
            let bitrate = bitrate.clone();
            let error = error.clone();
            let alive = alive.clone();
            let sent_payload = sent_payload.clone();
            std::thread::spawn(move || {
                while let Ok(msg) = rx.recv() {
                    let (len, result) = match &msg {
                        RtmpMsg::Metadata { width, height, fps, video_kbps, audio_kbps } => {
                            (128, client.send_metadata(*width, *height, *fps, *video_kbps, *audio_kbps))
                        }
                        RtmpMsg::AvcHeader { sps, pps } => {
                            (sps.len() + pps.len(), client.send_avc_header(sps, pps))
                        }
                        RtmpMsg::AacHeader { asc } => (asc.len(), client.send_aac_header(asc)),
                        RtmpMsg::Video { avcc, pts_ms, keyframe } => {
                            (avcc.len(), client.send_video(avcc, *pts_ms, *keyframe))
                        }
                        RtmpMsg::Audio { au, pts_ms } => {
                            (au.len(), client.send_audio(au, *pts_ms))
                        }
                    };
                    queued.fetch_sub(len.min(queued.load(Ordering::Relaxed)), Ordering::Relaxed);
                    bitrate.store(client.bitrate_kbps() as u64, Ordering::Relaxed);
                    if result.is_ok() {
                        sent_payload.fetch_add(len as u64, Ordering::Relaxed);
                    }
                    if let Err(e) = result {
                        *poison_lock(&error) = Some(e);
                        break;
                    }
                }
                alive.store(false, Ordering::Relaxed);
            });
        }
        Self {
            tx,
            queued,
            dropped_video,
            bitrate,
            error,
            alive,
            policy: Mutex::new((AdaptiveSendPolicy::new(), Instant::now())),
            adaptive_level: Arc::new(AtomicU64::new(0)),
            peak_queued: Arc::new(AtomicUsize::new(0)),
            sent_payload,
        }
    }

    fn enqueue(&self, msg: RtmpMsg, len: usize) -> Result<(), String> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(poison_lock(&self.error)
                .clone()
                .unwrap_or_else(|| "RTMP sender stopped".into()));
        }
        let now_queued = self.queued.fetch_add(len, Ordering::Relaxed) + len;
        self.peak_queued.fetch_max(now_queued, Ordering::Relaxed);
        match self.tx.try_send(msg) {
            Ok(()) => Ok(()),
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                self.queued.fetch_sub(len, Ordering::Relaxed);
                Err("RTMP queue full".into())
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.queued.fetch_sub(len, Ordering::Relaxed);
                Err("RTMP sender stopped".into())
            }
        }
    }

    pub fn send_metadata(&self, width: u32, height: u32, fps: u32, video_kbps: u32, audio_kbps: u32) -> Result<(), String> {
        self.enqueue(
            RtmpMsg::Metadata { width, height, fps, video_kbps, audio_kbps },
            128,
        )
    }
    pub fn send_avc_header(&self, sps: &[u8], pps: &[u8]) -> Result<(), String> {
        self.enqueue(
            RtmpMsg::AvcHeader { sps: sps.to_vec(), pps: pps.to_vec() },
            sps.len() + pps.len(),
        )
    }
    pub fn send_aac_header(&self, asc: &[u8]) -> Result<(), String> {
        self.enqueue(RtmpMsg::AacHeader { asc: asc.to_vec() }, asc.len())
    }
    /// Returns Ok(false) when the frame was dropped to protect audio.
    pub fn send_video(&self, avcc: &[u8], pts_ms: u32, keyframe: bool) -> Result<bool, String> {
        // Adaptive policy observes every video frame (keyframe
        // included, so recovery timing keeps running); only
        // non-key frames can be shed.
        let queued = self.queued.load(Ordering::Relaxed);
        let drop = {
            let mut guard = poison_lock(&self.policy);
            let (policy, last) = &mut *guard;
            let dt_ms = last.elapsed().as_millis().min(u32::MAX as u128) as u32;
            *last = Instant::now();
            let level = policy.update(queued, self.bitrate_kbps(), dt_ms);
            self.adaptive_level.store(level as u64, Ordering::Relaxed);
            !keyframe && policy.should_drop_nonkey(queued)
        };
        if drop {
            self.dropped_video.fetch_add(1, Ordering::Relaxed);
            return Ok(false);
        }
        match self.enqueue(
            RtmpMsg::Video { avcc: avcc.to_vec(), pts_ms, keyframe },
            avcc.len(),
        ) {
            Ok(()) => Ok(true),
            Err(e) if e == "RTMP queue full" && !keyframe => {
                self.dropped_video.fetch_add(1, Ordering::Relaxed);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    pub fn send_audio(&self, au: &[u8], pts_ms: u32) -> Result<(), String> {
        self.enqueue(RtmpMsg::Audio { au: au.to_vec(), pts_ms }, au.len())
    }
    pub fn bitrate_kbps(&self) -> u32 {
        self.bitrate.load(Ordering::Relaxed) as u32
    }
    pub fn stats(&self) -> RtmpSinkStats {
        let queued_bytes = self.queued.load(Ordering::Relaxed);
        let sent_bitrate_kbps = self.bitrate_kbps();
        RtmpSinkStats {
            queued_bytes,
            dropped_video: self.dropped_video.load(Ordering::Relaxed),
            sent_bitrate_kbps,
            error: poison_lock(&self.error).clone(),
            queue_latency_ms: queue_latency_ms(queued_bytes, sent_bitrate_kbps),
            adaptive_level: self.adaptive_level.load(Ordering::Relaxed) as u8,
            peak_queued_bytes: self.peak_queued.load(Ordering::Relaxed),
            sent_payload_bytes: self.sent_payload.load(Ordering::Relaxed),
        }
    }
    pub fn take_error(&self) -> Option<String> {
        poison_lock(&self.error).clone()
    }
}

#[cfg(test)]
mod sink_tests {
    use super::*;
    #[test]
    fn video_drop_threshold_protects_audio() {
        assert!(RTMP_VIDEO_DROP_BYTES >= 300_000);
        assert!(RTMP_VIDEO_DROP_BYTES <= 1_500_000);
    }

    #[test]
    fn queue_latency_estimate() {
        // 312_500 B at 2500 kbps = exactly 1 s of backlog.
        assert_eq!(queue_latency_ms(312_500, 2500), 1000);
        assert_eq!(queue_latency_ms(0, 2500), 0);
        // No measured bitrate yet: nominal estimate, not 0.
        assert_eq!(queue_latency_ms(312_500, 0), 1000);
        // Slow uplink: same queue = 4x the latency.
        assert_eq!(queue_latency_ms(312_500, 625), 4000);
    }

    #[test]
    fn adaptive_policy_drops_earlier_as_latency_grows() {
        let mut p = AdaptiveSendPolicy::new();
        assert_eq!(p.level(), 0);
        assert_eq!(p.drop_threshold_bytes(), RTMP_VIDEO_DROP_BYTES);
        assert!(!p.should_drop_nonkey(600_000));
        assert!(p.should_drop_nonkey(800_000));
        // 800 ms queue latency -> level 1, threshold halves:
        // frames that passed at level 0 now shed.
        // 250_000 B at 2500 kbps = 800 ms.
        assert_eq!(p.update(250_000, 2500, 33), 1);
        assert_eq!(p.drop_threshold_bytes(), RTMP_VIDEO_DROP_BYTES / 2);
        assert!(p.should_drop_nonkey(400_000));
        // Severe backlog jumps straight to level 3.
        assert_eq!(p.update(1_000_000, 2500, 33), 3);
        assert_eq!(p.drop_threshold_bytes(), RTMP_VIDEO_DROP_BYTES / 8);
        assert!(p.should_drop_nonkey(100_000));
        assert!(!p.should_drop_nonkey(50_000));
    }

    #[test]
    fn adaptive_policy_recovers_stepwise_without_flapping() {
        let mut p = AdaptiveSendPolicy::new();
        assert_eq!(p.update(1_000_000, 2500, 33), 3);
        // Clean queue (<350 ms) for 1.9 s: still level 3.
        for _ in 0..57 {
            p.update(10_000, 2500, 33);
        }
        assert_eq!(p.level(), 3);
        // Crossing 2 s clean: one step down, not straight to 0.
        p.update(10_000, 2500, 200);
        assert_eq!(p.level(), 2);
        // Mid-range latency (500 ms) holds the level and
        // resets the clean timer: no flap back up or down.
        for _ in 0..100 {
            p.update(156_250, 2500, 33); // 500 ms
        }
        assert_eq!(p.level(), 2);
        // Sustained clean again: steps down 2 -> 1 -> 0.
        for _ in 0..61 {
            p.update(10_000, 2500, 33);
        }
        assert_eq!(p.level(), 1);
        for _ in 0..61 {
            p.update(10_000, 2500, 33);
        }
        assert_eq!(p.level(), 0);
        assert_eq!(p.drop_threshold_bytes(), RTMP_VIDEO_DROP_BYTES);
    }
}

#[cfg(test)]
mod local_publish_tests {
    use super::*;
    use std::io::{Read, Write};
    fn read_msg(s: &mut std::net::TcpStream) -> Option<(u8, Vec<u8>)> {
        let mut b0 = [0u8; 1];
        s.read_exact(&mut b0).ok()?;
        let fmt = b0[0] >> 6;
        assert_eq!(fmt, 0, "test server expects fmt0 first chunk");
        let mut h = [0u8; 11];
        s.read_exact(&mut h).ok()?;
        let len = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
        let ty = h[6];
        let mut payload = Vec::new();
        while payload.len() < len {
            let want = (len - payload.len()).min(4096);
            let mut chunk = vec![0u8; want];
            s.read_exact(&mut chunk).ok()?;
            payload.extend_from_slice(&chunk);
            if payload.len() < len {
                let mut c = [0u8; 1];
                s.read_exact(&mut c).ok()?; // fmt3 header
            }
        }
        Some((ty, payload))
    }
    fn send_msg(s: &mut std::net::TcpStream, ty: u8, payload: &[u8]) {
        let mut out = vec![3u8, 0, 0, 0];
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
        out.push(ty);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(payload);
        let _ = s.write_all(&out);
    }
    #[test]
    fn local_rtmp_slow_uplink_drops_video_never_blocks_audio() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut c0c1 = vec![0u8; 1537];
            s.read_exact(&mut c0c1).unwrap();
            let mut resp = vec![3u8];
            resp.extend(vec![0u8; 3072]);
            s.write_all(&resp).unwrap();
            let mut c2 = vec![0u8; 1536];
            s.read_exact(&mut c2).unwrap();
            // set chunk size, connect, createStream, publish
            for i in 0..4 {
                let (_ty, _p) = read_msg(&mut s).unwrap();
                match i {
                    1 => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "_result");
                        amf_number(&mut p, 1.0);
                        amf_null(&mut p);
                        amf_null(&mut p);
                        send_msg(&mut s, 20, &p);
                    }
                    2 => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "_result");
                        amf_number(&mut p, 2.0);
                        amf_null(&mut p);
                        amf_number(&mut p, 1.0);
                        send_msg(&mut s, 20, &p);
                    }
                    3 => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "NetStream.Publish.Start");
                        send_msg(&mut s, 20, &p);
                    }
                    _ => {}
                }
            }
            // Slow uplink: stop reading for a while.
            std::thread::sleep(Duration::from_secs(3));
            let mut buf = [0u8; 65536];
            loop {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });
        let url = parse_url(&format!("rtmp://127.0.0.1:{port}/live"), "testkey").unwrap();
        let client = RtmpClient::connect(&url).unwrap();
        let sink = RtmpSink::spawn(client);
        sink.send_avc_header(&[0x64, 0, 0x1f, 0xac, 1, 2, 3], &[0x68, 1, 2]).unwrap();
        sink.send_aac_header(&[0x11, 0x90]).unwrap();
        let started = Instant::now();
        let big = vec![7u8; 200_000];
        for i in 0..40 {
            let _ = sink.send_video(&big, i * 33, i == 0).unwrap();
            sink.send_audio(&[1u8; 200], i * 21).unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(1),
            "enqueue blocked on slow uplink: {:?}", started.elapsed());
        let st = sink.stats();
        assert!(st.dropped_video > 0, "video must drop to protect audio");
        drop(sink);
        drop(server);
    }
}
