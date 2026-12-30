//! Media (video/audio file) source decoding.
//!
//! Two backends behind one API (`MediaPlayer`):
//!
//! 1. **Native Rust** (all platforms, no system codecs): own demuxers
//!    for MP4/MOV, Matroska/WebM (EBML), AVI (RIFF) and WAV, decoding
//!    H.264 (OpenH264), AAC-LC (soundkit-aac) and PCM/float/G.711
//!    audio. This covers the files AdiStudio itself records and most
//!    phone/camera MP4s, plus H.264+AAC MKV/AVI.
//! 2. **Windows Media Foundation** (`cfg(windows)`): `IMFSourceReader`
//!    with RGB32 video + 48 kHz stereo PCM audio output, for
//!    everything the OS can decode — HEVC/VP9/AV1 (with the usual
//!    Windows codec extensions), MPEG-4, WMV, MP3, AC-3, Opus in
//!    WebM/MKV, etc. Used automatically when the native path cannot
//!    decode a file (or its audio track).
//!
//! Unsupported codec/container combinations produce an honest,
//! specific error naming the codec — never a fake/black frame.
//!
//! The original `Mp4File` / `VideoDecoder` / `AudioDecoder` API is
//! preserved (capture.rs drives it today); `Mp4File::open` now also
//! demuxes MKV/WebM/AVI/WAV into the same sample model, so those
//! H.264+AAC/PCM files play through the existing path unchanged.
//! `MediaPlayer` is the unified API the parent should hook into
//! `run_media` to get the Media Foundation fallback on Windows.

use crate::compose::Frame;
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use soundkit_aac::AacLcAccessUnitDecoder;

#[derive(Clone, Debug)]
pub struct Sample {
    pub pts: f64,
    pub dur: f64,
    pub offset: usize,
    pub len: usize,
    pub key: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub timescale: u32,
    pub samples: Vec<Sample>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub nal_len_size: usize,
    pub asc: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Human-readable codec name, e.g. "H.264", "AAC", "VP9".
    pub codec: String,
    /// Whether the native Rust decoder can decode this track.
    pub supported: bool,
    /// Video uses B-frames. The native OpenH264 decoder does not
    /// output B-frame pictures (measured: only reference frames,
    /// ~1/3 of a typical 30 fps B-frame file), so on Windows such
    /// files prefer Media Foundation; natively they still play at
    /// reference-frame rate.
    pub has_b_frames: bool,
}

/// A demuxed media file in the native sample model. Despite the
/// historical name this now covers MP4/MOV, MKV/WebM, AVI and WAV;
/// `format` says which. `data` holds the file bytes (or, for AVI, a
/// normalized buffer) that sample offsets point into.
#[allow(dead_code)] // format/codec fields read by parent UI hook
pub struct Mp4File {
    pub data: Vec<u8>,
    pub video: Option<Track>,
    pub audio: Option<Track>,
    pub duration: f64,
    /// Container name: "MP4/MOV", "Matroska (MKV)", "WebM", "AVI", "WAV".
    pub format: String,
    pub video_codec: String,
    pub audio_codec: String,
    /// False when an audio track exists but the native decoder
    /// cannot decode it (video still plays; on Windows the
    /// MediaPlayer API falls back to Media Foundation for sound).
    pub audio_supported: bool,
    pub video_has_b_frames: bool,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes(b[..2].try_into().unwrap())
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}

/// Error text suffix explaining where an unsupported codec *can* play.
fn unsupported_hint() -> &'static str {
    #[cfg(windows)]
    {
        "AdiStudio's built-in decoder supports H.264 video + AAC/PCM audio; \
         on Windows this file is handled by the Media Foundation path (MediaPlayer)."
    }
    #[cfg(not(windows))]
    {
        "AdiStudio's built-in decoder supports H.264 video + AAC/PCM audio; \
         other codecs need Windows Media Foundation (not available on this OS) \
         or conversion to H.264+AAC MP4/MKV."
    }
}

// ---------------------------------------------------------------------
// MP4 / MOV (ISO-BMFF) demuxer
// ---------------------------------------------------------------------

/// Iterate (type, body_range) of boxes in data[start..end].
fn boxes(data: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 8 <= end && pos + 8 <= data.len() {
        let size32 = be32(&data[pos..]) as usize;
        let typ: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
        let (header, size) = if size32 == 1 && pos + 16 <= data.len() {
            (
                16,
                u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap()) as usize,
            )
        } else if size32 == 0 {
            (8, end - pos)
        } else {
            (8, size32)
        };
        if size < header || pos + size > data.len() + 8 {
            break;
        }
        let body_end = (pos + size).min(data.len());
        out.push((typ, pos + header, body_end));
        if size == 0 {
            break;
        }
        pos += size;
    }
    out
}

fn find<'a>(data: &'a [u8], start: usize, end: usize, path: &[&[u8; 4]]) -> Option<(usize, usize)> {
    let mut cur = (start, end);
    for want in path {
        let mut found = None;
        for (typ, bs, be) in boxes(data, cur.0, cur.1) {
            if &typ == *want {
                found = Some((bs, be));
                break;
            }
        }
        cur = found?;
    }
    Some(cur)
}

/// Parse an avcC (AVCDecoderConfigurationRecord) into
/// (nal_len_size, sps, pps). Shared by MP4 and Matroska CodecPrivate.
fn parse_avcc(c: &[u8]) -> Option<(usize, Vec<u8>, Vec<u8>)> {
    if c.len() < 7 {
        return None;
    }
    let nal_len_size = (c[4] & 0x03) as usize + 1;
    let n_sps = (c[5] & 0x1f) as usize;
    let mut p = 6;
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    for _ in 0..n_sps {
        if p + 2 > c.len() {
            break;
        }
        let l = be16(&c[p..]) as usize;
        p += 2;
        if sps.is_empty() && p + l <= c.len() {
            sps = c[p..p + l].to_vec();
        }
        p += l;
    }
    if p < c.len() {
        let n_pps = c[p] as usize;
        p += 1;
        for _ in 0..n_pps {
            if p + 2 > c.len() {
                break;
            }
            let l = be16(&c[p..]) as usize;
            p += 2;
            if pps.is_empty() && p + l <= c.len() {
                pps = c[p..p + l].to_vec();
            }
            p += l;
        }
    }
    Some((nal_len_size, sps, pps))
}

/// Build an AudioSpecificConfig for AAC-LC at the given rate/channels
/// (for containers that don't carry one: AVI, some MKV).
pub(crate) fn make_asc(sample_rate: u32, channels: u32) -> Vec<u8> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let idx = RATES.iter().position(|&r| r == sample_rate).unwrap_or(3) as u16; // default 48 kHz
    let chan = channels.clamp(1, 7) as u16;
    let bits: u16 = (2 << 11) | (idx << 7) | (chan << 3); // AAC LC = 2
    bits.to_be_bytes().to_vec()
}

fn mp4_video_codec_name(fourcc: &[u8; 4]) -> (String, bool) {
    match fourcc {
        b"avc1" | b"avc3" => ("H.264".into(), true),
        b"hev1" | b"hvc1" => ("HEVC (H.265)".into(), false),
        b"av01" => ("AV1".into(), false),
        b"vp09" => ("VP9".into(), false),
        b"vp08" => ("VP8".into(), false),
        b"mp4v" => ("MPEG-4 Part 2".into(), false),
        b"mjpa" | b"mjpb" | b"jpeg" => ("MJPEG".into(), false),
        b"png " => ("PNG".into(), false),
        other => (format!("{} video", String::from_utf8_lossy(other)), false),
    }
}

fn mp4_audio_codec_name(fourcc: &[u8; 4], esds_object_type: Option<u8>) -> (String, bool) {
    match fourcc {
        b"mp4a" => match esds_object_type {
            Some(0x40) | Some(0x41) | None => ("AAC".into(), true),
            Some(0x6b) | Some(0x69) => ("MP3".into(), false),
            Some(0xa5) => ("AC-3".into(), false),
            Some(0xa6) => ("E-AC-3".into(), false),
            Some(t) => (format!("MPEG-4 audio (object type 0x{t:02x})"), false),
        },
        b"ac-3" => ("AC-3".into(), false),
        b"ec-3" => ("E-AC-3".into(), false),
        b"Opus" => ("Opus".into(), false),
        b"fLaC" => ("FLAC".into(), false),
        b"alac" => ("ALAC".into(), false),
        b".mp3" | b"mp3 " => ("MP3".into(), false),
        b"samr" => ("AMR-NB".into(), false),
        b"sawb" => ("AMR-WB".into(), false),
        b"lpcm" | b"sowt" | b"twos" | b"in24" | b"in32" | b"fl32" => {
            ("PCM".into(), false) // not wired for MP4 sample entries
        }
        other => (format!("{} audio", String::from_utf8_lossy(other)), false),
    }
}

fn parse_mp4_track(data: &[u8], ts: usize, te: usize) -> Option<(bool, Track)> {
    // hdlr handler type at body+8
    let (hs, he) = find(data, ts, te, &[b"mdia", b"hdlr"])?;
    if he - hs < 12 {
        return None;
    }
    let handler = &data[hs + 8..hs + 12];
    let is_video = handler == b"vide";
    let is_audio = handler == b"soun";
    if !is_video && !is_audio {
        return None;
    }
    let mut track = Track {
        nal_len_size: 4,
        ..Default::default()
    };
    if let Some((s, e)) = find(data, ts, te, &[b"mdia", b"mdhd"]) {
        if e - s >= 20 {
            let version = data[s];
            track.timescale = if version == 1 {
                if e - s >= 24 {
                    be32(&data[s + 20..])
                } else {
                    0
                }
            } else {
                be32(&data[s + 12..])
            };
        }
    }
    if track.timescale == 0 {
        track.timescale = if is_video { 30 } else { 48000 };
    }
    let stbl = find(data, ts, te, &[b"mdia", b"minf", b"stbl"])?;
    // stsd: sample entry fourcc determines the codec.
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stsd"]) {
        for (typ, bs, be) in boxes(data, s + 8, e) {
            if is_video {
                let (name, supported) = mp4_video_codec_name(&typ);
                track.codec = name;
                track.supported = supported;
                if be - bs >= 32 {
                    track.width = be16(&data[bs + 24..]) as u32;
                    track.height = be16(&data[bs + 26..]) as u32;
                }
                if supported {
                    if let Some((cs, ce)) = find(data, bs + 78.min(be - bs), be, &[b"avcC"]) {
                        if let Some((nls, sps, pps)) = parse_avcc(&data[cs..ce]) {
                            track.nal_len_size = nls;
                            track.sps = sps;
                            track.pps = pps;
                        }
                    }
                }
            } else {
                // esds may be nested at a non-box-aligned offset inside
                // mp4a; search for the box type directly.
                let mut object_type = None;
                if &typ == b"mp4a" {
                    if let Some(rel) = data[bs..be].windows(4).position(|w| w == b"esds") {
                        let cs = bs + rel + 4;
                        if cs < be {
                            if let Some((asc, ot)) = parse_esds(&data[cs..be]) {
                                track.asc = asc;
                                object_type = ot;
                            }
                        }
                    }
                }
                let (name, supported) = mp4_audio_codec_name(&typ, object_type);
                track.codec = name;
                track.supported = supported;
                if !supported {
                    track.asc.clear();
                }
            }
            break; // first sample entry wins
        }
    }
    // stts
    let mut deltas: Vec<u32> = Vec::new();
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stts"]) {
        if e - s >= 8 {
            let count = be32(&data[s + 4..]) as usize;
            let mut p = s + 8;
            for _ in 0..count {
                if p + 8 > e {
                    break;
                }
                let n = be32(&data[p..]) as usize;
                let d = be32(&data[p + 4..]);
                for _ in 0..n {
                    deltas.push(d);
                }
                p += 8;
            }
        }
    }
    // stsz
    let mut sizes: Vec<u32> = Vec::new();
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stsz"]) {
        if e - s >= 12 {
            let fixed = be32(&data[s + 4..]);
            let count = be32(&data[s + 8..]) as usize;
            if fixed != 0 {
                sizes = vec![fixed; count];
            } else {
                let mut p = s + 12;
                for _ in 0..count {
                    if p + 4 > e {
                        break;
                    }
                    sizes.push(be32(&data[p..]));
                    p += 4;
                }
            }
        }
    }
    // stsc + stco/co64 -> sample offsets
    let mut chunk_offsets: Vec<u64> = Vec::new();
    for name in [b"stco", b"co64"] {
        if let Some((s, e)) = find(data, stbl.0, stbl.1, &[name]) {
            if e - s >= 8 {
                let count = be32(&data[s + 4..]) as usize;
                let mut p = s + 8;
                for _ in 0..count {
                    if name == b"co64" {
                        if p + 8 > e {
                            break;
                        }
                        chunk_offsets.push(u64::from_be_bytes(data[p..p + 8].try_into().unwrap()));
                        p += 8;
                    } else {
                        if p + 4 > e {
                            break;
                        }
                        chunk_offsets.push(be32(&data[p..]) as u64);
                        p += 4;
                    }
                }
            }
        }
    }
    let mut stsc: Vec<(u32, u32)> = Vec::new(); // first_chunk, samples_per_chunk
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stsc"]) {
        if e - s >= 8 {
            let count = be32(&data[s + 4..]) as usize;
            let mut p = s + 8;
            for _ in 0..count {
                if p + 12 > e {
                    break;
                }
                stsc.push((be32(&data[p..]), be32(&data[p + 4..])));
                p += 12;
            }
        }
    }
    // stss keyframes (1-based)
    let mut keys: Vec<u32> = Vec::new();
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stss"]) {
        if e - s >= 8 {
            let count = be32(&data[s + 4..]) as usize;
            let mut p = s + 8;
            for _ in 0..count {
                if p + 4 > e {
                    break;
                }
                keys.push(be32(&data[p..]));
                p += 4;
            }
        }
    }
    let mut offsets: Vec<usize> = Vec::with_capacity(sizes.len());
    let mut sample_idx = 0usize;
    for (ci, coff) in chunk_offsets.iter().enumerate() {
        let chunk_no = ci as u32 + 1;
        let per = stsc
            .iter()
            .rev()
            .find(|(first, _)| chunk_no >= *first)
            .map(|(_, per)| *per)
            .unwrap_or(1);
        let mut off = *coff as usize;
        for _ in 0..per {
            if sample_idx >= sizes.len() {
                break;
            }
            offsets.push(off);
            off += sizes[sample_idx] as usize;
            sample_idx += 1;
        }
    }
    // ctts composition offsets > 0 (varying) => B-frame reorder.
    if is_video {
        if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"ctts"]) {
            if e - s >= 8 {
                let version = data[s];
                let count = be32(&data[s + 4..]) as usize;
                let mut p = s + 8;
                let mut offsets: Vec<i64> = Vec::new();
                for _ in 0..count {
                    if p + 8 > e {
                        break;
                    }
                    let off = be32(&data[p + 4..]);
                    offsets.push(if version == 1 {
                        off as i32 as i64
                    } else {
                        off as i64
                    });
                    p += 8;
                }
                if let (Some(min), Some(max)) = (offsets.iter().min(), offsets.iter().max()) {
                    track.has_b_frames = max > min;
                }
            }
        }
    }
    // NOTE: sample pts are decode-order (DTS) based; ctts composition
    // offsets (B-frame reorder, typically ≤2 frames) are not applied,
    // so displayed frames can lead audio by that reorder amount.
    let mut pts = 0f64;
    for (i, size) in sizes.iter().enumerate() {
        let dur_ticks = deltas.get(i).copied().unwrap_or(track.timescale / 30);
        let dur = dur_ticks as f64 / track.timescale as f64;
        track.samples.push(Sample {
            pts,
            dur,
            offset: offsets.get(i).copied().unwrap_or(0),
            len: *size as usize,
            key: keys.is_empty() || keys.contains(&(i as u32 + 1)),
        });
        pts += dur;
    }
    Some((is_video, track))
}

