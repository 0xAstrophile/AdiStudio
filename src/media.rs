//! Media (video file) source: own MP4 demuxer + OpenH264 decode +
//! AAC-LC decode. Supports H.264+AAC MP4/MOV (the format AdiStudio
//! itself records and most phones/cameras produce). Other codecs
//! surface an honest error instead of a fake frame.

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
}

pub struct Mp4File {
    pub data: Vec<u8>,
    pub video: Option<Track>,
    pub audio: Option<Track>,
    pub duration: f64,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().unwrap())
}
fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes(b[..2].try_into().unwrap())
}

/// Iterate (type, body_range) of boxes in data[start..end].
fn boxes(data: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 8 <= end && pos + 8 <= data.len() {
        let size32 = be32(&data[pos..]) as usize;
        let typ: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
        let (header, size) = if size32 == 1 && pos + 16 <= data.len() {
            (16, u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap()) as usize)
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

fn parse_track(data: &[u8], ts: usize, te: usize) -> Option<(bool, Track)> {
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
                if e - s >= 24 { be32(&data[s + 20..]) } else { 0 }
            } else {
                be32(&data[s + 12..])
            };
        }
    }
    if track.timescale == 0 {
        track.timescale = if is_video { 30 } else { 48000 };
    }
    let stbl = find(data, ts, te, &[b"mdia", b"minf", b"stbl"])?;
    // stsd: avc1/avcC or mp4a/esds
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stsd"]) {
        for (typ, bs, be) in boxes(data, s + 8, e) {
            if &typ == b"avc1" && be - bs >= 32 {
                track.width = be16(&data[bs + 24..]) as u32;
                track.height = be16(&data[bs + 26..]) as u32;
                if let Some((cs, ce)) = find(data, bs + 78.min(be - bs), be, &[b"avcC"]) {
                    let c = &data[cs..ce];
                    if c.len() >= 7 {
                        track.nal_len_size = (c[4] & 0x03) as usize + 1;
                        let n_sps = (c[5] & 0x1f) as usize;
                        let mut p = 6;
                        for _ in 0..n_sps {
                            if p + 2 > c.len() { break; }
                            let l = be16(&c[p..]) as usize;
                            p += 2;
                            if track.sps.is_empty() && p + l <= c.len() {
                                track.sps = c[p..p + l].to_vec();
                            }
                            p += l;
                        }
                        if p < c.len() {
                            let n_pps = c[p] as usize;
                            p += 1;
                            for _ in 0..n_pps {
                                if p + 2 > c.len() { break; }
                                let l = be16(&c[p..]) as usize;
                                p += 2;
                                if track.pps.is_empty() && p + l <= c.len() {
                                    track.pps = c[p..p + l].to_vec();
                                }
                                p += l;
                            }
                        }
                    }
                }
            }
            if &typ == b"mp4a" {
                // esds is nested after the audio sample entry fields, which
                // are not box-aligned; search for the box type directly.
                if let Some(rel) = data[bs..be].windows(4).position(|w| w == b"esds") {
                    let cs = bs + rel + 4;
                    if cs < be {
                        track.asc = parse_esds_asc(&data[cs..be]).unwrap_or_default();
                    }
                }
            }
        }
    }
    // stts
    let mut deltas: Vec<u32> = Vec::new();
    if let Some((s, e)) = find(data, stbl.0, stbl.1, &[b"stts"]) {
        if e - s >= 8 {
            let count = be32(&data[s + 4..]) as usize;
            let mut p = s + 8;
            for _ in 0..count {
                if p + 8 > e { break; }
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
                    if p + 4 > e { break; }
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
                        if p + 8 > e { break; }
                        chunk_offsets.push(u64::from_be_bytes(data[p..p + 8].try_into().unwrap()));
                        p += 8;
                    } else {
                        if p + 4 > e { break; }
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
                if p + 12 > e { break; }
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
                if p + 4 > e { break; }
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

/// Extract AudioSpecificConfig from an esds box body (descriptor walk).
fn parse_esds_asc(esds: &[u8]) -> Option<Vec<u8>> {
    // skip version/flags, then descriptors: tag, length (7-bit varint)
    let mut p = 4usize;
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
                // DecoderConfigDescriptor: 13 bytes then nested 0x05
                p += 13;
            }
            0x05 => {
                return Some(esds[p..end].to_vec());
            }
            _ => {
                p = end;
            }
        }
        if p > esds.len() {
            return None;
        }
    }
    None
}

