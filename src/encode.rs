//! H.264 (OpenH264, BSD-2) + AAC-LC (soundkit-aac, MIT) encoders.

use crate::compose::{self, Frame};
use crate::model::{Orientation, OutputPreset};
use crate::mp4;
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, Level,
    RateControlMode,
};
use openh264::formats::YUVSlices;
use openh264::OpenH264API;
use soundkit_aac::{AacLcEncoder, AacLcEncoderConfig};

pub struct EncodedVideo {
    pub avcc: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub keyframe: bool,
    pub pts_ms: u64,
}

pub struct Encoders {
    video: Encoder,
    audio: AacLcEncoder,
    asc: Vec<u8>,
    sps: Vec<u8>,
    pps: Vec<u8>,
    width: u32,
    height: u32,
    fps: u32,
    audio_buffer: Vec<i16>,
    yuv: (Vec<u8>, Vec<u8>, Vec<u8>),
}

/// H.264 level whose macroblock rate covers `width`x`height` at `fps`,
/// so players/RTMP servers see a level that actually permits the stream
/// (1080p60 needs 4.2; 720p60 / 1080p30 need 3.2 / 4.1).
fn h264_level(width: u32, height: u32, fps: u32) -> Level {
    let mb_per_frame = width.div_ceil(16) as u64 * height.div_ceil(16) as u64;
    let mb_per_sec = mb_per_frame * fps.max(1) as u64;
    // MaxMBPS per level: 3.1=108000, 3.2=216000, 4.1=245760, 4.2=522240,
    // 5.1=983040.
    if mb_per_sec <= 108_000 {
        Level::Level_3_1
    } else if mb_per_sec <= 216_000 {
        Level::Level_3_2
    } else if mb_per_sec <= 245_760 {
        Level::Level_4_1
    } else if mb_per_sec <= 522_240 {
        Level::Level_4_2
    } else {
        Level::Level_5_1
    }
}

impl Encoders {
    /// Encoders for one output preset + orientation (dual output creates
    /// one of these per orientation with the same preset).
    pub fn new_for_output(
        preset: OutputPreset,
        orientation: Orientation,
        video_kbps: u32,
        audio_kbps: u32,
    ) -> Result<Self, String> {
        let (width, height) = preset.canvas_size(orientation);
        Self::new(width, height, preset.fps, video_kbps, audio_kbps)
    }

    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        video_kbps: u32,
        audio_kbps: u32,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!(
                "H.264 encoder needs even, non-zero dimensions, got {width}x{height}"
            ));
        }
        let fps = fps.clamp(1, 60);
        // Low complexity at every preset: on a low-spec laptop a
        // medium-complexity portrait encode stealing CPU from the
        // audio/RTMP path is exactly what made LIVE audio stutter
        // while local playback was fine (1.0.34). Smooth > sharp.
        let complexity = Complexity::Low;
        let _ = (width, height, fps);
        let cfg = EncoderConfig::new()
            .bitrate(BitRate::from_bps(video_kbps.max(200) * 1000))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .rate_control_mode(RateControlMode::Bitrate)
            .skip_frames(true) // encoder may drop video to hold bitrate; audio never drops
            .complexity(complexity)
            .level(h264_level(width, height, fps))
            .intra_frame_period(IntraFramePeriod::from_num_frames(0));
        let video = Encoder::with_api_config(OpenH264API::from_source(), cfg)
            .map_err(|e| format!("H.264 encoder init failed: {e}"))?;
        let acfg = AacLcEncoderConfig::new(48_000, 2, audio_kbps.max(32) * 1000)
            .map_err(|e| format!("AAC config failed: {e}"))?;
        let asc = acfg.audio_specific_config().to_vec();
        let audio = AacLcEncoder::new(acfg).map_err(|e| format!("AAC encoder init failed: {e}"))?;
        Ok(Self {
            video,
            audio,
            asc,
            sps: Vec::new(),
            pps: Vec::new(),
            width,
            height,
            fps,
            audio_buffer: Vec::new(),
            yuv: (Vec::new(), Vec::new(), Vec::new()),
        })
    }

    pub fn asc(&self) -> &[u8] {
        &self.asc
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn encode_video(
        &mut self,
        frame: &Frame,
        pts_ms: u64,
        force_key: bool,
    ) -> Result<Vec<EncodedVideo>, String> {
        if frame.width != self.width || frame.height != self.height {
            return Err(format!(
                "frame is {}x{} but encoder is {}x{} (output preset changed?)",
                frame.width, frame.height, self.width, self.height
            ));
        }
        if force_key {
            self.video.force_intra_frame();
        }
        let (y, u, v) = &mut self.yuv;
        compose::rgba_to_yuv420_into(frame, y, u, v);
        let (y, u, v) = (&self.yuv.0, &self.yuv.1, &self.yuv.2);
        let w = self.width as usize;
        let h = self.height as usize;
        let src = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let bs = self
            .video
            .encode(&src)
            .map_err(|e| format!("H.264 encode failed: {e}"))?;
        let annexb = bs.to_vec();
        if annexb.is_empty() {
            return Ok(Vec::new());
        }
        let (avcc, sps, pps, key) = mp4::annexb_to_avcc(&annexb);
        if let Some(s) = sps {
            self.sps = s;
        }
        if let Some(p) = pps {
            self.pps = p;
        }
        if avcc.is_empty() || self.sps.is_empty() || self.pps.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![EncodedVideo {
            avcc,
            sps: self.sps.clone(),
            pps: self.pps.clone(),
            keyframe: key,
            pts_ms,
        }])
    }

    /// PCM stereo f32 interleaved; returns raw AAC access units.
    pub fn encode_audio(&mut self, pcm: &[f32]) -> Result<Vec<Vec<u8>>, String> {
        for s in pcm {
            self.audio_buffer
                .push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        let mut out = Vec::new();
        let mut consumed = 0;
        while self.audio_buffer.len() - consumed >= 1024 * 2 {
            // 1.0.39: encode from the buffer slice, drain once.
            match self
                .audio
                .push_frame_i16_raw(&self.audio_buffer[consumed..consumed + 1024 * 2])
                .map_err(|e| format!("AAC encode failed: {e}"))?
            {
                Some(au) => out.push(au),
                None => {}
            }
            consumed += 1024 * 2;
        }
        self.audio_buffer.drain(..consumed);
        Ok(out)
    }
}