/// Extract (AudioSpecificConfig, objectTypeIndication) from an esds
/// box body (descriptor walk).
fn parse_esds(esds: &[u8]) -> Option<(Vec<u8>, Option<u8>)> {
    // skip version/flags, then descriptors: tag, length (7-bit varint)
    let mut p = 4usize;
    let mut object_type = None;
    fn read_len(b: &[u8], p: &mut usize) -> Option<usize> {
        let mut len = 0usize;
        for _ in 0..4 {
            if *p >= b.len() {
                return None;
            }
            let byte = b[*p];
            *p += 1;
            len = (len << 7) | (byte & 0x7f) as usize;
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some(len)
    }
    while p < esds.len() {
        let tag = esds[p];
        p += 1;
        let len = read_len(esds, &mut p)?;
        let end = (p + len).min(esds.len());
        match tag {
            0x03 => {
                // ES_Descriptor: ES_ID(2) + flags(1) [+ optional fields]
                if p + 3 > end {
                    return None;
                }
                let flags = esds[p + 2];
                p += 3;
                if flags & 0x80 != 0 {
                    p += 2;
                }
                if flags & 0x40 != 0 {
                    if p >= end {
                        return None;
                    }
                    p += 1 + esds[p] as usize;
                }
                if flags & 0x20 != 0 {
                    p += 2;
                }
            }
            0x04 => {
                // DecoderConfigDescriptor: objectType(1) + 12 bytes,
                // then nested 0x05
                if p < end {
                    object_type = Some(esds[p]);
                }
                p += 13;
            }
            0x05 => {
                return Some((esds[p..end].to_vec(), object_type));
            }
            _ => {
                p = end;
            }
        }
        if p > esds.len() {
            return None;
        }
    }
    object_type.map(|ot| (Vec::new(), Some(ot)))
}

fn parse_mp4(data: Vec<u8>) -> Result<Mp4File, String> {
    let format = if data.len() >= 12 && &data[4..8] == b"ftyp" && &data[8..12] == b"qt  " {
        "MOV (QuickTime)"
    } else {
        "MP4/MOV"
    }
    .to_owned();
    let Some((ms, me)) = find(&data, 0, data.len(), &[b"moov"]) else {
        return Err(format!(
            "Not a playable {format} file (no moov box). {}",
            unsupported_hint()
        ));
    };
    let fragmented = find(&data, 0, data.len(), &[b"moof"]).is_some()
        || find(&data, ms, me, &[b"mvex"]).is_some();
    let mut video = None;
    let mut audio = None;
    for (typ, bs, be) in boxes(&data, ms, me) {
        if &typ == b"trak" {
            if let Some((is_video, track)) = parse_mp4_track(&data, bs, be) {
                if is_video && video.is_none() {
                    video = Some(track);
                } else if !is_video && audio.is_none() {
                    audio = Some(track);
                }
            }
        }
    }
    finish_native(data, format, video, audio, fragmented)
}

/// Shared validation/finalization for the native demuxers.
fn finish_native(
    data: Vec<u8>,
    format: String,
    video: Option<Track>,
    audio: Option<Track>,
    fragmented_mp4: bool,
) -> Result<Mp4File, String> {
    if video.is_none() && audio.is_none() {
        return Err(format!(
            "No video or audio track found in this {format} file. {}",
            unsupported_hint()
        ));
    }
    if let Some(v) = &video {
        if !v.supported {
            return Err(format!(
                "Video codec is {} in a {format} file. {}",
                v.codec,
                unsupported_hint()
            ));
        }
        if v.sps.is_empty() {
            return Err(format!(
                "H.264 video track in this {format} file has no SPS/PPS configuration; \
                 the file may be corrupt or use in-band parameter sets only."
            ));
        }
        if v.samples.is_empty() {
            if fragmented_mp4 {
                return Err(
                    "This is a fragmented MP4 (fMP4/DASH-style, moof boxes); the built-in \
                     demuxer needs a regular MP4/MOV. On Windows the Media Foundation \
                     path (MediaPlayer) can play it."
                        .into(),
                );
            }
            return Err(format!("Video track in this {format} file has no samples."));
        }
    }
    let audio_supported = audio.as_ref().map(|a| a.supported).unwrap_or(true);
    if video.is_none() {
        if let Some(a) = &audio {
            if !a.supported {
                return Err(format!(
                    "Audio codec is {} in a {format} file. {}",
                    a.codec,
                    unsupported_hint()
                ));
            }
        }
    }
    let duration = [&video, &audio]
        .into_iter()
        .flatten()
        .flat_map(|t| t.samples.last().map(|s| s.pts + s.dur))
        .fold(0.0f64, f64::max);
    let video_codec = video.as_ref().map(|v| v.codec.clone()).unwrap_or_default();
    let audio_codec = audio.as_ref().map(|a| a.codec.clone()).unwrap_or_default();
    let video_has_b_frames = video.as_ref().map(|v| v.has_b_frames).unwrap_or(false);
    Ok(Mp4File {
        data,
        video,
        audio,
        duration,
        format,
        video_codec,
        audio_codec,
        audio_supported,
        video_has_b_frames,
    })
}

// ---------------------------------------------------------------------
// Matroska / WebM (EBML) demuxer
// ---------------------------------------------------------------------

/// EBML element ID: vint with marker bits kept. Returns (id, len).
fn ebml_id(data: &[u8], pos: usize, end: usize) -> Option<(u32, usize)> {
    if pos >= end || pos >= data.len() {
        return None;
    }
    let first = data[pos];
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || pos + len > end || pos + len > data.len() {
        return None;
    }
    let mut id = 0u32;
    for i in 0..len {
        id = (id << 8) | data[pos + i] as u32;
    }
    Some((id, len))
}

/// EBML data size: vint with marker stripped; all-ones = unknown.
fn ebml_size(data: &[u8], pos: usize, end: usize) -> Option<(Option<u64>, usize)> {
    if pos >= end || pos >= data.len() {
        return None;
    }
    let first = data[pos];
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || pos + len > end || pos + len > data.len() {
        return None;
    }
    let mask: u8 = if len >= 8 { 0 } else { 0xff >> len };
    let mut value = (first & mask) as u64;
    for i in 1..len {
        value = (value << 8) | data[pos + i] as u64;
    }
    let unknown = value == (1u64 << (7 * len)) - 1;
    Some((if unknown { None } else { Some(value) }, len))
}

/// Next element: (id, body_start, body_end, next_pos).
/// Unknown-size elements extend to `end` (parent end).
fn ebml_next(data: &[u8], pos: usize, end: usize) -> Option<(u32, usize, usize, usize)> {
    let (id, id_len) = ebml_id(data, pos, end)?;
    let (size, size_len) = ebml_size(data, pos + id_len, end)?;
    let body_start = pos + id_len + size_len;
    let body_end = match size {
        Some(s) => (body_start + s as usize).min(end).min(data.len()),
        None => end.min(data.len()),
    };
    if body_start > body_end {
        return None;
    }
    Some((id, body_start, body_end, body_end))
}

fn ebml_uint(data: &[u8], start: usize, end: usize) -> u64 {
    let mut v = 0u64;
    for i in start..end.min(start + 8) {
        v = (v << 8) | data[i] as u64;
    }
    v
}

fn ebml_float(data: &[u8], start: usize, end: usize) -> f64 {
    match end - start {
        4 => f32::from_be_bytes(data[start..end].try_into().unwrap()) as f64,
        8 => f64::from_be_bytes(data[start..end].try_into().unwrap()),
        _ => 0.0,
    }
}

fn ebml_str(data: &[u8], start: usize, end: usize) -> String {
    String::from_utf8_lossy(&data[start..end])
        .trim_end_matches('\0')
        .to_owned()
}

#[derive(Default)]
struct MkvTrackInfo {
    number: u64,
    kind: u64, // 1 video, 2 audio
    codec_id: String,
    codec_private: Vec<u8>,
    width: u32,
    height: u32,
    sample_rate: f64,
    channels: u64,
    bit_depth: u64,
    default_duration_ns: u64,
}

fn mkv_codec_name(codec_id: &str) -> (String, bool) {
    match codec_id {
        "V_MPEG4/ISO/AVC" => ("H.264".into(), true),
        "V_MPEG4/ISO/HEVC" => ("HEVC (H.265)".into(), false),
        "V_AV1" => ("AV1".into(), false),
        "V_VP9" => ("VP9".into(), false),
        "V_VP8" => ("VP8".into(), false),
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" => ("MPEG-4 Part 2".into(), false),
        "V_MPEG2" => ("MPEG-2".into(), false),
        "V_MJPEG" => ("MJPEG".into(), false),
        "V_MS/VFW/FOURCC" => ("Video for Windows codec".into(), false),
        "A_AAC" | "A_AAC/MPEG2/LC" | "A_AAC/MPEG4/LC" | "A_AAC/MPEG4/LC/SBR"
        | "A_AAC/MPEG4/LTP" | "A_AAC/MPEG2/LC/SBR" => ("AAC".into(), true),
        "A_OPUS" => ("Opus".into(), false),
        "A_VORBIS" => ("Vorbis".into(), false),
        "A_MPEG/L3" => ("MP3".into(), false),
        "A_MPEG/L2" => ("MP2".into(), false),
        "A_MPEG/L1" => ("MP1".into(), false),
        "A_AC3" => ("AC-3".into(), false),
        "A_EAC3" => ("E-AC-3".into(), false),
        "A_DTS" => ("DTS".into(), false),
        "A_FLAC" => ("FLAC".into(), false),
        "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE" => ("PCM".into(), true),
        "A_MS/ACM" => ("Windows ACM audio codec".into(), false),
        other => (other.to_owned(), false),
    }
}

/// Parse a Matroska Block/SimpleBlock body into
/// (track_number, timecode, keyframe, frame ranges in file offsets).
fn mkv_block_frames(
    data: &[u8],
    start: usize,
    end: usize,
) -> Option<(u64, i64, bool, Vec<(usize, usize)>)> {
    // track number: vint with marker stripped
    let (track_vint, tlen) = ebml_size(data, start, end)?;
    let track = track_vint?;
    let mut pos = start + tlen;
    if pos + 3 > end {
        return None;
    }
    let timecode = i16::from_be_bytes([data[pos], data[pos + 1]]) as i64;
    let flags = data[pos + 2];
    pos += 3;
    let key = flags & 0x80 != 0;
    let lacing = (flags >> 1) & 0x03;
    if lacing == 0 {
        return Some((track, timecode, key, vec![(pos, end - pos)]));
    }
    if pos >= end {
        return None;
    }
    let n_frames = data[pos] as usize + 1;
    pos += 1;
    let mut sizes: Vec<usize> = Vec::with_capacity(n_frames);
    match lacing {
        1 => {
            // Xiph lacing: sizes as runs of 255-terminated bytes
            for _ in 0..n_frames - 1 {
                let mut size = 0usize;
                loop {
                    if pos >= end {
                        return None;
                    }
                    let b = data[pos];
                    pos += 1;
                    size += b as usize;
                    if b < 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        2 => {
            // Fixed-size lacing
            let total = end - pos;
            if total % n_frames != 0 {
                return None;
            }
            sizes = vec![total / n_frames; n_frames - 1];
        }
        3 => {
            // EBML lacing: first size unsigned vint, rest signed vint deltas
            let (first, l) = ebml_size(data, pos, end)?;
            let mut cur = first? as i64;
            pos += l;
            sizes.push(cur as usize);
            for _ in 1..n_frames - 1 {
                // signed vint: value - (2^(7*len-1) - 1)
                let (raw, l) = ebml_size(data, pos, end)?;
                let raw = raw? as i64;
                let bias = (1i64 << (7 * l - 1)) - 1;
                cur += raw - bias;
                if cur < 0 {
                    return None;
                }
                pos += l;
                sizes.push(cur as usize);
            }
        }
        _ => return None,
    }
    let used: usize = sizes.iter().sum();
    if pos + used > end {
        return None;
    }
    sizes.push(end - pos - used);
    let mut frames = Vec::with_capacity(n_frames);
    let mut off = pos;
    for size in sizes {
        frames.push((off, size));
        off += size;
    }
    Some((track, timecode, key, frames))
}

fn parse_matroska(data: Vec<u8>) -> Result<Mp4File, String> {
    // EBML header (DocType) then Segment.
    let mut doc_type = String::new();
    let mut segment: Option<(usize, usize)> = None;
    let mut pos = 0usize;
    while let Some((id, bs, be, next)) = ebml_next(&data, pos, data.len()) {
        match id {
            0x1A45_DFA3 => {
                let mut p = bs;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(&data, p, be) {
                    if cid == 0x4282 {
                        doc_type = ebml_str(&data, cbs, cbe);
                    }
                    if cnext <= p {
                        break;
                    }
                    p = cnext;
                }
            }
            0x1853_8067 => {
                segment = Some((bs, be));
                break;
            }
            _ => {}
        }
        if next <= pos {
            break;
        }
        pos = next;
    }
    let (seg_start, seg_end) = segment.ok_or("Matroska file has no Segment element")?;
    let format = if doc_type == "webm" {
        "WebM".to_owned()
    } else {
        "Matroska (MKV)".to_owned()
    };

    let mut timestamp_scale: u64 = 1_000_000; // ns per tick
    let mut info_duration: Option<f64> = None;
    let mut track_infos: Vec<MkvTrackInfo> = Vec::new();
    // (track_number, pts_seconds, key, offset, len)
    let mut raw_samples: Vec<(u64, f64, bool, usize, usize)> = Vec::new();

    let mut pos = seg_start;
    while let Some((id, bs, be, next)) = ebml_next(&data, pos, seg_end) {
        match id {
            0x1549_A966 => {
                // Info
                let mut p = bs;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(&data, p, be) {
                    match cid {
                        0x2AD7_B1 => timestamp_scale = ebml_uint(&data, cbs, cbe).max(1),
                        0x4489 => info_duration = Some(ebml_float(&data, cbs, cbe)),
                        _ => {}
                    }
                    if cnext <= p {
                        break;
                    }
                    p = cnext;
                }
            }
            0x1654_AE6B => {
                // Tracks
                let mut p = bs;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(&data, p, be) {
                    if cid == 0xAE {
                        track_infos.push(parse_mkv_track_entry(&data, cbs, cbe));
                    }
                    if cnext <= p {
                        break;
                    }
                    p = cnext;
                }
            }
            0x1F43_B675 => {
                // Cluster; unknown-size clusters end at the next
                // segment-level element, which ebml_next reports as
                // extending to seg_end — so stop the inner walk when
                // a segment-level ID appears and reprocess it outside.
                let mut cluster_ts: u64 = 0;
                let mut p = bs;
                let mut outer_next = next;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(&data, p, be) {
                    match cid {
                        0xE7 => cluster_ts = ebml_uint(&data, cbs, cbe),
                        0xA3 => {
                            if let Some((track, tc, key, frames)) =
                                mkv_block_frames(&data, cbs, cbe)
                            {
                                let pts =
                                    (cluster_ts as i64 + tc) as f64 * timestamp_scale as f64 / 1e9;
                                for (i, (off, len)) in frames.into_iter().enumerate() {
                                    raw_samples.push((track, pts, key && i == 0, off, len));
                                }
                            }
                        }
                        0xA0 => {
                            // BlockGroup: Block + optional ReferenceBlock
                            let mut has_ref = false;
                            let mut block: Option<(usize, usize)> = None;
                            let mut q = cbs;
                            while let Some((gid, gbs, gbe, gnext)) = ebml_next(&data, q, cbe) {
                                match gid {
                                    0xA1 => block = Some((gbs, gbe)),
                                    0xFB => has_ref = true,
                                    _ => {}
                                }
                                if gnext <= q {
                                    break;
                                }
                                q = gnext;
                            }
                            if let Some((gbs, gbe)) = block {
                                if let Some((track, tc, _key, frames)) =
                                    mkv_block_frames(&data, gbs, gbe)
                                {
                                    let pts = (cluster_ts as i64 + tc) as f64
                                        * timestamp_scale as f64
                                        / 1e9;
                                    for (i, (off, len)) in frames.into_iter().enumerate() {
                                        raw_samples.push((
                                            track,
                                            pts,
                                            !has_ref && i == 0,
                                            off,
                                            len,
                                        ));
                                    }
                                }
                            }
                        }
                        // Segment-level elements: unknown-size cluster ended.
                        0x1F43_B675 | 0x1C53_BB6B | 0x1654_AE6B | 0x1549_A966 | 0x1254_C367
                        | 0x1941_A469 | 0x1043_A770 | 0x114D_9B74 => {
                            outer_next = p;
                            break;
                        }
                        _ => {}
                    }
                    if cnext <= p {
                        break;
                    }
                    p = cnext;
                }
                if outer_next != next {
                    pos = outer_next;
                    continue;
                }
            }
            _ => {}
        }
        if next <= pos {
            break;
        }
        pos = next;
    }

    let scale_s = timestamp_scale as f64 / 1e9;
    let build_track = |info: &MkvTrackInfo| -> Track {
        let (codec, supported) = mkv_codec_name(&info.codec_id);
        let mut track = Track {
            timescale: 1000,
            width: info.width,
            height: info.height,
            codec,
            supported,
            nal_len_size: 4,
            ..Default::default()
        };
        if info.codec_id == "V_MPEG4/ISO/AVC" {
            if let Some((nls, sps, pps)) = parse_avcc(&info.codec_private) {
                track.nal_len_size = nls;
                track.sps = sps;
                track.pps = pps;
            }
        }
        if info.codec_id.starts_with("A_AAC") {
            track.asc = if info.codec_private.len() >= 2 {
                info.codec_private.clone()
            } else {
                make_asc(info.sample_rate as u32, info.channels.max(1) as u32)
            };
        }
        if info.codec_id.starts_with("A_PCM") {
            let kind = if info.codec_id == "A_PCM/FLOAT/IEEE" {
                1
            } else {
                0
            };
            let bits = if info.bit_depth > 0 {
                info.bit_depth as u8
            } else if kind == 1 {
                32
            } else {
                16
            };
            // Big-endian PCM is rare; native decoder assumes little.
            if info.codec_id == "A_PCM/INT/BIG" {
                track.supported = false;
                track.codec = "PCM (big-endian)".into();
            } else {
                track.asc = pcm_marker(
                    info.sample_rate as u32,
                    info.channels.max(1) as u8,
                    bits,
                    kind,
                );
            }
        }
        let default_dur = if info.default_duration_ns > 0 {
            info.default_duration_ns as f64 / 1e9
        } else if info.kind == 1 {
            1.0 / 30.0
        } else if info.sample_rate > 0.0 {
            1024.0 / info.sample_rate
        } else {
            0.021
        };
        let mut samples: Vec<Sample> = raw_samples
            .iter()
            .filter(|(t, ..)| *t == info.number)
            .map(|(_, pts, key, off, len)| Sample {
                pts: pts.max(0.0),
                dur: default_dur,
                offset: *off,
                len: *len,
                key: *key || info.kind == 2,
            })
            .collect();
        if info.kind == 1 {
            // Block timestamps are presentation times; in decode
            // order they jump around when B-frames are present.
            // Reassign the sorted pts in decode order (DTS-style
            // scheduling, like the MP4 path) so playback does not
            // stall waiting for a future-pts reference frame.
            let mut sorted: Vec<f64> = samples.iter().map(|s| s.pts).collect();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            track.has_b_frames = samples
                .iter()
                .zip(sorted.iter())
                .any(|(s, sorted_pts)| (s.pts - sorted_pts).abs() > 0.001);
            for (s, pts) in samples.iter_mut().zip(sorted.iter()) {
                s.pts = *pts;
            }
        }
        // Duration from next sample's pts where that is sane
        // (laced frames share a pts; keep the default there).
        for i in 0..samples.len().saturating_sub(1) {
            let d = samples[i + 1].pts - samples[i].pts;
            if d > 0.0 && d < 2.0 {
                samples[i].dur = d;
            }
        }
        track.samples = samples;
        track
    };

    let video = track_infos.iter().find(|t| t.kind == 1).map(&build_track);
    let audio = track_infos.iter().find(|t| t.kind == 2).map(&build_track);
    let mut file = finish_native(data, format, video, audio, false)?;
    if let Some(d) = info_duration {
        let secs = d * scale_s;
        if secs > file.duration {
            file.duration = secs;
        }
    }
    Ok(file)
}

fn parse_mkv_track_entry(data: &[u8], start: usize, end: usize) -> MkvTrackInfo {
    let mut info = MkvTrackInfo {
        sample_rate: 48000.0,
        channels: 2,
        ..Default::default()
    };
    let mut p = start;
    while let Some((id, bs, be, next)) = ebml_next(data, p, end) {
        match id {
            0xD7 => info.number = ebml_uint(data, bs, be),
            0x83 => info.kind = ebml_uint(data, bs, be),
            0x86 => info.codec_id = ebml_str(data, bs, be),
            0x63A2 => info.codec_private = data[bs..be].to_vec(),
            0x23E383 => info.default_duration_ns = ebml_uint(data, bs, be),
            0xE0 => {
                // Video
                let mut q = bs;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(data, q, be) {
                    match cid {
                        0xB0 => info.width = ebml_uint(data, cbs, cbe) as u32,
                        0xBA => info.height = ebml_uint(data, cbs, cbe) as u32,
                        _ => {}
                    }
                    if cnext <= q {
                        break;
                    }
                    q = cnext;
                }
            }
            0xE1 => {
                // Audio
                let mut q = bs;
                while let Some((cid, cbs, cbe, cnext)) = ebml_next(data, q, be) {
                    match cid {
                        0xB5 => info.sample_rate = ebml_float(data, cbs, cbe),
                        0x9F => info.channels = ebml_uint(data, cbs, cbe),
                        0x6264 => info.bit_depth = ebml_uint(data, cbs, cbe),
                        _ => {}
                    }
                    if cnext <= q {
                        break;
                    }
                    q = cnext;
                }
            }
            _ => {}
        }
        if next <= p {
            break;
        }
        p = next;
    }
    info
}

// ---------------------------------------------------------------------
// AVI (RIFF) demuxer. H.264 samples are normalized (Annex B -> AVCC)
// into a synthetic buffer that sample offsets point into.
// ---------------------------------------------------------------------

/// RIFF chunks in data[start..end]: (fourcc, body_start, body_end).
fn riff_chunks(data: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 8 <= end && pos + 8 <= data.len() {
        let typ: [u8; 4] = data[pos..pos + 4].try_into().unwrap();
        let size = le32(&data[pos + 4..]) as usize;
        let body_start = pos + 8;
        let body_end = (body_start + size).min(end).min(data.len());
        out.push((typ, body_start, body_end));
        pos = body_start + size + (size & 1);
    }
    out
}

#[derive(Default)]
struct AviStream {
    is_video: bool,
    handler: [u8; 4],
    scale: u32,
    rate: u32,
    length: u32,
    // video strf
    width: u32,
    height: u32,
    compression: [u8; 4],
    strf_extra: Vec<u8>,
    // audio strf
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

/// True if an AVCC sample's first slice NAL is a B slice
/// (slice_type 1 or 6 in the slice header). Used for AVI, which
/// carries no composition-offset table.
fn avcc_sample_is_b_slice(sample: &[u8], nal_len_size: usize) -> bool {
    let mut p = 0usize;
    while p + nal_len_size <= sample.len() {
        let mut len = 0usize;
        for i in 0..nal_len_size {
            len = (len << 8) | sample[p + i] as usize;
        }
        p += nal_len_size;
        if len == 0 || p + len > sample.len() {
            break;
        }
        let nal = &sample[p..p + len];
        p += len;
        if nal.is_empty() || (nal[0] & 0x1f) != 1 && (nal[0] & 0x1f) != 5 {
            continue; // not a coded slice
        }
        // RBSP: strip emulation-prevention bytes, then read
        // first_mb_in_slice ue(v), slice_type ue(v).
        let mut rbsp = Vec::with_capacity(nal.len());
        let mut i = 1usize; // skip NAL header
        while i < nal.len() {
            if i + 2 < nal.len() && nal[i] == 0 && nal[i + 1] == 0 && nal[i + 2] == 3 {
                rbsp.extend_from_slice(&[0, 0]);
                i += 3;
            } else {
                rbsp.push(nal[i]);
                i += 1;
            }
        }
        let mut pos = 0usize;
        let ue = |pos: &mut usize| -> Option<u32> {
            let mut zeros = 0usize;
            loop {
                let byte = *rbsp.get(*pos / 8)?;
                let b = (byte >> (7 - *pos % 8)) & 1;
                *pos += 1;
                if b == 1 {
                    break;
                }
                zeros += 1;
                if zeros > 31 {
                    return None;
                }
            }
            let mut suffix = 0u32;
            for _ in 0..zeros {
                let byte = *rbsp.get(*pos / 8)?;
                let b = (byte >> (7 - *pos % 8)) & 1;
                *pos += 1;
                suffix = (suffix << 1) | b as u32;
            }
            Some((1u32 << zeros) - 1 + suffix)
        };
        let _first_mb = ue(&mut pos);
        if let Some(slice_type) = ue(&mut pos) {
            return slice_type == 1 || slice_type == 6;
        }
        return false;
    }
    false
}

fn parse_avi(data: Vec<u8>) -> Result<Mp4File, String> {
    let mut streams: Vec<AviStream> = Vec::new();
    let mut movi: Option<(usize, usize)> = None;
    let mut idx1: Option<(usize, usize)> = None;
    let mut avih_fps = 0f64;

    // Top level: RIFF body starts at 12; walk its chunks.
    for (typ, bs, be) in riff_chunks(&data, 12, data.len()) {
        if &typ == b"LIST" && be - bs >= 4 {
            match &data[bs..bs + 4] {
                b"hdrl" => {
                    for (t2, s2, e2) in riff_chunks(&data, bs + 4, be) {
                        if &t2 == b"avih" && e2 - s2 >= 40 {
                            let usec = le32(&data[s2..]);
                            if usec > 0 {
                                avih_fps = 1e6 / usec as f64;
                            }
                        } else if &t2 == b"LIST" && e2 - s2 >= 4 && &data[s2..s2 + 4] == b"strl" {
                            streams.push(parse_avi_strl(&data, s2 + 4, e2));
                        }
                    }
                }
                b"movi" => movi = Some((bs + 4, be)),
                _ => {}
            }
        } else if &typ == b"idx1" {
            idx1 = Some((bs, be));
        }
    }
    let (movi_start, movi_end) = movi.ok_or("AVI file has no movi list")?;
    let video_idx = streams.iter().position(|s| s.is_video);
    let audio_idx = streams.iter().position(|s| !s.is_video);

    // Keyframe flags from idx1, in per-stream order.
    let mut key_flags: std::collections::HashMap<usize, Vec<bool>> = Default::default();
    if let Some((s, e)) = idx1 {
        let mut p = s;
        while p + 16 <= e {
            let id = &data[p..p + 4];
            if id[0].is_ascii_digit() && id[1].is_ascii_digit() {
                let stream_no = ((id[0] - b'0') * 10 + (id[1] - b'0')) as usize;
                let flags = le32(&data[p + 4..]);
                key_flags
                    .entry(stream_no)
                    .or_default()
                    .push(flags & 0x10 != 0);
            }
            p += 16;
        }
    }

    // Collect raw chunks per stream in file order.
    let mut video_chunks: Vec<(usize, usize)> = Vec::new();
    let mut audio_chunks: Vec<(usize, usize)> = Vec::new();
    for (typ, bs, be) in riff_chunks(&data, movi_start, movi_end) {
        if typ[0].is_ascii_digit() && typ[1].is_ascii_digit() {
            let stream_no = ((typ[0] - b'0') * 10 + (typ[1] - b'0')) as usize;
            let kind = &typ[2..4];
            if Some(stream_no) == video_idx && (kind == b"dc" || kind == b"db") {
                video_chunks.push((bs, be - bs));
            } else if Some(stream_no) == audio_idx && kind == b"wb" {
                audio_chunks.push((bs, be - bs));
            }
        }
    }

    let mut out_data: Vec<u8> = Vec::new();
    let mut video: Option<Track> = None;
    let mut audio: Option<Track> = None;

    if let Some(vi) = video_idx {
        let st = &streams[vi];
        let fourcc = if st.compression != [0; 4] {
            st.compression
        } else {
            st.handler
        };
        let (codec, supported) = avi_video_codec(&fourcc);
        let fps = if st.rate > 0 && st.scale > 0 {
            st.rate as f64 / st.scale as f64
        } else if avih_fps > 0.0 {
            avih_fps
        } else {
            30.0
        };
        let mut track = Track {
            timescale: 1000,
            width: st.width,
            height: st.height,
            codec,
            supported,
            nal_len_size: 4,
            ..Default::default()
        };
        if supported {
            // SPS/PPS may live in strf extra as an avcC record.
            if st.strf_extra.len() >= 7 {
                if let Some((nls, sps, pps)) = parse_avcc(&st.strf_extra) {
                    if !sps.is_empty() {
                        track.nal_len_size = nls;
                        track.sps = sps;
                        track.pps = pps;
                    }
                }
            }
            let keys = key_flags.get(&vi);
            for (i, (off, len)) in video_chunks.iter().enumerate() {
                let raw = &data[*off..*off + *len];
                let annexb = raw.starts_with(&[0, 0, 0, 1]) || raw.starts_with(&[0, 0, 1]);
                let sample_offset = out_data.len();
                let sample_len;
                let mut key = keys.and_then(|k| k.get(i).copied()).unwrap_or(i == 0);
                if annexb {
                    let (avcc, sps, pps, is_key) = crate::mp4::annexb_to_avcc(raw);
                    if track.sps.is_empty() {
                        if let Some(s) = sps {
                            track.sps = s;
                        }
                    }
                    if track.pps.is_empty() {
                        if let Some(p) = pps {
                            track.pps = p;
                        }
                    }
                    key = key || is_key;
                    sample_len = avcc.len();
                    out_data.extend_from_slice(&avcc);
                } else {
                    sample_len = raw.len();
                    out_data.extend_from_slice(raw);
                }
                track.samples.push(Sample {
                    pts: i as f64 / fps,
                    dur: 1.0 / fps,
                    offset: sample_offset,
                    len: sample_len,
                    key,
                });
            }
        }
        if supported {
            track.has_b_frames = track.samples.iter().any(|s| {
                avcc_sample_is_b_slice(
                    &out_data[s.offset..(s.offset + s.len).min(out_data.len())],
                    track.nal_len_size,
                )
            });
        }
        video = Some(track);
    }

    if let Some(ai) = audio_idx {
        let st = &streams[ai];
        let (codec, supported, asc) = avi_audio_codec(st);
        let mut track = Track {
            timescale: st.sample_rate.max(1),
            codec,
            supported,
            asc,
            nal_len_size: 4,
            ..Default::default()
        };
        let mut pts = 0f64;
        for (off, len) in &audio_chunks {
            let dur = if st.format_tag == 1 && st.sample_rate > 0 && st.channels > 0 {
                let bytes_per_frame = (st.channels as usize) * (st.bits.max(8) as usize / 8);
                *len as f64 / (st.sample_rate as f64 * bytes_per_frame as f64)
            } else if st.sample_rate > 0 {
                1024.0 / st.sample_rate as f64 // AAC frame
            } else {
                0.021
            };
            let sample_offset = out_data.len();
            out_data.extend_from_slice(&data[*off..*off + *len]);
            track.samples.push(Sample {
                pts,
                dur,
                offset: sample_offset,
                len: *len,
                key: true,
            });
            pts += dur;
        }
        audio = Some(track);
    }

    finish_native(out_data, "AVI".into(), video, audio, false)
}

fn parse_avi_strl(data: &[u8], start: usize, end: usize) -> AviStream {
    let mut st = AviStream::default();
    for (typ, bs, be) in riff_chunks(data, start, end) {
        match &typ {
            b"strh" if be - bs >= 36 => {
                st.is_video = &data[bs..bs + 4] == b"vids";
                st.handler = data[bs + 4..bs + 8].try_into().unwrap();
                st.scale = le32(&data[bs + 20..]);
                st.rate = le32(&data[bs + 24..]);
                st.length = le32(&data[bs + 32..]);
            }
            b"strf" => {
                if st.is_video && be - bs >= 40 {
                    st.width = (le32(&data[bs + 4..]) as i32).unsigned_abs();
                    st.height = (le32(&data[bs + 8..]) as i32).unsigned_abs();
                    st.compression = data[bs + 16..bs + 20].try_into().unwrap();
                    let header_size = (le32(&data[bs..]) as usize).max(40);
                    if bs + header_size < be {
                        st.strf_extra = data[bs + header_size..be].to_vec();
                    }
                } else if !st.is_video && be - bs >= 16 {
                    st.format_tag = le16(&data[bs..]);
                    st.channels = le16(&data[bs + 2..]);
                    st.sample_rate = le32(&data[bs + 4..]);
                    st.bits = le16(&data[bs + 14..]);
                    if be - bs > 18 {
                        st.strf_extra = data[bs + 18..be].to_vec();
                    }
                }
            }
            _ => {}
        }
    }
    st
}

fn avi_video_codec(fourcc: &[u8; 4]) -> (String, bool) {
    let upper: [u8; 4] = fourcc.map(|b| b.to_ascii_uppercase());
    match &upper {
        b"H264" | b"AVC1" | b"X264" => ("H.264".into(), true),
        b"H265" | b"HEVC" => ("HEVC (H.265)".into(), false),
        b"XVID" | b"DX50" | b"FMP4" | b"MP4V" | b"DIVX" => ("MPEG-4 Part 2".into(), false),
        b"MJPG" | b"JPEG" => ("MJPEG".into(), false),
        b"WMV3" => ("WMV3".into(), false),
        b"VP90" => ("VP9".into(), false),
        b"AV01" => ("AV1".into(), false),
        other => (format!("{} video", String::from_utf8_lossy(other)), false),
    }
}

fn avi_audio_codec(st: &AviStream) -> (String, bool, Vec<u8>) {
    match st.format_tag {
        0x0001 => (
            "PCM".into(),
            true,
            pcm_marker(
                st.sample_rate,
                st.channels.max(1) as u8,
                st.bits.max(8) as u8,
                0,
            ),
        ),
        0x0003 => (
            "IEEE float PCM".into(),
            true,
            pcm_marker(st.sample_rate, st.channels.max(1) as u8, 32, 1),
        ),
        0x00ff | 0x1610 => (
            "AAC".into(),
            true,
            make_asc(st.sample_rate, st.channels.max(1) as u32),
        ),
        0x0055 | 0x0050 => ("MP3".into(), false, Vec::new()),
        0x2000 => ("AC-3".into(), false, Vec::new()),
        0x2001 => ("DTS".into(), false, Vec::new()),
        0x0161 | 0x0162 | 0x0163 => ("WMA".into(), false, Vec::new()),
        0x00fe => (
            "AAC".into(),
            true,
            make_asc(st.sample_rate, st.channels.max(1) as u32),
        ),
        other => (format!("audio format 0x{other:04x}"), false, Vec::new()),
    }
}

// ---------------------------------------------------------------------
// WAV (RIFF) — PCM / float / G.711 audio-only
// ---------------------------------------------------------------------

/// Marker stored in `Track.asc` for raw-PCM audio tracks so the
/// existing AudioDecoder API can decode them: "ADPCM1" + rate u32 LE
/// + channels u8 + bits u8 + kind u8 (0=int, 1=float, 2=A-law, 3=µ-law).
pub(crate) fn pcm_marker(rate: u32, channels: u8, bits: u8, kind: u8) -> Vec<u8> {
    let mut v = b"ADPCM1".to_vec();
    v.extend_from_slice(&rate.to_le_bytes());
    v.push(channels);
    v.push(bits);
    v.push(kind);
    v
}

fn parse_wav(data: Vec<u8>) -> Result<Mp4File, String> {
    let mut format_tag = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut audio_data: Option<(usize, usize)> = None;
    for (typ, bs, be) in riff_chunks(&data, 12, data.len()) {
        match &typ {
            b"fmt " if be - bs >= 16 => {
                format_tag = le16(&data[bs..]);
                channels = le16(&data[bs + 2..]);
                sample_rate = le32(&data[bs + 4..]);
                bits = le16(&data[bs + 14..]);
                if format_tag == 0xfffe && be - bs >= 40 {
                    // WAVE_FORMAT_EXTENSIBLE: SubFormat GUID starts
                    // with the real format tag (u16 LE).
                    format_tag = le16(&data[bs + 24..]);
                }
            }
            b"data" => audio_data = Some((bs, be)),
            _ => {}
        }
    }
    let (ds, de) = audio_data.ok_or("WAV file has no data chunk")?;
    if sample_rate == 0 || channels == 0 {
        return Err("WAV file has an invalid fmt chunk".into());
    }
    let (codec, kind, eff_bits): (&str, u8, u8) = match format_tag {
        0x0001 => ("PCM", 0, bits.max(8) as u8),
        0x0003 => ("IEEE float PCM", 1, 32),
        0x0006 => ("G.711 A-law", 2, 8),
        0x0007 => ("G.711 µ-law", 3, 8),
        0x0055 => {
            return Err(format!(
                "This WAV file contains MP3 audio. {}",
                unsupported_hint()
            ))
        }
        other => {
            return Err(format!(
                "WAV audio format 0x{other:04x} is not PCM/float/G.711. {}",
                unsupported_hint()
            ))
        }
    };
    let bytes_per_frame = channels as usize * (eff_bits as usize / 8).max(1);
    let frames_per_chunk = (sample_rate / 50).max(1) as usize; // 20 ms
    let chunk_bytes = frames_per_chunk * bytes_per_frame;
    let mut samples = Vec::new();
    let mut pos = ds;
    let mut index = 0usize;
    while pos < de {
        let len = chunk_bytes.min(de - pos);
        samples.push(Sample {
            pts: index as f64 * frames_per_chunk as f64 / sample_rate as f64,
            dur: (len / bytes_per_frame) as f64 / sample_rate as f64,
            offset: pos,
            len,
            key: true,
        });
        pos += len;
        index += 1;
    }
    let track = Track {
        timescale: sample_rate,
        samples,
        asc: pcm_marker(sample_rate, channels as u8, eff_bits, kind),
        codec: codec.into(),
        supported: true,
        nal_len_size: 4,
        ..Default::default()
    };
    finish_native(data, "WAV".into(), None, Some(track), false)
}

// ---------------------------------------------------------------------
// Container sniffing + Mp4File entry points (original API preserved)
// ---------------------------------------------------------------------

impl Mp4File {
    pub fn open(path: &str) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("Could not open media file: {e}"))?;
        Self::parse(data)
    }

    /// Demux by container magic: MP4/MOV, Matroska/WebM, AVI, WAV.
    /// Other known formats get a specific honest error.
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 16 {
            return Err("Media file too small".into());
        }
        // EBML (Matroska/WebM)
        if data[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
            return parse_matroska(data);
        }
        // RIFF (AVI/WAV)
        if &data[..4] == b"RIFF" {
            return match &data[8..12] {
                b"AVI " => parse_avi(data),
                b"WAVE" => parse_wav(data),
                other => Err(format!(
                    "RIFF form type '{}' is not AVI or WAV. {}",
                    String::from_utf8_lossy(other),
                    unsupported_hint()
                )),
            };
        }
        // ISO-BMFF: box type at offset 4
        if matches!(
            &data[4..8],
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"styp" | b"sidx"
        ) {
            return parse_mp4(data);
        }
        if &data[..3] == b"ID3" || (data[0] == 0xFF && data[1] & 0xE0 == 0xE0) {
            return Err(format!("This is an MP3 audio file. {}", unsupported_hint()));
        }
        if &data[..4] == b"fLaC" {
            return Err(format!("This is a FLAC audio file. {}", unsupported_hint()));
        }
        if &data[..4] == b"OggS" {
            return Err(format!(
                "This is an Ogg (Vorbis/Opus) file. {}",
                unsupported_hint()
            ));
        }
        if &data[..4] == b"\x1a\x45\xdf\xa3" {
            return parse_matroska(data);
        }
        // ASF/WMV GUID
        if data[..4] == [0x30, 0x26, 0xB2, 0x75] {
            return Err(format!("This is a WMV/ASF file. {}", unsupported_hint()));
        }
        // MPEG program/transport stream
        if data[..4] == [0x00, 0x00, 0x01, 0xBA] || data[0] == 0x47 {
            return Err(format!(
                "This looks like an MPEG program/transport stream. {}",
                unsupported_hint()
            ));
        }
        Err(format!(
            "Unrecognized media container (starts with {:02x?}). Supported natively: \
             MP4/MOV, MKV/WebM, AVI, WAV with H.264+AAC/PCM. {}",
            &data[..4],
            unsupported_hint()
        ))
    }

    pub fn sample_bytes<'a>(&'a self, s: &Sample) -> &'a [u8] {
        let end = (s.offset + s.len).min(self.data.len());
        if s.offset >= end {
            &[]
        } else {
            &self.data[s.offset..end]
        }
    }
}

