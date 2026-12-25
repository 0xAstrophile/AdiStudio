//! Minimal MP4 (ISO-BMFF) muxer for H.264 + AAC, written from scratch.
//! Samples are spooled to a temp file; the moov box is written at finalize.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

pub struct Sample {
    pub data: Vec<u8>, // AVCC format for video, raw AAC AU for audio
    pub pts_ms: u64,
    pub keyframe: bool,
}

struct Track {
    samples: Vec<(
        u64,  /*offset in spool*/
        u32,  /*size*/
        u64,  /*pts_ms*/
        bool, /*key*/
    )>,
    timescale: u32,
}

pub struct Mp4Muxer {
    spool: File,
    spool_path: PathBuf,
    spool_len: u64,
    video: Track,
    audio: Track,
    width: u32,
    height: u32,
    fps: u32,
    sps: Vec<u8>,
    pps: Vec<u8>,
    asc: Vec<u8>, // AudioSpecificConfig
    sample_rate: u32,
    channels: u16,
}

fn box_header(out: &mut Vec<u8>, name: &[u8; 4], payload_len: usize) {
    out.extend_from_slice(&((payload_len + 8) as u32).to_be_bytes());
    out.extend_from_slice(name);
}
fn full_box(out: &mut Vec<u8>, name: &[u8; 4], version: u8, flags: u32, payload: &[u8]) {
    box_header(out, name, payload.len() + 4);
    out.push(version);
    out.extend_from_slice(&flags.to_be_bytes()[1..]);
    out.extend_from_slice(payload);
}
fn plain_box(out: &mut Vec<u8>, name: &[u8; 4], payload: &[u8]) {
    box_header(out, name, payload.len());
    out.extend_from_slice(payload);
}

