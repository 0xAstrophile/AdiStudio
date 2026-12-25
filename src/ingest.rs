//! Mobile Cast: local RTMP ingest server. A phone (or any RTMP
//! publisher app) publishes to rtmp://<pc-ip>:1935/live/<key> and the
//! decoded H.264/AAC becomes a normal source + mixer audio. This is
//! the standard RTMP protocol, not any private platform protocol.

use crate::audio::{self, SharedAudio};
use crate::capture::SharedProvider;
use crate::media::{AudioDecoder, VideoDecoder};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn amf_string(out: &mut Vec<u8>, s: &str) {
    out.push(0x02);
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}
fn amf_number(out: &mut Vec<u8>, n: f64) {
    out.push(0x00);
    out.extend_from_slice(&n.to_be_bytes());
}
fn amf_null(out: &mut Vec<u8>) {
    out.push(0x05);
}
fn amf_object(out: &mut Vec<u8>, pairs: &[(&str, &str)]) {
    out.push(0x03);
    for (k, v) in pairs {
        out.extend_from_slice(&(k.len() as u16).to_be_bytes());
        out.extend_from_slice(k.as_bytes());
        amf_string(out, v);
    }
    out.extend_from_slice(&[0, 0, 0x09]);
}

/// First AMF0 string in a command payload, if any.
fn amf_first_string(payload: &[u8]) -> Option<String> {
    if payload.first() != Some(&0x02) || payload.len() < 3 {
        return None;
    }
    let len = u16::from_be_bytes([payload[1], payload[2]]) as usize;
    if 3 + len > payload.len() {
        return None;
    }
    String::from_utf8(payload[3..3 + len].to_vec()).ok()
}

fn send_message(
    io: &mut TcpStream,
    csid: u32,
    timestamp: u32,
    stream_id: u32,
    msg_type: u8,
    payload: &[u8],
    chunk_size: usize,
) -> std::io::Result<()> {
    let mut offset = 0usize;
    let mut first = true;
    loop {
        let take = (payload.len() - offset).min(chunk_size);
        let mut header = Vec::new();
        if first {
            header.push((csid & 0x3f) as u8);
            header.extend_from_slice(&timestamp.min(0xffffff).to_be_bytes()[1..]);
            header.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
            header.push(msg_type);
            header.extend_from_slice(&stream_id.to_le_bytes());
            first = false;
        } else {
            header.push(0xc0 | (csid & 0x3f) as u8);
        }
        io.write_all(&header)?;
        io.write_all(&payload[offset..offset + take])?;
        offset += take;
        if offset >= payload.len() {
            break;
        }
    }
    io.flush()
}

struct ChunkState {
    timestamp: u32,
    msg_len: usize,
    msg_type: u8,
    stream_id: u32,
    buf: Vec<u8>,
}