// ---------------------------------------------------------------------
// Decoders (original API preserved)
// ---------------------------------------------------------------------

/// Stateful H.264 decoder producing RGBA frames from AVCC samples.
pub struct VideoDecoder {
    dec: Decoder,
    sps: Vec<u8>,
    pps: Vec<u8>,
    nal_len_size: usize,
    /// 1.0.54: reused Annex-B conversion buffer (was a fresh
    /// allocation per sample).
    annexb: Vec<u8>,
    /// 1.0.54: recycled RGBA buffer from a superseded/published
    /// frame (was alloc + zero of the full frame per picture).
    spare_rgba: Option<Vec<u8>>,
}
impl VideoDecoder {
    pub fn new(track: &Track) -> Result<Self, String> {
        Ok(Self {
            dec: Decoder::new().map_err(|e| format!("H.264 decoder init failed: {e}"))?,
            sps: track.sps.clone(),
            pps: track.pps.clone(),
            nal_len_size: track.nal_len_size.max(1),
            annexb: Vec::new(),
            spare_rgba: None,
        })
    }
    pub fn reset(&mut self) {
        if let Ok(d) = Decoder::new() {
            self.dec = d;
        }
    }
    /// Hand back a frame buffer nobody references anymore so the
    /// next decoded picture reuses the allocation.
    pub fn recycle_rgba(&mut self, buf: Vec<u8>) {
        if self.spare_rgba.is_none() {
            self.spare_rgba = Some(buf);
        }
    }
    /// Decode one AVCC sample; returns frame when a picture is ready.
    pub fn decode_avcc(&mut self, sample: &[u8], key: bool) -> Option<Frame> {
        let mut annexb = std::mem::take(&mut self.annexb);
        annexb.clear();
        annexb.reserve(sample.len() + self.sps.len() + self.pps.len() + 16);
        if key {
            annexb.extend_from_slice(&[0, 0, 0, 1]);
            annexb.extend_from_slice(&self.sps);
            annexb.extend_from_slice(&[0, 0, 0, 1]);
            annexb.extend_from_slice(&self.pps);
        }
        let mut p = 0usize;
        while p + self.nal_len_size <= sample.len() {
            let mut len = 0usize;
            for i in 0..self.nal_len_size {
                len = (len << 8) | sample[p + i] as usize;
            }
            p += self.nal_len_size;
            if len == 0 || p + len > sample.len() {
                break;
            }
            annexb.extend_from_slice(&[0, 0, 0, 1]);
            annexb.extend_from_slice(&sample[p..p + len]);
            p += len;
        }
        let out = self.decode_annexb(&annexb);
        annexb.clear();
        self.annexb = annexb;
        out
    }
    pub fn decode_annexb(&mut self, annexb: &[u8]) -> Option<Frame> {
        match self.dec.decode(annexb) {
            Ok(Some(yuv)) => {
                let (w, h) = yuv.dimensions();
                if w == 0 || h == 0 {
                    return None;
                }
                // Reuse the recycled buffer when available;
                // write_rgba8 overwrites every byte, so no
                // zeroing pass is needed beyond the resize.
                let mut rgba = self.spare_rgba.take().unwrap_or_default();
                rgba.resize(yuv.rgba8_len(), 0);
                yuv.write_rgba8(&mut rgba);
                Some(Frame {
                    width: w as u32,
                    height: h as u32,
                    rgba,
                })
            }
            _ => None,
        }
    }
}

