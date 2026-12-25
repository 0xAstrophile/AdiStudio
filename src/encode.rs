//! H.264 (OpenH264, BSD-2) + AAC-LC (soundkit-aac, MIT) encoders.

use crate::compose::{self, Frame};
use crate::mp4;
use openh264::encoder::{
    BitRate, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, RateControlMode,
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
    audio_buffer: Vec<i16>,
}

impl Encoders {
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        video_kbps: u32,
        audio_kbps: u32,
    ) -> Result<Self, String> {
        let cfg = EncoderConfig::new()
            .bitrate(BitRate::from_bps(video_kbps.max(200) * 1000))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .rate_control_mode(RateControlMode::Bitrate)
            .skip_frames(false)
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
            audio_buffer: Vec::new(),
        })
    }

    pub fn asc(&self) -> &[u8] {
        &self.asc
    }

    pub fn encode_video(
        &mut self,
        frame: &Frame,
        pts_ms: u64,
        force_key: bool,
    ) -> Result<Vec<EncodedVideo>, String> {
        if force_key {
            self.video.force_intra_frame();
        }
        let (y, u, v) = compose::rgba_to_yuv420(frame);
        let w = self.width as usize;
        let h = self.height as usize;
        let src = YUVSlices::new((&y, &u, &v), (w, h), (w, w / 2, w / 2));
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
        while self.audio_buffer.len() >= 1024 * 2 {
            let chunk: Vec<i16> = self.audio_buffer.drain(..1024 * 2).collect();
            match self
                .audio
                .push_frame_i16_raw(&chunk)
                .map_err(|e| format!("AAC encode failed: {e}"))?
            {
                Some(au) => out.push(au),
                None => {}
            }
        }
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
}