pub fn run_ingest(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    port: u16,
    audio_state: SharedAudio,
    volume: f32,
) {
    let listener = match TcpListener::bind(("0.0.0.0", port)) {
        Ok(l) => l,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(format!(
                "Mobile Cast could not listen on port {port}: {e}. Pick another port in Properties."
            ));
            st.running = false;
            return;
        }
    };
    let _ = listener.set_nonblocking(true);
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = Some(format!(
            "Waiting for phone: publish to rtmp://<this-pc-ip>:{port}/live/cast"
        ));
    }
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                handle_publisher(&state, &stop, stream, &audio_state, volume);
                if !stop.load(Ordering::SeqCst) {
                    let mut st = state.lock().unwrap();
                    st.error = Some(format!(
                        "Phone disconnected. Waiting again on port {port} (rtmp://<this-pc-ip>:{port}/live/cast)"
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let mut st = state.lock().unwrap();
    st.running = false;
}

fn handle_publisher(
    state: &SharedProvider,
    stop: &Arc<AtomicBool>,
    mut io: TcpStream,
    audio_state: &SharedAudio,
    volume: f32,
) {
    let _ = io.set_nodelay(true);
    let _ = io.set_read_timeout(Some(Duration::from_millis(500)));
    // handshake: read C0+C1, send S0+S1+S2 (S2 echoes C1), read C2
    let mut c0c1 = vec![0u8; 1 + 1536];
    if io.read_exact(&mut c0c1).is_err() || c0c1[0] != 3 {
        return;
    }
    let mut s1 = vec![0u8; 1536];
    let seed = Instant::now().elapsed().as_nanos() as u64 ^ 0x9e3779b97f4a7c15;
    let mut x = seed.max(1);
    for b in s1.iter_mut().skip(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = (x >> 32) as u8;
    }
    let mut out = vec![3u8];
    out.extend_from_slice(&s1);
    out.extend_from_slice(&c0c1[1..]);
    if io.write_all(&out).is_err() {
        return;
    }
    let mut c2 = vec![0u8; 1536];
    if io.read_exact(&mut c2).is_err() {
        return;
    }
    // window ack + peer bandwidth + chunk size, like real servers
    let _ = send_message(&mut io, 2, 0, 0, 5, &2_500_000u32.to_be_bytes(), 4096);
    let mut bw = 2_500_000u32.to_be_bytes().to_vec();
    bw.push(2);
    let _ = send_message(&mut io, 2, 0, 0, 6, &bw, 4096);
    let _ = send_message(&mut io, 2, 0, 0, 1, &4096u32.to_be_bytes(), 4096);

    let mut chunk_size = 128usize;
    let mut states: HashMap<u32, ChunkState> = HashMap::new();
    let mut video_dec: Option<VideoDecoder> = None;
    let mut audio_dec = AudioDecoder::new(&[]);
    let mut frames = 0u32;
    let mut last = Instant::now();
    let mut publishing = false;

    while !stop.load(Ordering::SeqCst) {
        // read one chunk
        let mut b0 = [0u8; 1];
        match io.read(&mut b0) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
        let fmt = b0[0] >> 6;
        let mut csid = (b0[0] & 0x3f) as u32;
        if csid == 0 {
            let mut b = [0u8; 1];
            if io.read_exact(&mut b).is_err() {
                break;
            }
            csid = 64 + b[0] as u32;
        } else if csid == 1 {
            let mut b = [0u8; 2];
            if io.read_exact(&mut b).is_err() {
                break;
            }
            csid = 64 + b[0] as u32 + 256 * b[1] as u32;
        }
        let entry = states.entry(csid).or_insert(ChunkState {
            timestamp: 0,
            msg_len: 0,
            msg_type: 0,
            stream_id: 0,
            buf: Vec::new(),
        });
        let mut ext_ts = false;
        match fmt {
            0 => {
                let mut h = [0u8; 11];
                if io.read_exact(&mut h).is_err() {
                    break;
                }
                entry.timestamp = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                entry.msg_len = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
                entry.msg_type = h[6];
                entry.stream_id = u32::from_le_bytes(h[7..11].try_into().unwrap());
                entry.buf.clear();
                ext_ts = entry.timestamp == 0xffffff;
            }
            1 => {
                let mut h = [0u8; 7];
                if io.read_exact(&mut h).is_err() {
                    break;
                }
                let delta = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                entry.timestamp = entry.timestamp.wrapping_add(delta);
                entry.msg_len = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
                entry.msg_type = h[6];
                entry.buf.clear();
                ext_ts = delta == 0xffffff;
            }
            2 => {
                let mut h = [0u8; 3];
                if io.read_exact(&mut h).is_err() {
                    break;
                }
                let delta = u32::from_be_bytes([0, h[0], h[1], h[2]]);
                entry.timestamp = entry.timestamp.wrapping_add(delta);
                entry.buf.clear();
                ext_ts = delta == 0xffffff;
            }
            _ => {}
        }
        if ext_ts {
            let mut h = [0u8; 4];
            if io.read_exact(&mut h).is_err() {
                break;
            }
            entry.timestamp = u32::from_be_bytes(h);
        }
        if entry.msg_len > 16 * 1024 * 1024 {
            break;
        }
        let want = (entry.msg_len - entry.buf.len()).min(chunk_size);
        if want > 0 {
            let mut buf = vec![0u8; want];
            if io.read_exact(&mut buf).is_err() {
                break;
            }
            entry.buf.extend_from_slice(&buf);
        }
        if entry.buf.len() < entry.msg_len {
            continue;
        }
        let msg_type = entry.msg_type;
        let payload = std::mem::take(&mut entry.buf);
        match msg_type {
            1 => {
                if payload.len() >= 4 {
                    chunk_size = (u32::from_be_bytes(payload[..4].try_into().unwrap())
                        & 0x7fff_ffff) as usize;
                    chunk_size = chunk_size.clamp(128, 65536);
                }
            }
            20 | 17 => {
                // AMF0 command (17 = AMF3, first byte is 0x00 marker)
                let body: &[u8] = if msg_type == 17 && !payload.is_empty() {
                    &payload[1..]
                } else {
                    &payload
                };
                match amf_first_string(body).as_deref() {
                    Some("connect") => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "_result");
                        amf_number(&mut p, 1.0);
                        amf_object(
                            &mut p,
                            &[("fmsVer", "FMS/3,0,1,123"), ("capabilities", "31")],
                        );
                        amf_object(
                            &mut p,
                            &[
                                ("level", "status"),
                                ("code", "NetConnection.Connect.Success"),
                                ("description", "Connection succeeded."),
                            ],
                        );
                        let _ = send_message(&mut io, 3, 0, 0, 20, &p, 4096);
                    }
                    Some("createStream") => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "_result");
                        amf_number(&mut p, 2.0);
                        amf_null(&mut p);
                        amf_number(&mut p, 1.0);
                        let _ = send_message(&mut io, 3, 0, 0, 20, &p, 4096);
                    }
                    Some("publish") => {
                        publishing = true;
                        let mut p = Vec::new();
                        amf_string(&mut p, "onStatus");
                        amf_number(&mut p, 0.0);
                        amf_null(&mut p);
                        amf_object(
                            &mut p,
                            &[
                                ("level", "status"),
                                ("code", "NetStream.Publish.Start"),
                                ("description", "Publishing started."),
                            ],
                        );
                        let _ = send_message(&mut io, 8, 0, 1, 20, &p, 4096);
                        let mut st = state.lock().unwrap();
                        st.error = None;
                        st.running = true;
                    }
                    Some("FCpublish") | Some("releaseStream") => {
                        let mut p = Vec::new();
                        amf_string(&mut p, "onFCPublish");
                        amf_number(&mut p, 0.0);
                        amf_null(&mut p);
                        amf_object(
                            &mut p,
                            &[("level", "status"), ("code", "NetStream.Publish.Start")],
                        );
                        let _ = send_message(&mut io, 3, 0, 0, 20, &p, 4096);
                    }
                    _ => {}
                }
            }
            9 if publishing && payload.len() >= 5 => {
                // FLV video tag: frame/codec, AVC packet type, cts(3)
                let codec = payload[0] & 0x0f;
                let packet_type = payload[1];
                if codec == 7 {
                    if packet_type == 0 {
                        // AVC sequence header = avcC
                        let c = &payload[5..];
                        if c.len() >= 7 {
                            let mut track = crate::media::Track {
                                nal_len_size: (c[4] & 0x03) as usize + 1,
                                ..Default::default()
                            };
                            let n_sps = (c[5] & 0x1f) as usize;
                            let mut pos = 6;
                            for _ in 0..n_sps {
                                if pos + 2 > c.len() {
                                    break;
                                }
                                let l = u16::from_be_bytes([c[pos], c[pos + 1]]) as usize;
                                pos += 2;
                                if track.sps.is_empty() && pos + l <= c.len() {
                                    track.sps = c[pos..pos + l].to_vec();
                                }
                                pos += l;
                            }
                            if pos < c.len() {
                                let n_pps = c[pos] as usize;
                                pos += 1;
                                for _ in 0..n_pps {
                                    if pos + 2 > c.len() {
                                        break;
                                    }
                                    let l = u16::from_be_bytes([c[pos], c[pos + 1]]) as usize;
                                    pos += 2;
                                    if track.pps.is_empty() && pos + l <= c.len() {
                                        track.pps = c[pos..pos + l].to_vec();
                                    }
                                    pos += l;
                                }
                            }
                            video_dec = VideoDecoder::new(&track).ok();
                        }
                    } else if packet_type == 1 {
                        let key = (payload[0] >> 4) == 1;
                        if let Some(dec) = video_dec.as_mut() {
                            if let Some(frame) = dec.decode_avcc(&payload[5..], key) {
                                frames += 1;
                                let mut st = state.lock().unwrap();
                                st.width = frame.width;
                                st.height = frame.height;
                                st.frame = Some(Arc::new(frame));
                                st.error = None;
                                if last.elapsed() >= Duration::from_secs(1) {
                                    st.fps = frames as f32 / last.elapsed().as_secs_f32();
                                    frames = 0;
                                    last = Instant::now();
                                }
                            }
                        }
                    }
                }
            }
            8 if publishing && payload.len() >= 2 => {
                let format = payload[0] >> 4;
                if format == 10 {
                    // AAC
                    if payload[1] == 0 {
                        audio_dec.set_asc(&payload[2..]);
                    } else {
                        let pcm = audio_dec.decode(&payload[2..], volume);
                        audio::push_media_audio(audio_state, &pcm);
                    }
                }
            }
            _ => {}
        }
    }
}