enum AudioInner {
    Aac(AacLcAccessUnitDecoder),
    Pcm {
        rate: u32,
        channels: usize,
        bits: u8,
        kind: u8, // 0 int, 1 float, 2 A-law, 3 µ-law
    },
    None,
}

/// Audio decoder producing 48 kHz stereo f32 (resampled if needed).
/// Handles AAC-LC access units and raw PCM/float/G.711 chunks
/// (selected by the `asc` bytes: a real AudioSpecificConfig, or the
/// internal PCM marker from WAV/AVI/MKV-PCM tracks).
pub struct AudioDecoder {
    inner: AudioInner,
    sample_rate: u32,
    channels: usize,
}
impl AudioDecoder {
    pub fn new(asc: &[u8]) -> Self {
        if asc.len() == 13 && &asc[..6] == b"ADPCM1" {
            let rate = le32(&asc[6..]);
            let channels = (asc[10] as usize).max(1);
            return Self {
                inner: AudioInner::Pcm {
                    rate,
                    channels,
                    bits: asc[11],
                    kind: asc[12],
                },
                sample_rate: rate,
                channels,
            };
        }
        let dec = if asc.is_empty() {
            None
        } else {
            AacLcAccessUnitDecoder::from_audio_specific_config(asc).ok()
        };
        let (sample_rate, channels) = match &dec {
            Some(d) => {
                let info = d.frame_info();
                (info.sample_rate, info.channels.max(1))
            }
            None => (48000, 2),
        };
        Self {
            inner: match dec {
                Some(d) => AudioInner::Aac(d),
                None => AudioInner::None,
            },
            sample_rate,
            channels,
        }
    }
    pub fn set_asc(&mut self, asc: &[u8]) {
        *self = Self::new(asc);
    }
    /// Decode one audio sample/chunk to interleaved stereo f32 at 48 kHz.
    pub fn decode(&mut self, au: &[u8], volume: f32) -> Vec<f32> {
        match &mut self.inner {
            AudioInner::None => Vec::new(),
            AudioInner::Pcm {
                rate,
                channels,
                bits,
                kind,
            } => {
                let (rate, channels, bits, kind) = (*rate, *channels, *bits, *kind);
                decode_pcm(au, rate, channels, bits, kind, volume)
            }
            AudioInner::Aac(dec) => {
                let Ok(planar) = dec.decode_access_unit(au) else {
                    return Vec::new();
                };
                let frames = planar.frames();
                let chans = planar.channels();
                if frames == 0 || chans.is_empty() {
                    return Vec::new();
                }
                let mut stereo = Vec::with_capacity(frames * 2);
                for i in 0..frames {
                    let l = chans[0].get(i).copied().unwrap_or(0.0);
                    let r = if self.channels > 1 && chans.len() > 1 {
                        chans[1].get(i).copied().unwrap_or(l)
                    } else {
                        l
                    };
                    stereo.push(l * volume);
                    stereo.push(r * volume);
                }
                if self.sample_rate != 48000 && self.sample_rate > 0 {
                    crate::audio::resample_stereo(&stereo, self.sample_rate, 48000)
                } else {
                    stereo
                }
            }
        }
    }
}