/// Standalone AAC encoder for extra multi-track recording buses.
pub struct AacTrackEncoder {
    audio: AacLcEncoder,
    buffer: Vec<i16>,
}

impl AacTrackEncoder {
    pub fn new(audio_kbps: u32) -> Result<Self, String> {
        let cfg = AacLcEncoderConfig::new(48_000, 2, audio_kbps.max(32) * 1000)
            .map_err(|e| format!("AAC config failed: {e}"))?;
        Ok(Self {
            audio: AacLcEncoder::new(cfg).map_err(|e| format!("AAC init failed: {e}"))?,
            buffer: Vec::new(),
        })
    }
    pub fn encode(&mut self, pcm: &[f32]) -> Result<Vec<Vec<u8>>, String> {
        for s in pcm {
            self.buffer.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        let mut out = Vec::new();
        let mut consumed = 0;
        while self.buffer.len() - consumed >= 1024 * 2 {
            if let Some(au) = self
                .audio
                .push_frame_i16_raw(&self.buffer[consumed..consumed + 1024 * 2])
                .map_err(|e| format!("AAC encode failed: {e}"))?
            {
                out.push(au);
            }
            consumed += 1024 * 2;
        }
        self.buffer.drain(..consumed);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_video_and_audio() {
        let mut enc = Encoders::new(320, 240, 30, 1000, 128).unwrap();
        let mut got_video = 0;
        let mut got_key = false;
        for i in 0..30 {
            let mut f = Frame::solid(320, 240, [30, 30, 60, 255]);
            // moving box
            for y in 50..100 {
                for x in (i * 5)..(i * 5 + 50) {
                    let idx = ((y * 320 + x) * 4) as usize;
                    f.rgba[idx] = 255;
                    f.rgba[idx + 1] = 80;
                    f.rgba[idx + 2] = 80;
                }
            }
            let out = enc.encode_video(&f, i as u64 * 33, i == 0).unwrap();
            for v in out {
                got_video += 1;
                got_key |= v.keyframe;
                assert!(!v.sps.is_empty() && !v.pps.is_empty());
            }
        }
        assert!(got_video >= 25, "only {got_video} encoded frames");
        assert!(got_key);
        // 1 second sine
        let mut pcm = Vec::new();
        for i in 0..48000 {
            let s = (i as f32 / 48000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            pcm.push(s);
            pcm.push(s);
        }
        let aus = enc.encode_audio(&pcm).unwrap();
        assert!(aus.len() >= 40, "only {} AAC frames", aus.len());
        assert_eq!(enc.asc().len(), 2);
    }

    fn find_box(data: &[u8], name: &[u8; 4]) -> usize {
        data.windows(4)
            .position(|w| w == name)
            .unwrap_or_else(|| panic!("box {} not found", String::from_utf8_lossy(name)))
    }
    fn be_u16(data: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([data[at], data[at + 1]])
    }
    fn be_u32(data: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
    }

    /// End-to-end proof for the 1080p60 preset: compose-sized frames ->
    /// H.264 encode -> MP4 mux, then verify the file's own avc1/stsz/stts
    /// boxes say 1920x1080, 120 samples, ~2000 ms. The MP4 is left in the
    /// temp dir (path printed) so it can also be checked with ffprobe.
    #[test]
    fn records_1080p60_mp4_with_correct_dimensions_and_frame_count() {
        let preset = OutputPreset::P1080_60;
        let mut enc = Encoders::new_for_output(
            preset,
            Orientation::Landscape,
            preset.recommended_video_bitrate_kbps(),
            128,
        )
        .unwrap();
        assert_eq!((enc.width(), enc.height(), enc.fps()), (1920, 1080, 60));

        let frames = 120u64; // 2 seconds at 60 FPS
        let mut encoded = Vec::new();
        for i in 0..frames {
            let mut f = Frame::for_output(preset, Orientation::Landscape);
            f.rgba = [24, 32, 64, 255].repeat(1920 * 1080);
            // moving box so inter frames carry real motion
            let bx = ((i * 13) % 1700) as usize;
            for y in 400..560usize {
                for x in bx..bx + 160 {
                    let idx = (y * 1920 + x) * 4;
                    f.rgba[idx..idx + 4].copy_from_slice(&[240, 120, 40, 255]);
                }
            }
            let pts_ms = i * 1000 / 60;
            encoded.extend(enc.encode_video(&f, pts_ms, i == 0).unwrap());
        }
        assert_eq!(
            encoded.len() as u64,
            frames,
            "every 1080p60 frame must produce one encoded sample"
        );
        assert!(encoded[0].keyframe);
        // SPS level_idc: 1080p60 must signal at least level 4.2 (42)
        assert!(
            encoded[0].sps[3] >= 42,
            "SPS level_idc {} too low for 1080p60",
            encoded[0].sps[3]
        );

        // 2 s of AAC so the file matches a real recording's track layout
        let mut pcm = Vec::new();
        for i in 0..96_000 {
            let s = (i as f32 / 48000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.4;
            pcm.push(s);
            pcm.push(s);
        }
        let aus = enc.encode_audio(&pcm).unwrap();
        assert!(aus.len() >= 90, "only {} AAC frames", aus.len());

        let dir = std::env::temp_dir();
        let out_path = dir.join("adistudio-1080p60-test.mp4");
        let spool_path = dir.join("adistudio-1080p60-test.mp4.spool");
        let mut muxer = mp4::Mp4Muxer::new(
            spool_path,
            enc.width(),
            enc.height(),
            enc.fps(),
            encoded[0].sps.clone(),
            encoded[0].pps.clone(),
            enc.asc().to_vec(),
            48_000,
            2,
        )
        .unwrap();
        for v in &encoded {
            muxer
                .add_video(&mp4::Sample {
                    data: v.avcc.clone(),
                    pts_ms: v.pts_ms,
                    keyframe: v.keyframe,
                })
                .unwrap();
        }
        for (i, au) in aus.iter().enumerate() {
            muxer
                .add_audio(&mp4::Sample {
                    data: au.clone(),
                    pts_ms: i as u64 * 1024 * 1000 / 48_000,
                    keyframe: true,
                })
                .unwrap();
        }
        let bytes = muxer.finalize(&out_path).unwrap();
        assert!(bytes > 10_000, "suspiciously small MP4: {bytes} bytes");
        println!("1080p60 test MP4: {} ({bytes} bytes)", out_path.display());

        let data = std::fs::read(&out_path).unwrap();
        // avc1 visual sample entry: width/height at entry offset 24/26,
        // i.e. 4 (box name) + 24 from the 'avc1' tag. Search past 'stsd'
        // so the ftyp brand list's "avc1" is not matched instead.
        let stsd = find_box(&data, b"stsd");
        let avc1 = stsd + find_box(&data[stsd..], b"avc1");
        assert_eq!(be_u16(&data, avc1 + 28), 1920, "avc1 width");
        assert_eq!(be_u16(&data, avc1 + 30), 1080, "avc1 height");
        // first stsz is the video track: version/flags, sample_size, count
        let stsz = find_box(&data, b"stsz");
        assert_eq!(be_u32(&data, stsz + 12) as u64, frames, "video samples");
        // first stts is the video track: sum count*delta = duration in ms
        let stts = find_box(&data, b"stts");
        let entries = be_u32(&data, stts + 8) as usize;
        let mut duration_ms = 0u64;
        let mut counted = 0u64;
        for e in 0..entries {
            let count = be_u32(&data, stts + 12 + e * 8) as u64;
            let delta = be_u32(&data, stts + 16 + e * 8) as u64;
            counted += count;
            duration_ms += count * delta;
        }
        assert_eq!(counted, frames, "stts sample count");
        assert!(
            (1950..=2050).contains(&duration_ms),
            "120 frames at 60 FPS must span ~2000 ms, got {duration_ms} ms"
        );
    }

    #[test]
    fn rejects_mismatched_frame_and_odd_dimensions() {
        assert!(Encoders::new(1919, 1080, 60, 8000, 128).is_err());
        let mut enc =
            Encoders::new_for_output(OutputPreset::P1080_60, Orientation::Portrait, 8000, 128)
                .unwrap();
        assert_eq!((enc.width(), enc.height()), (1080, 1920));
        let wrong = Frame::solid(1280, 720, [0, 0, 0, 255]);
        assert!(enc.encode_video(&wrong, 0, true).is_err());
    }
}