impl Mp4Muxer {
    pub fn new(
        spool_path: PathBuf,
        width: u32,
        height: u32,
        fps: u32,
        sps: Vec<u8>,
        pps: Vec<u8>,
        asc: Vec<u8>,
        sample_rate: u32,
        channels: u16,
    ) -> std::io::Result<Self> {
        let spool = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&spool_path)?;
        Ok(Self {
            spool,
            spool_path,
            spool_len: 0,
            video: Track {
                samples: vec![],
                timescale: 1000,
            },
            audio: Track {
                samples: vec![],
                timescale: sample_rate,
            },
            width,
            height,
            fps,
            sps,
            pps,
            asc,
            sample_rate,
            channels,
        })
    }

    fn write_sample(&mut self, video: bool, s: &Sample) -> std::io::Result<()> {
        let offset = self.spool_len;
        self.spool.write_all(&s.data)?;
        self.spool_len += s.data.len() as u64;
        let track = if video {
            &mut self.video
        } else {
            &mut self.audio
        };
        track
            .samples
            .push((offset, s.data.len() as u32, s.pts_ms, s.keyframe));
        Ok(())
    }
    pub fn add_video(&mut self, s: &Sample) -> std::io::Result<()> {
        self.write_sample(true, s)
    }
    pub fn add_audio(&mut self, s: &Sample) -> std::io::Result<()> {
        self.write_sample(false, s)
    }
    pub fn video_count(&self) -> usize {
        self.video.samples.len()
    }

    fn stbl(&self, video: bool, mdat_data_offset: u64) -> Vec<u8> {
        let track = if video { &self.video } else { &self.audio };
        let mut out = Vec::new();
        // stsd
        let mut entry = Vec::new();
        if video {
            // avc1
            entry.extend_from_slice(&[0u8; 6]);
            entry.extend_from_slice(&1u16.to_be_bytes()); // data ref idx
            entry.extend_from_slice(&[0u8; 16]);
            entry.extend_from_slice(&(self.width as u16).to_be_bytes());
            entry.extend_from_slice(&(self.height as u16).to_be_bytes());
            entry.extend_from_slice(&0x00480000u32.to_be_bytes()); // horiz res 72dpi
            entry.extend_from_slice(&0x00480000u32.to_be_bytes());
            entry.extend_from_slice(&0u32.to_be_bytes());
            entry.extend_from_slice(&1u16.to_be_bytes()); // frame count
            entry.push(0); // compressor name length
            entry.extend_from_slice(&[0u8; 31]);
            entry.extend_from_slice(&0x0018u16.to_be_bytes()); // depth
            entry.extend_from_slice(&(-1i16).to_be_bytes());
            // avcC
            let g = |i: usize| self.sps.get(i).copied().unwrap_or(0);
            let mut avcc = vec![1u8, g(1), g(2), g(3), 0xFF, 0xE1];
            avcc.extend_from_slice(&(self.sps.len() as u16).to_be_bytes());
            avcc.extend_from_slice(&self.sps);
            avcc.push(1);
            avcc.extend_from_slice(&(self.pps.len() as u16).to_be_bytes());
            avcc.extend_from_slice(&self.pps);
            let mut avcc_box = Vec::new();
            plain_box(&mut avcc_box, b"avcC", &avcc);
            entry.extend_from_slice(&avcc_box);
            let mut stsd_payload = Vec::new();
            stsd_payload.extend_from_slice(&1u32.to_be_bytes());
            plain_box(&mut stsd_payload, b"avc1", &entry);
            full_box(&mut out, b"stsd", 0, 0, &stsd_payload);
        } else {
            // mp4a
            entry.extend_from_slice(&[0u8; 6]);
            entry.extend_from_slice(&1u16.to_be_bytes());
            entry.extend_from_slice(&[0u8; 8]);
            entry.extend_from_slice(&self.channels.to_be_bytes());
            entry.extend_from_slice(&16u16.to_be_bytes()); // sample size
            entry.extend_from_slice(&0u16.to_be_bytes());
            entry.extend_from_slice(&0u16.to_be_bytes());
            entry.extend_from_slice(&((self.sample_rate << 16) as u32).to_be_bytes());
            // esds
            let mut esds = vec![
                0x03, 0x19, 0x00, 0x01, 0x00, 0x04, 0x11, 0x40, 0x15, 0, 0, 0,
            ];
            esds.extend_from_slice(&128000u32.to_be_bytes()); // max bitrate
            esds.extend_from_slice(&128000u32.to_be_bytes()); // avg bitrate
            esds.push(0x05);
            esds.push(self.asc.len() as u8);
            esds.extend_from_slice(&self.asc);
            esds.extend_from_slice(&[0x06, 0x01, 0x02]);
            let mut esds_box = Vec::new();
            full_box(&mut esds_box, b"esds", 0, 0, &esds);
            entry.extend_from_slice(&esds_box);
            let mut stsd_payload = Vec::new();
            stsd_payload.extend_from_slice(&1u32.to_be_bytes());
            plain_box(&mut stsd_payload, b"mp4a", &entry);
            full_box(&mut out, b"stsd", 0, 0, &stsd_payload);
        }
        // stts
        let mut deltas: Vec<(u32, u32)> = Vec::new();
        let n = track.samples.len();
        for i in 0..n {
            let cur = track.samples[i].2;
            let next = if i + 1 < n {
                track.samples[i + 1].2
            } else if video {
                cur + (1000 / self.fps.max(1) as u64)
            } else {
                cur + 1024 * 1000 / self.sample_rate as u64
            };
            let delta_ms = next.saturating_sub(cur).max(1);
            let delta = if video {
                delta_ms as u32
            } else {
                (delta_ms * self.sample_rate as u64 / 1000) as u32
            };
            match deltas.last_mut() {
                Some((count, d)) if *d == delta => *count += 1,
                _ => deltas.push((1, delta)),
            }
        }
        let mut stts = Vec::new();
        stts.extend_from_slice(&(deltas.len() as u32).to_be_bytes());
        for (count, delta) in &deltas {
            stts.extend_from_slice(&count.to_be_bytes());
            stts.extend_from_slice(&delta.to_be_bytes());
        }
        full_box(&mut out, b"stts", 0, 0, &stts);
        // stss (video keyframes)
        if video {
            let keys: Vec<u32> = track
                .samples
                .iter()
                .enumerate()
                .filter(|(_, s)| s.3)
                .map(|(i, _)| i as u32 + 1)
                .collect();
            if !keys.is_empty() && keys.len() < n {
                let mut stss = Vec::new();
                stss.extend_from_slice(&(keys.len() as u32).to_be_bytes());
                for k in keys {
                    stss.extend_from_slice(&k.to_be_bytes());
                }
                full_box(&mut out, b"stss", 0, 0, &stss);
            }
        }
        // stsc: one chunk per sample keeps offsets simple
        let mut stsc = Vec::new();
        stsc.extend_from_slice(&1u32.to_be_bytes());
        stsc.extend_from_slice(&1u32.to_be_bytes());
        stsc.extend_from_slice(&1u32.to_be_bytes());
        stsc.extend_from_slice(&1u32.to_be_bytes());
        full_box(&mut out, b"stsc", 0, 0, &stsc);
        // stsz
        let mut stsz = Vec::new();
        stsz.extend_from_slice(&0u32.to_be_bytes());
        stsz.extend_from_slice(&(n as u32).to_be_bytes());
        for s in &track.samples {
            stsz.extend_from_slice(&s.1.to_be_bytes());
        }
        full_box(&mut out, b"stsz", 0, 0, &stsz);
        // stco / co64
        let use64 = mdat_data_offset + self.spool_len > u32::MAX as u64;
        let mut stco = Vec::new();
        stco.extend_from_slice(&(n as u32).to_be_bytes());
        for s in &track.samples {
            let off = mdat_data_offset + s.0;
            if use64 {
                stco.extend_from_slice(&off.to_be_bytes());
            } else {
                stco.extend_from_slice(&(off as u32).to_be_bytes());
            }
        }
        full_box(&mut out, if use64 { b"co64" } else { b"stco" }, 0, 0, &stco);
        let mut stbl = Vec::new();
        plain_box(&mut stbl, b"stbl", &out);
        stbl
    }

    fn trak(&self, video: bool, track_id: u32, mdat_data_offset: u64, duration_ms: u64) -> Vec<u8> {
        let track = if video { &self.video } else { &self.audio };
        let mut out = Vec::new();
        // tkhd
        let mut tkhd = Vec::new();
        tkhd.extend_from_slice(&0u32.to_be_bytes()); // creation
        tkhd.extend_from_slice(&0u32.to_be_bytes()); // modification
        tkhd.extend_from_slice(&track_id.to_be_bytes());
        tkhd.extend_from_slice(&0u32.to_be_bytes()); // reserved
        tkhd.extend_from_slice(&(duration_ms as u32).to_be_bytes()); // duration in movie timescale (1000)
        tkhd.extend_from_slice(&[0u8; 8]);
        tkhd.extend_from_slice(&0i16.to_be_bytes()); // layer
        tkhd.extend_from_slice(&0i16.to_be_bytes()); // alternate group
        tkhd.extend_from_slice(&(if video { 0u16 } else { 0x0100u16 }).to_be_bytes()); // volume
        tkhd.extend_from_slice(&0u16.to_be_bytes());
        // unity matrix
        for v in [0x00010000u32, 0, 0, 0, 0x00010000, 0, 0, 0, 0x40000000] {
            tkhd.extend_from_slice(&v.to_be_bytes());
        }
        if video {
            tkhd.extend_from_slice(&((self.width << 16) as u32).to_be_bytes());
            tkhd.extend_from_slice(&((self.height << 16) as u32).to_be_bytes());
        } else {
            tkhd.extend_from_slice(&0u32.to_be_bytes());
            tkhd.extend_from_slice(&0u32.to_be_bytes());
        }
        full_box(&mut out, b"tkhd", 0, 0x000007, &tkhd);
        // mdia
        let mut mdia = Vec::new();
        let mut mdhd = Vec::new();
        mdhd.extend_from_slice(&0u32.to_be_bytes());
        mdhd.extend_from_slice(&0u32.to_be_bytes());
        mdhd.extend_from_slice(&track.timescale.to_be_bytes());
        let dur_units = if video {
            duration_ms as u32
        } else {
            (duration_ms * self.sample_rate as u64 / 1000) as u32
        };
        mdhd.extend_from_slice(&dur_units.to_be_bytes());
        mdhd.extend_from_slice(&0x55c4u16.to_be_bytes()); // 'und' language
        mdhd.extend_from_slice(&0u16.to_be_bytes());
        full_box(&mut mdia, b"mdhd", 0, 0, &mdhd);
        // hdlr
        let mut hdlr = Vec::new();
        hdlr.extend_from_slice(&0u32.to_be_bytes());
        hdlr.extend_from_slice(if video { b"vide" } else { b"soun" });
        hdlr.extend_from_slice(&[0u8; 12]);
        hdlr.extend_from_slice(if video {
            b"VideoHandler\0"
        } else {
            b"SoundHandler\0"
        });
        full_box(&mut mdia, b"hdlr", 0, 0, &hdlr);
        // minf
        let mut minf = Vec::new();
        if video {
            let mut vmhd = Vec::new();
            vmhd.extend_from_slice(&0u16.to_be_bytes());
            vmhd.extend_from_slice(&[0u8; 6]);
            full_box(&mut minf, b"vmhd", 0, 1, &vmhd);
        } else {
            let mut smhd = Vec::new();
            smhd.extend_from_slice(&0u16.to_be_bytes());
            smhd.extend_from_slice(&0u16.to_be_bytes());
            full_box(&mut minf, b"smhd", 0, 0, &smhd);
        }
        // dinf/dref
        let mut dref = Vec::new();
        dref.extend_from_slice(&1u32.to_be_bytes());
        full_box(&mut dref, b"url ", 0, 1, &[]);
        let mut dinf_payload = Vec::new();
        full_box(&mut dinf_payload, b"dref", 0, 0, &dref);
        plain_box(&mut minf, b"dinf", &dinf_payload);
        minf.extend_from_slice(&self.stbl(video, mdat_data_offset));
        plain_box(&mut mdia, b"minf", &minf);
        let mut mdia_box = Vec::new();
        plain_box(&mut mdia_box, b"mdia", &mdia);
        out.extend_from_slice(&mdia_box);
        let mut trak = Vec::new();
        plain_box(&mut trak, b"trak", &out);
        trak
    }

    pub fn finalize(mut self, out_path: &PathBuf) -> std::io::Result<u64> {
        self.spool.flush()?;
        let duration_ms = self
            .video
            .samples
            .last()
            .map(|s| s.2 + 1000 / self.fps.max(1) as u64)
            .unwrap_or(0)
            .max(self.audio.samples.last().map(|s| s.2 + 21).unwrap_or(0));
        // ftyp
        let mut ftyp = Vec::new();
        plain_box(&mut ftyp, b"ftyp", b"isom\x00\x00\x02\x00isomiso2avc1mp41");
        // moov size depends on stco values only via width (32 vs 64); iterate twice
        let mut mdat_data_offset = 0u64;
        let moov = loop {
            let mut moov_payload = Vec::new();
            let mut mvhd = Vec::new();
            mvhd.extend_from_slice(&0u32.to_be_bytes());
            mvhd.extend_from_slice(&0u32.to_be_bytes());
            mvhd.extend_from_slice(&1000u32.to_be_bytes()); // timescale
            mvhd.extend_from_slice(&(duration_ms as u32).to_be_bytes());
            mvhd.extend_from_slice(&0x00010000u32.to_be_bytes()); // rate
            mvhd.extend_from_slice(&0x0100u16.to_be_bytes()); // volume
            mvhd.extend_from_slice(&0u16.to_be_bytes());
            mvhd.extend_from_slice(&[0u8; 8]);
            for v in [0x00010000u32, 0, 0, 0, 0x00010000, 0, 0, 0, 0x40000000] {
                mvhd.extend_from_slice(&v.to_be_bytes());
            }
            mvhd.extend_from_slice(&[0u8; 24]);
            mvhd.extend_from_slice(&3u32.to_be_bytes()); // next track id
            full_box(&mut moov_payload, b"mvhd", 0, 0, &mvhd);
            moov_payload.extend_from_slice(&self.trak(true, 1, mdat_data_offset, duration_ms));
            if !self.audio.samples.is_empty() {
                moov_payload.extend_from_slice(&self.trak(false, 2, mdat_data_offset, duration_ms));
            }
            let mut moov = Vec::new();
            plain_box(&mut moov, b"moov", &moov_payload);
            let real_offset = ftyp.len() as u64 + moov.len() as u64 + 8;
            if real_offset == mdat_data_offset {
                break moov;
            }
            mdat_data_offset = real_offset;
        };
        let mut out = File::create(out_path)?;
        out.write_all(&ftyp)?;
        out.write_all(&moov)?;
        // mdat header
        if self.spool_len + 8 > u32::MAX as u64 {
            out.write_all(&1u32.to_be_bytes())?;
            out.write_all(b"mdat")?;
            out.write_all(&(self.spool_len + 16).to_be_bytes())?;
        } else {
            out.write_all(&((self.spool_len + 8) as u32).to_be_bytes())?;
            out.write_all(b"mdat")?;
        }
        self.spool.seek(SeekFrom::Start(0))?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = self.spool.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        let total = out.metadata()?.len();
        drop(out);
        drop(self.spool);
        let _ = std::fs::remove_file(&self.spool_path);
        Ok(total)
    }
}