fn g711_decode(byte: u8, a_law: bool) -> f32 {
    let b = if a_law { byte ^ 0x55 } else { !byte };
    let sign = if b & 0x80 != 0 { 1.0 } else { -1.0 };
    let exp = ((b >> 4) & 0x07) as i32;
    let mant = (b & 0x0f) as i32;
    let value = if a_law {
        if exp == 0 {
            (mant << 4) + 8
        } else {
            ((mant << 4) + 0x108) << (exp - 1)
        }
    } else if exp == 0 {
        (mant << 3) + 0x84
    } else {
        ((mant << 3) + 0x84) << exp
    };
    sign * value as f32 / 32768.0
}

fn decode_pcm(
    data: &[u8],
    rate: u32,
    channels: usize,
    bits: u8,
    kind: u8,
    volume: f32,
) -> Vec<f32> {
    let bytes_per = match kind {
        1 => 4,
        2 | 3 => 1,
        _ => (bits as usize / 8).max(1),
    };
    let frame_bytes = bytes_per * channels;
    if frame_bytes == 0 {
        return Vec::new();
    }
    let frames = data.len() / frame_bytes;
    let sample_at = |frame: usize, ch: usize| -> f32 {
        let off = frame * frame_bytes + ch.min(channels - 1) * bytes_per;
        let b = &data[off..off + bytes_per];
        match kind {
            1 => f32::from_le_bytes(b.try_into().unwrap()),
            2 => g711_decode(b[0], true),
            3 => g711_decode(b[0], false),
            _ => match bits {
                8 => (b[0] as f32 - 128.0) / 128.0,
                16 => i16::from_le_bytes(b.try_into().unwrap()) as f32 / 32768.0,
                24 => {
                    let v = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i32) << 16);
                    let v = if v & 0x80_0000 != 0 {
                        v - 0x100_0000
                    } else {
                        v
                    };
                    v as f32 / 8_388_608.0
                }
                32 => i32::from_le_bytes(b.try_into().unwrap()) as f32 / 2_147_483_648.0,
                _ => 0.0,
            },
        }
    };
    let mut stereo = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let l = sample_at(i, 0);
        let r = if channels > 1 { sample_at(i, 1) } else { l };
        stereo.push(l * volume);
        stereo.push(r * volume);
    }
    if rate != 48000 && rate > 0 {
        crate::audio::resample_stereo(&stereo, rate, 48000)
    } else {
        stereo
    }
}