impl Mp4File {
    pub fn open(path: &str) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("Could not open media file: {e}"))?;
        Self::parse(data)
    }
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 16 {
            return Err("Media file too small".into());
        }
        let (ms, me) = find(&data, 0, data.len(), &[b"moov"])
            .ok_or("Not an MP4/MOV file (no moov box). Media Source supports H.264+AAC MP4.")?;
        let mut video = None;
        let mut audio = None;
        for (typ, bs, be) in boxes(&data, ms, me) {
            if &typ == b"trak" {
                if let Some((is_video, track)) = parse_track(&data, bs, be) {
                    if is_video && video.is_none() {
                        video = Some(track);
                    } else if !is_video && audio.is_none() {
                        audio = Some(track);
                    }
                }
            }
        }
        if video.is_none() && audio.is_none() {
            return Err("No H.264 video or AAC audio track found in media file".into());
        }
        if let Some(v) = &video {
            if v.sps.is_empty() {
                return Err("Video track is not H.264 (no avcC). Media Source supports H.264 MP4.".into());
            }
        }
        let duration = [&video, &audio]
            .into_iter()
            .flatten()
            .flat_map(|t| t.samples.last().map(|s| s.pts + s.dur))
            .fold(0.0f64, f64::max);
        Ok(Self {
            data,
            video,
            audio,
            duration,
        })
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

/// Stateful H.264 decoder producing RGBA frames from AVCC samples.
pub struct VideoDecoder {
    dec: Decoder,
    sps: Vec<u8>,
    pps: Vec<u8>,
    nal_len_size: usize,
}
impl VideoDecoder {
    pub fn new(track: &Track) -> Result<Self, String> {
        Ok(Self {
            dec: Decoder::new().map_err(|e| format!("H.264 decoder init failed: {e}"))?,
            sps: track.sps.clone(),
            pps: track.pps.clone(),
            nal_len_size: track.nal_len_size.max(1),
        })
    }
    pub fn reset(&mut self) {
        if let Ok(d) = Decoder::new() {
            self.dec = d;
        }
    }
    /// Decode one AVCC sample; returns frame when a picture is ready.
    pub fn decode_avcc(&mut self, sample: &[u8], key: bool) -> Option<Frame> {
        let mut annexb = Vec::with_capacity(sample.len() + self.sps.len() + self.pps.len() + 16);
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
        self.decode_annexb(&annexb)
    }
    pub fn decode_annexb(&mut self, annexb: &[u8]) -> Option<Frame> {
        match self.dec.decode(annexb) {
            Ok(Some(yuv)) => {
                let (w, h) = yuv.dimensions();
                if w == 0 || h == 0 {
                    return None;
                }
                let mut rgba = vec![0u8; yuv.rgba8_len()];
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

/// AAC-LC decoder producing 48 kHz stereo f32 (resampled if needed).
pub struct AudioDecoder {
    dec: Option<AacLcAccessUnitDecoder>,
    sample_rate: u32,
    channels: usize,
}
impl AudioDecoder {
    pub fn new(asc: &[u8]) -> Self {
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
            dec,
            sample_rate,
            channels,
        }
    }
    pub fn set_asc(&mut self, asc: &[u8]) {
        *self = Self::new(asc);
    }
    /// Decode one raw AAC access unit to interleaved stereo f32 at 48 kHz.
    pub fn decode(&mut self, au: &[u8], volume: f32) -> Vec<f32> {
        let Some(dec) = self.dec.as_mut() else {
            return Vec::new();
        };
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
        assert_eq!(parse_esds_asc(&esds).unwrap(), vec![0x11, 0x90]);
    }
}