/// Convert Annex B NAL units to AVCC (length-prefixed), extracting SPS/PPS.
pub fn annexb_to_avcc(data: &[u8]) -> (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>, bool) {
    let mut out = Vec::new();
    let mut sps = None;
    let mut pps = None;
    let mut key = false;
    let mut i = 0usize;
    let mut starts: Vec<(usize, usize)> = Vec::new(); // (nal_start, header_len)
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i + 3, 3));
            i += 3;
        } else if i + 4 <= data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            starts.push((i + 4, 4));
            i += 4;
        } else {
            i += 1;
        }
    }
    for (idx, (start, _)) in starts.iter().enumerate() {
        let end = if idx + 1 < starts.len() {
            // back up over start code
            let mut e = starts[idx + 1].0 - starts[idx + 1].1;
            while e > *start && data[e - 1] == 0 {
                e -= 1;
            }
            e
        } else {
            data.len()
        };
        if end <= *start {
            continue;
        }
        let nal = &data[*start..end];
        match nal[0] & 0x1F {
            7 => sps = Some(nal.to_vec()),
            8 => pps = Some(nal.to_vec()),
            5 => {
                key = true;
                out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                out.extend_from_slice(nal);
            }
            9 => {} // AUD skip
            _ => {
                out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                out.extend_from_slice(nal);
            }
        }
    }
    (out, sps, pps, key)
}