// ---------------------------------------------------------------------
// Unified player API (native Rust + Windows Media Foundation)
// ---------------------------------------------------------------------

#[derive(Clone, Debug)]
#[allow(dead_code)] // hooked into capture.rs run_media by parent
pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    /// Container, e.g. "MP4/MOV", "Matroska (MKV)", "WebM", "AVI".
    pub format: String,
    pub video_codec: String,
    pub audio_codec: String,
    /// "native" or "media-foundation".
    pub backend: String,
    /// Video uses B-frames (native decoder outputs reference
    /// frames only; Media Foundation handles them fully).
    pub has_b_frames: bool,
}

/// One media file ready to play. The caller owns the clock
/// (play/pause/loop in capture.rs): call `seek` on seek/loop and
/// `advance(position, volume)` each tick; publish the returned frame
/// (if any) and push the returned 48 kHz stereo PCM into the mixer.
#[allow(dead_code)] // hooked into capture.rs run_media by parent
pub struct MediaPlayer {
    info: MediaInfo,
    inner: PlayerInner,
}

#[allow(dead_code)] // hooked via MediaPlayer
enum PlayerInner {
    Native(Box<NativePlayer>),
    #[cfg(windows)]
    Mf(Box<mf::MfPlayer>),
}

#[allow(dead_code)] // hooked via MediaPlayer
struct NativePlayer {
    file: Mp4File,
    vdec: Option<VideoDecoder>,
    adec: AudioDecoder,
    v_idx: usize,
    a_idx: usize,
    last_position: f64,
}

impl NativePlayer {
    fn new(file: Mp4File) -> Self {
        let vdec = file.video.as_ref().and_then(|t| VideoDecoder::new(t).ok());
        let adec = AudioDecoder::new(file.audio.as_ref().map(|t| t.asc.as_slice()).unwrap_or(&[]));
        Self {
            file,
            vdec,
            adec,
            v_idx: 0,
            a_idx: 0,
            last_position: 0.0,
        }
    }

    fn seek(&mut self, target: f64) -> Option<Frame> {
        self.last_position = target;
        let mut shown = None;
        if let (Some(track), Some(dec)) = (&self.file.video, self.vdec.as_mut()) {
            dec.reset();
            let mut start = 0usize;
            for (i, s) in track.samples.iter().enumerate() {
                if s.key && s.pts <= target {
                    start = i;
                }
                if s.pts > target {
                    break;
                }
            }
            let mut i = start;
            while i < track.samples.len() && track.samples[i].pts <= target {
                let s = &track.samples[i];
                if let Some(f) = dec.decode_avcc(self.file.sample_bytes(s), s.key) {
                    // Seek decodes every frame up to the target;
                    // recycle each superseded picture's buffer
                    // into the next decode instead of freeing it.
                    if let Some(mut old) = shown.replace(f) {
                        dec.recycle_rgba(std::mem::take(&mut old.rgba));
                    }
                }
                i += 1;
            }
            self.v_idx = i;
        }
        self.a_idx = self
            .file
            .audio
            .as_ref()
            .map(|t| {
                t.samples
                    .iter()
                    .position(|s| s.pts > target)
                    .unwrap_or(t.samples.len())
            })
            .unwrap_or(0);
        self.adec = AudioDecoder::new(
            self.file
                .audio
                .as_ref()
                .map(|t| t.asc.as_slice())
                .unwrap_or(&[]),
        );
        shown
    }

    fn advance(&mut self, position: f64, volume: f32) -> (Option<Frame>, Vec<f32>) {
        if position + 0.5 < self.last_position {
            // Clock jumped backwards without an explicit seek (loop).
            let frame = self.seek(position);
            return (frame, Vec::new());
        }
        self.last_position = position;
        let mut shown = None;
        if let (Some(track), Some(dec)) = (&self.file.video, self.vdec.as_mut()) {
            while self.v_idx < track.samples.len() && track.samples[self.v_idx].pts <= position {
                let s = &track.samples[self.v_idx];
                if let Some(f) = dec.decode_avcc(self.file.sample_bytes(s), s.key) {
                    if let Some(mut old) = shown.replace(f) {
                        dec.recycle_rgba(std::mem::take(&mut old.rgba));
                    }
                }
                self.v_idx += 1;
            }
        }
        let mut pcm = Vec::new();
        if let Some(track) = &self.file.audio {
            while self.a_idx < track.samples.len() && track.samples[self.a_idx].pts <= position {
                let s = &track.samples[self.a_idx];
                pcm.extend(self.adec.decode(self.file.sample_bytes(s), volume));
                self.a_idx += 1;
            }
        }
        (shown, pcm)
    }
}

impl MediaPlayer {
    /// Open a media file. Native Rust decoding is preferred; on
    /// Windows, files it cannot decode (or whose audio it cannot
    /// decode) fall back to Media Foundation / system codecs.
    pub fn open(path: &str) -> Result<Self, String> {
        if path.trim().is_empty() {
            return Err("Choose a media file in Properties.".into());
        }
        match Mp4File::open(path) {
            Ok(file) => {
                let native_info = MediaInfo {
                    duration: file.duration,
                    width: file.video.as_ref().map(|v| v.width).unwrap_or(0),
                    height: file.video.as_ref().map(|v| v.height).unwrap_or(0),
                    has_video: file.video.is_some(),
                    has_audio: file.audio.is_some(),
                    format: file.format.clone(),
                    video_codec: file.video_codec.clone(),
                    audio_codec: file.audio_codec.clone(),
                    backend: "native".into(),
                    has_b_frames: file.video_has_b_frames,
                };
                #[cfg(windows)]
                {
                    if !file.audio_supported || file.video_has_b_frames {
                        // Native playback would be silent (unsupported
                        // audio) or reference-frame-rate (B-frames the
                        // OpenH264 decoder does not output); prefer
                        // Media Foundation, keep native as fallback.
                        if let Ok(player) = Self::open_mf(path) {
                            return Ok(player);
                        }
                    }
                }
                Ok(Self {
                    info: native_info,
                    inner: PlayerInner::Native(Box::new(NativePlayer::new(file))),
                })
            }
            Err(native_err) => {
                #[cfg(windows)]
                {
                    match Self::open_mf(path) {
                        Ok(player) => Ok(player),
                        Err(mf_err) => Err(format!(
                            "{native_err} Media Foundation also could not open it: {mf_err}"
                        )),
                    }
                }
                #[cfg(not(windows))]
                {
                    Err(native_err)
                }
            }
        }
    }

    #[cfg(windows)]
    fn open_mf(path: &str) -> Result<Self, String> {
        let player = mf::MfPlayer::open(path)?;
        let info = player.info.clone();
        Ok(Self {
            info,
            inner: PlayerInner::Mf(Box::new(player)),
        })
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// Seek to `position` seconds; returns the frame at that point
    /// (so a paused preview updates immediately).
    pub fn seek(&mut self, position: f64) -> Option<Frame> {
        let target = position.clamp(0.0, self.info.duration.max(0.0));
        match &mut self.inner {
            PlayerInner::Native(p) => p.seek(target),
            #[cfg(windows)]
            PlayerInner::Mf(p) => p.seek(target),
        }
    }

    /// Decode everything due at `position` seconds: latest video
    /// frame (if a new one became due) + 48 kHz stereo PCM to mix.
    pub fn advance(&mut self, position: f64, volume: f32) -> (Option<Frame>, Vec<f32>) {
        match &mut self.inner {
            PlayerInner::Native(p) => p.advance(position, volume),
            #[cfg(windows)]
            PlayerInner::Mf(p) => p.advance(position, volume),
        }
    }

    /// Hand back a previously returned frame whose buffer nobody
    /// references anymore (capture.rs reclaims the replaced
    /// published frame when its Arc is unique). The next decoded
    /// picture reuses the allocation instead of alloc+zero.
    pub fn recycle_frame(&mut self, mut frame: Frame) {
        match &mut self.inner {
            PlayerInner::Native(p) => {
                if let Some(dec) = p.vdec.as_mut() {
                    dec.recycle_rgba(std::mem::take(&mut frame.rgba));
                }
            }
            #[cfg(windows)]
            PlayerInner::Mf(p) => p.recycle_frame(frame),
        }
    }
}

// ---------------------------------------------------------------------
// Windows Media Foundation backend: IMFSourceReader decoding via
// system codecs (MP4/MOV/MKV/WebM/AVI/WMV/MP3/... as installed).
// Video is converted to RGB32, audio to 48 kHz stereo PCM16 by MF.
// ---------------------------------------------------------------------

#[cfg(windows)]
mod mf {
    use super::{Frame, MediaInfo};
    use std::ffi::c_void;
    use windows::core::{Interface, GUID, HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    const FIRST_AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
    const MEDIA_SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

    /// PROPVARIANT layout (24 bytes on x64). The typed
    /// SetCurrentPosition/GetPresentationAttribute bindings need the
    /// `Win32_System_Com_StructuredStorage` + `Win32_System_Variant`
    /// windows-crate features, which are not enabled in Cargo.toml,
    /// so those two calls go through the vtable directly (indices
    /// verified against the generated IMFSourceReader_Vtbl).
    #[repr(C)]
    struct PropVariant {
        vt: u16,
        _reserved: [u16; 3],
        value: u64,
        _pad: u64,
    }
    const VT_I8: u16 = 20;
    const VT_UI8: u16 = 21;

    fn vtable_fn<T>(reader: &IMFSourceReader, index: usize) -> T {
        unsafe {
            let vtbl = *(reader.as_raw() as *const *const usize);
            std::mem::transmute_copy(&*vtbl.add(index))
        }
    }

    fn set_current_position(reader: &IMFSourceReader, seconds: f64) -> Result<(), String> {
        type Fn =
            unsafe extern "system" fn(*mut c_void, *const GUID, *const PropVariant) -> HRESULT;
        let f: Fn = vtable_fn(reader, 8); // SetCurrentPosition
        let var = PropVariant {
            vt: VT_I8,
            _reserved: [0; 3],
            value: (seconds * 10_000_000.0) as i64 as u64,
            _pad: 0,
        };
        unsafe { f(reader.as_raw(), std::ptr::null(), &var) }
            .ok()
            .map_err(|e| format!("Media Foundation seek failed: {e}"))
    }

    fn presentation_duration(reader: &IMFSourceReader) -> Option<f64> {
        type Fn =
            unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut PropVariant) -> HRESULT;
        let f: Fn = vtable_fn(reader, 12); // GetPresentationAttribute
        let mut var = PropVariant {
            vt: 0,
            _reserved: [0; 3],
            value: 0,
            _pad: 0,
        };
        let hr = unsafe { f(reader.as_raw(), MEDIA_SOURCE, &MF_PD_DURATION, &mut var) };
        if hr.is_ok() && var.vt == VT_UI8 {
            Some(var.value as f64 / 10_000_000.0)
        } else {
            None
        }
    }

    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    fn codec_name(subtype: &GUID, video: bool) -> String {
        let known: &[(&GUID, &str)] = if video {
            &[
                (&MFVideoFormat_H264, "H.264"),
                (&MFVideoFormat_HEVC, "HEVC (H.265)"),
                (&MFVideoFormat_VP90, "VP9"),
                (&MFVideoFormat_AV1, "AV1"),
                (&MFVideoFormat_MP4V, "MPEG-4 Part 2"),
                (&MFVideoFormat_MJPG, "MJPEG"),
                (&MFVideoFormat_WMV3, "WMV3"),
                (&MFVideoFormat_RGB32, "RGB32"),
            ]
        } else {
            &[
                (&MFAudioFormat_AAC, "AAC"),
                (&MFAudioFormat_MP3, "MP3"),
                (&MFAudioFormat_Dolby_AC3, "AC-3"),
                (&MFAudioFormat_Opus, "Opus"),
                (&MFAudioFormat_PCM, "PCM"),
                (&MFAudioFormat_Float, "PCM float"),
            ]
        };
        for (g, name) in known {
            if guid_eq(subtype, g) {
                return name.to_string();
            }
        }
        // Many MF subtypes embed a FourCC in data1.
        let fourcc = subtype.data1.to_le_bytes();
        if fourcc.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
            return String::from_utf8_lossy(&fourcc).trim().to_string();
        }
        format!("codec {:08x}", subtype.data1)
    }

    pub struct MfPlayer {
        reader: IMFSourceReader,
        pub info: MediaInfo,
        width: u32,
        height: u32,
        stride: i32,
        has_video: bool,
        has_audio: bool,
        video_eos: bool,
        audio_eos: bool,
        pending_frame: Option<(f64, Frame)>,
        pending_audio: Option<(f64, Vec<f32>)>,
        /// 1.0.54: recycled RGBA buffer (was alloc+zero per frame).
        spare_rgba: Option<Vec<u8>>,
        last_position: f64,
        com_initialized: bool,
    }

    // The reader is only ever used from the media source thread that
    // owns this player; COM was initialized MTA on that thread.
    unsafe impl Send for MfPlayer {}

    impl Drop for MfPlayer {
        fn drop(&mut self) {
            // Release the reader before MFShutdown/CoUninitialize:
            // swap in a leaked clone is not possible, so drop order
            // is: fields drop after this body. MFShutdown is
            // refcounted and tolerant of live objects; the reader's
            // own Release happens right after.
            unsafe {
                let _ = MFShutdown();
                if self.com_initialized {
                    CoUninitialize();
                }
            }
        }
    }

    impl MfPlayer {
        pub fn open(path: &str) -> Result<Self, String> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                // S_OK / S_FALSE both need CoUninitialize;
                // RPC_E_CHANGED_MODE (0x80010106) means the thread is
                // already STA — MF still works, just don't uninit.
                let com_initialized = hr.is_ok();
                if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
                    return Err(format!("COM initialization failed: {hr:?}"));
                }
                if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                    if com_initialized {
                        CoUninitialize();
                    }
                    return Err(format!("Media Foundation startup failed: {e}"));
                }
                match Self::open_inner(path, com_initialized) {
                    Ok(p) => Ok(p),
                    Err(e) => {
                        let _ = MFShutdown();
                        if com_initialized {
                            CoUninitialize();
                        }
                        Err(e)
                    }
                }
            }
        }

        unsafe fn open_inner(path: &str, com_initialized: bool) -> Result<Self, String> {
            // Enable the video processor so any codec can convert to RGB32.
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)
                .map_err(|e| format!("Media Foundation attributes failed: {e}"))?;
            let attrs = attrs.ok_or("Media Foundation attributes missing")?;
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);

            let wide = HSTRING::from(path);
            let reader =
                MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs).map_err(|e| {
                    format!(
                        "Windows could not open this file with Media Foundation \
                         (unsupported container/codec, or a missing codec extension): {e}"
                    )
                })?;

            let _ = reader.SetStreamSelection(ALL_STREAMS, false);

            // Probe first video / first audio stream.
            let mut video_codec = String::new();
            let mut audio_codec = String::new();
            let mut width = 0u32;
            let mut height = 0u32;
            let mut has_video = false;
            let mut has_audio = false;

            if let Ok(native) = reader.GetNativeMediaType(FIRST_VIDEO, 0) {
                if let Ok(sub) = native.GetGUID(&MF_MT_SUBTYPE) {
                    video_codec = codec_name(&sub, true);
                }
                if let Ok(size) = native.GetUINT64(&MF_MT_FRAME_SIZE) {
                    width = (size >> 32) as u32;
                    height = (size & 0xffff_ffff) as u32;
                }
                has_video = true;
            }
            if let Ok(native) = reader.GetNativeMediaType(FIRST_AUDIO, 0) {
                if let Ok(sub) = native.GetGUID(&MF_MT_SUBTYPE) {
                    audio_codec = codec_name(&sub, false);
                }
                has_audio = true;
            }
            if !has_video && !has_audio {
                return Err("Media Foundation found no video or audio stream in this file.".into());
            }

            let mut stride: i32 = 0;
            if has_video {
                reader
                    .SetStreamSelection(FIRST_VIDEO, true)
                    .map_err(|e| format!("Media Foundation video stream select failed: {e}"))?;
                let out_type = MFCreateMediaType()
                    .map_err(|e| format!("Media Foundation media type failed: {e}"))?;
                out_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| format!("Media Foundation video type failed: {e}"))?;
                out_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                    .map_err(|e| format!("Media Foundation video type failed: {e}"))?;
                reader
                    .SetCurrentMediaType(FIRST_VIDEO, None, &out_type)
                    .map_err(|e| {
                        format!(
                            "Media Foundation cannot decode the {video_codec} video \
                             in this file (a codec extension may be missing): {e}"
                        )
                    })?;
                if let Ok(current) = reader.GetCurrentMediaType(FIRST_VIDEO) {
                    if let Ok(size) = current.GetUINT64(&MF_MT_FRAME_SIZE) {
                        width = (size >> 32) as u32;
                        height = (size & 0xffff_ffff) as u32;
                    }
                    if let Ok(s) = current.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
                        stride = s as i32;
                    }
                }
                if stride == 0 {
                    stride = width as i32 * 4;
                }
            }
            if has_audio {
                reader
                    .SetStreamSelection(FIRST_AUDIO, true)
                    .map_err(|e| format!("Media Foundation audio stream select failed: {e}"))?;
                let out_type = MFCreateMediaType()
                    .map_err(|e| format!("Media Foundation media type failed: {e}"))?;
                out_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                    .map_err(|e| format!("Media Foundation audio type failed: {e}"))?;
                out_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                    .map_err(|e| format!("Media Foundation audio type failed: {e}"))?;
                let _ = out_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000);
                let _ = out_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2);
                let _ = out_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                reader
                    .SetCurrentMediaType(FIRST_AUDIO, None, &out_type)
                    .map_err(|e| {
                        format!(
                            "Media Foundation cannot decode the {audio_codec} audio \
                             in this file (a codec extension may be missing): {e}"
                        )
                    })?;
            }

            let duration = presentation_duration(&reader).unwrap_or(0.0);
            let format = std::path::Path::new(path)
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "Media".into());
            let info = MediaInfo {
                duration,
                width,
                height,
                has_video,
                has_audio,
                format,
                video_codec,
                audio_codec,
                backend: "media-foundation".into(),
                has_b_frames: false,
            };
            Ok(Self {
                reader,
                info,
                width,
                height,
                stride,
                has_video,
                has_audio,
                video_eos: false,
                audio_eos: false,
                pending_frame: None,
                pending_audio: None,
                spare_rgba: None,
                last_position: 0.0,
                com_initialized,
            })
        }

        pub fn seek(&mut self, target: f64) -> Option<Frame> {
            if let Some((_, old)) = self.pending_frame.take() {
                self.recycle_frame(old);
            }
            self.pending_audio = None;
            self.video_eos = false;
            self.audio_eos = false;
            self.last_position = target;
            if set_current_position(&self.reader, target).is_err() {
                return None;
            }
            // Read forward to the first frame at/after the target so a
            // paused preview updates; discard audio before the target.
            let (frame, _pcm) = self.advance(target, 0.0);
            if frame.is_some() {
                return frame;
            }
            // No frame exactly due (e.g. sparse keyframes): pull one
            // more video sample regardless of timestamp.
            if self.has_video && !self.video_eos {
                if let Some((_, f)) = self.read_video_sample() {
                    return Some(f);
                }
            }
            None
        }

        pub fn advance(&mut self, position: f64, volume: f32) -> (Option<Frame>, Vec<f32>) {
            if position + 0.5 < self.last_position {
                let frame = self.seek(position);
                return (frame, Vec::new());
            }
            self.last_position = position;
            let mut shown = None;
            if self.has_video {
                loop {
                    if let Some((ts, _)) = &self.pending_frame {
                        if *ts <= position {
                            if let Some((_, f)) = self.pending_frame.take() {
                                if let Some(old) = shown.replace(f) {
                                    self.recycle_frame(old);
                                }
                            }
                            continue;
                        }
                        break;
                    }
                    if self.video_eos {
                        break;
                    }
                    match self.read_video_sample() {
                        Some((ts, frame)) => {
                            if ts <= position {
                                if let Some(old) = shown.replace(frame) {
                                    self.recycle_frame(old);
                                }
                            } else {
                                self.pending_frame = Some((ts, frame));
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
            let mut pcm = Vec::new();
            if self.has_audio {
                loop {
                    if let Some((ts, _)) = &self.pending_audio {
                        if *ts <= position {
                            if let Some((_, chunk)) = self.pending_audio.take() {
                                pcm.extend(chunk.iter().map(|s| s * volume));
                            }
                            continue;
                        }
                        break;
                    }
                    if self.audio_eos {
                        break;
                    }
                    match self.read_audio_sample() {
                        Some((ts, chunk)) => {
                            if ts <= position {
                                pcm.extend(chunk.iter().map(|s| s * volume));
                            } else {
                                self.pending_audio = Some((ts, chunk));
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
            (shown, pcm)
        }

        /// Read one video sample -> (timestamp secs, RGBA frame).
        fn read_video_sample(&mut self) -> Option<(f64, Frame)> {
            loop {
                let mut flags: u32 = 0;
                let mut timestamp: i64 = 0;
                let mut sample: Option<IMFSample> = None;
                let result = unsafe {
                    self.reader.ReadSample(
                        FIRST_VIDEO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                };
                if result.is_err() {
                    self.video_eos = true;
                    return None;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.video_eos = true;
                }
                let Some(sample) = sample else {
                    if self.video_eos {
                        return None;
                    }
                    continue; // stream tick / type change: read again
                };
                let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len: u32 = 0;
                unsafe {
                    buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;
                }
                let frame = self.rgb32_to_rgba(ptr, len as usize);
                unsafe {
                    let _ = buffer.Unlock();
                }
                return frame.map(|f| (timestamp as f64 / 10_000_000.0, f));
            }
        }

        pub fn recycle_frame(&mut self, mut frame: Frame) {
            if self.spare_rgba.is_none() {
                self.spare_rgba = Some(std::mem::take(&mut frame.rgba));
            }
        }

        fn rgb32_to_rgba(&mut self, ptr: *const u8, len: usize) -> Option<Frame> {
            let (w, h) = (self.width as usize, self.height as usize);
            if w == 0 || h == 0 || ptr.is_null() {
                return None;
            }
            let stride = self.stride;
            let row_bytes = stride.unsigned_abs() as usize;
            if row_bytes < w * 4 || len < row_bytes * (h - 1) + w * 4 {
                return None;
            }
            // Every byte is written below; reuse the recycled
            // buffer instead of alloc+zero per frame.
            let mut rgba = self.spare_rgba.take().unwrap_or_default();
            rgba.resize(w * h * 4, 0);
            for y in 0..h {
                // Negative stride = bottom-up image.
                let src_y = if stride < 0 { h - 1 - y } else { y };
                let row = unsafe { std::slice::from_raw_parts(ptr.add(src_y * row_bytes), w * 4) };
                let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    // RGB32 in memory is BGRA; alpha is undefined.
                    dst[x * 4] = row[x * 4 + 2];
                    dst[x * 4 + 1] = row[x * 4 + 1];
                    dst[x * 4 + 2] = row[x * 4];
                    dst[x * 4 + 3] = 255;
                }
            }
            Some(Frame {
                width: self.width,
                height: self.height,
                rgba,
            })
        }

        /// Read one audio sample -> (timestamp secs, stereo f32 @48k,
        /// volume not yet applied so pending chunks stay reusable).
        fn read_audio_sample(&mut self) -> Option<(f64, Vec<f32>)> {
            loop {
                let mut flags: u32 = 0;
                let mut timestamp: i64 = 0;
                let mut sample: Option<IMFSample> = None;
                let result = unsafe {
                    self.reader.ReadSample(
                        FIRST_AUDIO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                };
                if result.is_err() {
                    self.audio_eos = true;
                    return None;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.audio_eos = true;
                }
                let Some(sample) = sample else {
                    if self.audio_eos {
                        return None;
                    }
                    continue;
                };
                let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len: u32 = 0;
                unsafe {
                    buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;
                }
                let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
                let pcm: Vec<f32> = bytes
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                    .collect();
                unsafe {
                    let _ = buffer.Unlock();
                }
                return Some((timestamp as f64 / 10_000_000.0, pcm));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esds_asc_parse() {
        // version/flags + 0x03 + 0x04 + 0x05(asc 0x1190 = AAC LC 48k stereo)
        let esds = [
            0, 0, 0, 0, // version/flags
            0x03, 22, 0, 1, 0, // ES desc len 22, id 1, flags 0
            0x04, 15, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // dec config 13 bytes
            0x05, 2, 0x11, 0x90,
        ];
        let (asc, ot) = parse_esds(&esds).unwrap();
        assert_eq!(asc, vec![0x11, 0x90]);
        assert_eq!(ot, Some(0x40));
    }

    #[test]
    fn make_asc_48k_stereo() {
        assert_eq!(make_asc(48000, 2), vec![0x11, 0x90]);
        assert_eq!(make_asc(44100, 2), vec![0x12, 0x10]);
        assert_eq!(make_asc(48000, 1), vec![0x11, 0x88]);
    }

    #[test]
    fn pcm_marker_decode() {
        // 48 kHz stereo s16: L=+0.5, R=-0.5 alternating
        let mut data = Vec::new();
        for _ in 0..480 {
            data.extend_from_slice(&16384i16.to_le_bytes());
            data.extend_from_slice(&(-16384i16).to_le_bytes());
        }
        let mut dec = AudioDecoder::new(&pcm_marker(48000, 2, 16, 0));
        let out = dec.decode(&data, 1.0);
        assert_eq!(out.len(), 960);
        assert!((out[0] - 0.5).abs() < 0.001 && (out[1] + 0.5).abs() < 0.001);
        // mono 8-bit unsigned, resampled 8k -> 48k
        let mut dec = AudioDecoder::new(&pcm_marker(8000, 1, 8, 0));
        let out = dec.decode(&[255u8; 80], 1.0);
        assert!(out.len() >= 900, "resampled len {}", out.len());
        assert!(out.iter().all(|s| *s > 0.9));
    }

    #[test]
    fn wav_synthetic_parse_and_decode() {
        // Minimal WAV: PCM16 stereo 48k, 0.1 s of full-scale square.
        let frames = 4800usize;
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes()); // patched below
        data.extend_from_slice(b"WAVE");
        data.extend_from_slice(b"fmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes()); // PCM
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&48000u32.to_le_bytes());
        data.extend_from_slice(&(48000u32 * 4).to_le_bytes());
        data.extend_from_slice(&4u16.to_le_bytes());
        data.extend_from_slice(&16u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&((frames * 4) as u32).to_le_bytes());
        for i in 0..frames {
            let v: i16 = if i % 2 == 0 { 30000 } else { -30000 };
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        let riff_size = (data.len() - 8) as u32;
        data[4..8].copy_from_slice(&riff_size.to_le_bytes());
        let file = Mp4File::parse(data).unwrap();
        assert_eq!(file.format, "WAV");
        assert!(file.video.is_none());
        assert!((file.duration - 0.1).abs() < 0.01, "dur {}", file.duration);
        let track = file.audio.as_ref().unwrap();
        let mut dec = AudioDecoder::new(&track.asc);
        let pcm = dec.decode(file.sample_bytes(&track.samples[0]), 1.0);
        assert!(!pcm.is_empty());
        assert!(pcm.iter().any(|s| s.abs() > 0.9));
    }

    #[test]
    fn sniff_honest_errors() {
        let mut mp3 = b"ID3".to_vec();
        mp3.extend_from_slice(&[0u8; 64]);
        assert!(Mp4File::parse(mp3).err().unwrap().contains("MP3"));
        let mut flac = b"fLaC".to_vec();
        flac.extend_from_slice(&[0u8; 64]);
        assert!(Mp4File::parse(flac).err().unwrap().contains("FLAC"));
        let mut ogg = b"OggS".to_vec();
        ogg.extend_from_slice(&[0u8; 64]);
        assert!(Mp4File::parse(ogg).err().unwrap().contains("Ogg"));
        let junk = vec![0x42u8; 64];
        assert!(Mp4File::parse(junk).err().unwrap().contains("Unrecognized"));
    }

    #[test]
    fn ebml_vint_and_lacing() {
        // size vint: 0x84 = 4 (1 byte), 0x40 0x84 = 132? marker strip:
        // 01xxxxxx xxxxxxxx -> value 0x0084 = 132
        assert_eq!(ebml_size(&[0x84], 0, 1), Some((Some(4), 1)));
        assert_eq!(ebml_size(&[0x40, 0x84], 0, 2), Some((Some(132), 2)));
        assert_eq!(ebml_size(&[0xff], 0, 1), Some((None, 1))); // unknown
        assert_eq!(
            ebml_id(&[0x1a, 0x45, 0xdf, 0xa3], 0, 4),
            Some((0x1a45dfa3, 4))
        );
        // SimpleBlock: track 1 (0x81), timecode 40, flags key|Xiph-lacing,
        // 2 frames: sizes 3 and rest
        let mut block = vec![0x81, 0x00, 40, 0x80 | 0x02, 1, 3];
        block.extend_from_slice(&[1, 2, 3, 4, 5]);
        let (track, tc, key, frames) = mkv_block_frames(&block, 0, block.len()).unwrap();
        assert_eq!((track, tc, key), (1, 40, true));
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].1, 3);
        assert_eq!(frames[1].1, 2);
    }

    /// Decode real ffmpeg-generated files through MediaPlayer.
    /// Run: ADISTUDIO_TEST_MEDIA_DIR=/tmp/... cargo test -- --ignored media_files
    #[test]
    #[ignore]
    fn media_files_decode() {
        let dir = std::env::var("ADISTUDIO_TEST_MEDIA_DIR")
            .expect("set ADISTUDIO_TEST_MEDIA_DIR to ffmpeg test files");
        // (file, expect_video_frames, expect_audio) — native backend
        // expectations; on Windows MF may also open the "error" set.
        let good: &[(&str, bool, bool)] = &[
            ("h264_aac.mp4", true, true),
            ("h264_nobf.mp4", true, true),
            ("h264_aac.mov", true, true),
            ("h264_aac.mkv", true, true),
            ("h264_aac.avi", true, true),
            ("audio.wav", false, true),
            ("audio.m4a", false, true),
        ];
        for (name, want_video, want_audio) in good {
            let path = format!("{dir}/{name}");
            if let Ok(f) = Mp4File::open(&path) {
                if let Some(v) = &f.video {
                    eprintln!(
                        "{name}: native samples={} keys={} b_frames={} pts0..4={:?}",
                        v.samples.len(),
                        v.samples.iter().filter(|s| s.key).count(),
                        v.has_b_frames,
                        v.samples.iter().take(4).map(|s| s.pts).collect::<Vec<_>>()
                    );
                }
            }
            let mut player =
                MediaPlayer::open(&path).unwrap_or_else(|e| panic!("{name} should open: {e}"));
            let info = player.info().clone();
            eprintln!(
                "{name}: format={} video={} audio={} {}x{} dur={:.2} backend={}",
                info.format,
                info.video_codec,
                info.audio_codec,
                info.width,
                info.height,
                info.duration,
                info.backend
            );
            assert!(info.duration > 1.0, "{name} duration {}", info.duration);
            // Play through at 30 fps steps.
            let mut frames = 0;
            let mut nonblank = false;
            let mut audio_peak = 0f32;
            let mut audio_samples = 0usize;
            let mut t = 0.0;
            while t <= info.duration {
                let (frame, pcm) = player.advance(t, 1.0);
                if let Some(f) = frame {
                    frames += 1;
                    if f.rgba.iter().step_by(4099).any(|b| *b > 16) {
                        nonblank = true;
                    }
                }
                audio_samples += pcm.len();
                audio_peak = audio_peak.max(pcm.iter().fold(0f32, |m, s| m.max(s.abs())));
                t += 1.0 / 30.0;
            }
            eprintln!(
                "{name}: frames={frames} nonblank={nonblank} audio_samples={audio_samples} peak={audio_peak:.3}"
            );
            if *want_video {
                assert!(frames >= 10 && nonblank, "{name} video frames={frames}");
            }
            if *want_audio {
                assert!(audio_samples > 48000 && audio_peak > 0.01, "{name} audio");
            }
            // Seek back and get a frame immediately.
            if *want_video {
                let f = player.seek(0.5);
                assert!(f.is_some(), "{name} seek frame");
            }
        }
        // Files the native decoder must reject with a specific error
        // (on Windows these go to Media Foundation instead).
        #[cfg(not(windows))]
        {
            let bad: &[(&str, &str)] = &[
                ("vp9_opus.webm", "VP9"),
                ("vp9_opus.mkv", "VP9"),
                ("mpeg4_mp3.avi", "MPEG-4"),
                ("audio.mp3", "MP3"),
                ("hevc_aac.mp4", "HEVC"),
            ];
            for (name, needle) in bad {
                let path = format!("{dir}/{name}");
                match MediaPlayer::open(&path) {
                    Ok(p) => panic!(
                        "{name} should not open natively (backend {})",
                        p.info().backend
                    ),
                    Err(e) => {
                        eprintln!("{name}: honest error: {e}");
                        assert!(e.contains(needle), "{name} error should name {needle}: {e}");
                    }
                }
            }
        }
    }
}
