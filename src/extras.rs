//! Phase 1.0.2 inventory extras, all own implementations from public
//! format facts / lawful open-source material (licenses in
//! THIRD_PARTY_NOTICES.md): Face AR, pro-audio DSP + ducking,
//! ReaStream-style UDP DAW receiver, replay buffer, auto-scene
//! switcher, plugins, TTS, pin comment + viewer list, CSS presets,
//! chatbox/counter state, OBS/Streamlabs/.ttls import, scrcpy/AirPlay
//! launchers, multi-guest local feed, YouTube double-stream config.

use crate::compose::Frame;
use crate::model::{Profile, Scene, Source, SourceKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

// ================= Face AR =================
// Own detector: YCbCr skin segmentation + largest connected component
// + dark eye-band search. No model weights, no copied code. Materials
// checked: rustface (BSD-2, SeetaFace model), YuNet (MIT model),
// MediaPipe (Apache-2.0) — heavier than the potato-laptop budget, so
// the shipped detector is classical and its limits are stated in UI.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub eye_y: f32,
    pub confidence: f32,
}

fn is_skin(r: u8, g: u8, b: u8) -> bool {
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
    let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
    (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) && r > 60.0
}

/// Detect the largest frontal face-like skin region. Coordinates are
/// normalized 0..1. Returns None when no plausible face is present.
pub fn detect_face(frame: &Frame) -> Option<FaceBox> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w < 40 || h < 40 {
        return None;
    }
    // downsample mask to at most 160 wide for speed
    let step = (w / 160).max(1);
    let mw = w / step;
    let mh = h / step;
    let mut mask = vec![false; mw * mh];
    for my in 0..mh {
        for mx in 0..mw {
            let x = mx * step;
            let y = my * step;
            let i = (y * w + x) * 4;
            mask[my * mw + mx] = is_skin(frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]);
        }
    }
    // largest connected component (BFS)
    let mut seen = vec![false; mw * mh];
    let mut best: Option<(usize, usize, usize, usize, usize)> = None; // count,x0,y0,x1,y1
    for start in 0..mw * mh {
        if !mask[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut count, mut x0, mut y0, mut x1, mut y1) =
            (0usize, usize::MAX, usize::MAX, 0usize, 0usize);
        while let Some(p) = stack.pop() {
            count += 1;
            let (px, py) = (p % mw, p / mw);
            x0 = x0.min(px);
            y0 = y0.min(py);
            x1 = x1.max(px);
            y1 = y1.max(py);
            for (nx, ny) in [
                (px.wrapping_sub(1), py),
                (px + 1, py),
                (px, py.wrapping_sub(1)),
                (px, py + 1),
            ] {
                if nx < mw && ny < mh {
                    let n = ny * mw + nx;
                    if mask[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if best.map(|b| count > b.0).unwrap_or(true) {
            best = Some((count, x0, y0, x1, y1));
        }
    }
    let (count, x0, y0, x1, y1) = best?;
    let bw = (x1 - x0 + 1) as f32;
    let bh = (y1 - y0 + 1) as f32;
    let fill = count as f32 / (bw * bh);
    let aspect = bw / bh;
    // face-like: decent fill, roughly oval aspect, not tiny/huge
    if fill < 0.45 || !(0.45..=1.35).contains(&aspect) || bw < mw as f32 * 0.06 {
        return None;
    }
    // eye band: darkest horizontal strip in upper-middle of the box
    let mut eye_y = 0.38f32;
    let mut darkest = f32::MAX;
    for row in 0..20 {
        let fy = 0.22 + row as f32 * 0.02;
        let yy = ((y0 as f32 + fy * bh) as usize).min(mh - 1);
        let mut sum = 0f32;
        let mut n = 0usize;
        for xx in x0..=x1 {
            let x = (xx * step).min(w - 1);
            let y = (yy * step).min(h - 1);
            let i = (y * w + x) * 4;
            sum +=
                (frame.rgba[i] as f32 + frame.rgba[i + 1] as f32 + frame.rgba[i + 2] as f32) / 3.0;
            n += 1;
        }
        let avg = sum / n.max(1) as f32;
        if avg < darkest {
            darkest = avg;
            eye_y = fy;
        }
    }
    Some(FaceBox {
        x: x0 as f32 / mw as f32,
        y: y0 as f32 / mh as f32,
        w: bw / mw as f32,
        h: bh / mh as f32,
        eye_y,
        confidence: fill,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum FaceArStyle {
    #[default]
    Off,
    Glow,
    Glasses,
    Sticker,
    Elongate,
}
impl FaceArStyle {
    pub fn all() -> [FaceArStyle; 5] {
        [
            FaceArStyle::Off,
            FaceArStyle::Glow,
            FaceArStyle::Glasses,
            FaceArStyle::Sticker,
            FaceArStyle::Elongate,
        ]
    }
    pub fn label(self) -> &'static str {
        match self {
            FaceArStyle::Off => "Off",
            FaceArStyle::Glow => "Lighting Glow",
            FaceArStyle::Glasses => "Glasses",
            FaceArStyle::Sticker => "Sticker",
            FaceArStyle::Elongate => "Elongate (Muka Lonjong)",
        }
    }
}

/// Apply Face AR onto a source frame in place. Returns the face found.
pub fn apply_face_ar(frame: &mut Frame, style: FaceArStyle) -> Option<FaceBox> {
    if style == FaceArStyle::Off {
        return None;
    }
    let face = detect_face(frame)?;
    let (w, h) = (frame.width as f32, frame.height as f32);
    let (fx, fy, fw, fh) = (face.x * w, face.y * h, face.w * w, face.h * h);
    match style {
        FaceArStyle::Off => {}
        FaceArStyle::Glow => {
            // radial warm glow centered on the face
            let (cx, cy) = (fx + fw / 2.0, fy + fh / 2.0);
            let radius = fw.max(fh) * 0.9;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                    if d < radius {
                        let t = (1.0 - d / radius) * 0.35;
                        let i = ((y * frame.width + x) * 4) as usize;
                        frame.rgba[i] =
                            (frame.rgba[i] as f32 + (255.0 - frame.rgba[i] as f32) * t) as u8;
                        frame.rgba[i + 1] = (frame.rgba[i + 1] as f32
                            + (220.0 - frame.rgba[i + 1] as f32) * t)
                            as u8;
                        frame.rgba[i + 2] = (frame.rgba[i + 2] as f32
                            + (180.0 - frame.rgba[i + 2] as f32) * t * 0.6)
                            as u8;
                    }
                }
            }
        }
        FaceArStyle::Glasses => {
            let eye_y = fy + face.eye_y * fh;
            let lens_w = fw * 0.34;
            let lens_h = fh * 0.20;
            let thick = (fw * 0.03).max(2.0);
            for side in 0..2 {
                let lx = fx + fw * 0.10 + side as f32 * fw * 0.46;
                draw_rect_outline(
                    frame,
                    lx,
                    eye_y - lens_h / 2.0,
                    lens_w,
                    lens_h,
                    thick,
                    [20, 20, 24, 255],
                );
            }
            // bridge
            draw_rect_outline(
                frame,
                fx + fw * 0.44,
                eye_y - thick / 2.0,
                fw * 0.12,
                thick,
                thick,
                [20, 20, 24, 255],
            );
        }
        FaceArStyle::Sticker => {
            // star sticker above the forehead, drawn procedurally
            let (cx, cy) = (fx + fw / 2.0, fy - fh * 0.05);
            let r = fw * 0.16;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    let d = (dx * dx + dy * dy).sqrt();
                    let ang = dy.atan2(dx);
                    let star_r = r * (0.62 + 0.38 * (5.0 * ang).cos().abs());
                    if d < star_r {
                        let i = ((y * frame.width + x) * 4) as usize;
                        frame.rgba[i] = 250;
                        frame.rgba[i + 1] = 204;
                        frame.rgba[i + 2] = 21;
                        frame.rgba[i + 3] = 255;
                    }
                }
            }
        }
        FaceArStyle::Elongate => {
            // vertical warp inside the face box: sample stretched
            let orig = frame.rgba.clone();
            let x0 = fx.max(0.0) as u32;
            let x1 = ((fx + fw) as u32).min(frame.width);
            let y0 = fy.max(0.0) as u32;
            let y1 = ((fy + fh) as u32).min(frame.height);
            for y in y0..y1 {
                let t = (y as f32 - fy) / fh.max(1.0);
                let src_t = (t / 1.18).clamp(0.0, 1.0);
                let sy = ((fy + src_t * fh) as u32).min(frame.height - 1);
                for x in x0..x1 {
                    let di = ((y * frame.width + x) * 4) as usize;
                    let si = ((sy * frame.width + x) * 4) as usize;
                    frame.rgba[di..di + 4].copy_from_slice(&orig[si..si + 4]);
                }
            }
        }
    }
    Some(face)
}

fn draw_rect_outline(f: &mut Frame, x: f32, y: f32, w: f32, h: f32, thick: f32, c: [u8; 4]) {
    for yy in 0..f.height {
        for xx in 0..f.width {
            let (px, py) = (xx as f32, yy as f32);
            let inside = px >= x && px < x + w && py >= y && py < y + h;
            let inner =
                px >= x + thick && px < x + w - thick && py >= y + thick && py < y + h - thick;
            if inside && !inner {
                let i = ((yy * f.width + xx) * 4) as usize;
                f.rgba[i..i + 4].copy_from_slice(&c);
            }
        }
    }
}

// ================= Pro-audio DSP + ducking =================

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
pub struct ProAudio {
    pub enabled: bool,
    pub gain_db: f32, // -30..+30
    pub gate_threshold_db: f32,
    pub gate_attack_ms: f32,
    pub gate_hold_ms: f32,
    pub gate_release_ms: f32,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    pub limiter_ceiling_db: f32,
    pub eq_low_db: f32,
    pub eq_mid_db: f32,
    pub eq_high_db: f32,
    pub ducking_enabled: bool,
    pub ducking_amount_db: f32, // how much desktop ducks under mic
    pub ducking_threshold_db: f32,
}
impl Default for ProAudio {
    fn default() -> Self {
        Self {
            enabled: false,
            gain_db: 0.0,
            gate_threshold_db: -45.0,
            gate_attack_ms: 2.0,
            gate_hold_ms: 120.0,
            gate_release_ms: 180.0,
            comp_threshold_db: -18.0,
            comp_ratio: 3.0,
            comp_attack_ms: 10.0,
            comp_release_ms: 160.0,
            comp_makeup_db: 3.0,
            limiter_ceiling_db: -1.5,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            ducking_enabled: false,
            ducking_amount_db: -12.0,
            ducking_threshold_db: -35.0,
        }
    }
}

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}
pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1e-9).log10()
}

#[derive(Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: [f32; 2],
    x2: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
}
impl Biquad {
    fn peaking(freq: f32, q: f32, gain_db: f32, sr: f32) -> Self {
        let a = db_to_lin(gain_db / 2.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let alpha = w0.sin() / (2.0 * q);
        let (b0, b1, b2) = (1.0 + alpha * a, -2.0 * w0.cos(), 1.0 - alpha * a);
        let (a0, a1, a2) = (1.0 + alpha / a, -2.0 * w0.cos(), 1.0 - alpha / a);
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            ..Default::default()
        }
    }
    fn shelf(freq: f32, gain_db: f32, sr: f32, low: bool) -> Self {
        let a = db_to_lin(gain_db / 2.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let alpha = w0.sin() / 2.0 * (2.0f32).sqrt();
        let (cw, sq) = (w0.cos(), 2.0 * a.sqrt() * alpha);
        let (b0, b1, b2, a0, a1, a2) = if low {
            (
                a * ((a + 1.0) - (a - 1.0) * cw + sq),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                a * ((a + 1.0) - (a - 1.0) * cw - sq),
                (a + 1.0) + (a - 1.0) * cw + sq,
                -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                (a + 1.0) + (a - 1.0) * cw - sq,
            )
        } else {
            (
                a * ((a + 1.0) + (a - 1.0) * cw + sq),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                a * ((a + 1.0) + (a - 1.0) * cw - sq),
                (a + 1.0) - (a - 1.0) * cw + sq,
                2.0 * ((a - 1.0) - (a + 1.0) * cw),
                (a + 1.0) - (a - 1.0) * cw - sq,
            )
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            ..Default::default()
        }
    }
    fn process(&mut self, x: f32, ch: usize) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1[ch] + self.b2 * self.x2[ch]
            - self.a1 * self.y1[ch]
            - self.a2 * self.y2[ch];
        self.x2[ch] = self.x1[ch];
        self.x1[ch] = x;
        self.y2[ch] = self.y1[ch];
        self.y1[ch] = y;
        y
    }
}

/// Stateful pro-audio chain for one stereo bus + sidechain ducking of
/// the desktop bus under the mic bus. Own DSP from textbook formulas.
pub struct ProChain {
    pub cfg: ProAudio,
    gate_env: f32,
    gate_hold_left: usize,
    comp_env: f32,
    pub gain_reduction_db: f32,
    duck_gain: f32,
    eq_low: Biquad,
    eq_mid: Biquad,
    eq_high: Biquad,
    eq_cfg: (f32, f32, f32),
}
impl ProChain {
    pub fn new(cfg: ProAudio) -> Self {
        Self {
            cfg,
            gate_env: 0.0,
            gate_hold_left: 0,
            comp_env: 0.0,
            gain_reduction_db: 0.0,
            duck_gain: 1.0,
            eq_low: Biquad::shelf(120.0, cfg.eq_low_db, 48000.0, true),
            eq_mid: Biquad::peaking(1000.0, 0.9, cfg.eq_mid_db, 48000.0),
            eq_high: Biquad::shelf(6000.0, cfg.eq_high_db, 48000.0, false),
            eq_cfg: (cfg.eq_low_db, cfg.eq_mid_db, cfg.eq_high_db),
        }
    }
    fn refresh_eq(&mut self) {
        let now = (self.cfg.eq_low_db, self.cfg.eq_mid_db, self.cfg.eq_high_db);
        if now != self.eq_cfg {
            self.eq_low = Biquad::shelf(120.0, now.0, 48000.0, true);
            self.eq_mid = Biquad::peaking(1000.0, 0.9, now.1, 48000.0);
            self.eq_high = Biquad::shelf(6000.0, now.2, 48000.0, false);
            self.eq_cfg = now;
        }
    }
    /// Process mic bus in place: gain -> gate -> EQ -> compressor ->
    /// limiter. Returns mic peak (for ducking sidechain).
    pub fn process_mic(&mut self, pcm: &mut [f32]) -> f32 {
        if !self.cfg.enabled {
            return pcm.iter().fold(0f32, |a, s| a.max(s.abs()));
        }
        self.refresh_eq();
        let cfg = self.cfg;
        let gain = db_to_lin(cfg.gain_db.clamp(-30.0, 30.0));
        let gate_thr = db_to_lin(cfg.gate_threshold_db);
        let comp_thr = db_to_lin(cfg.comp_threshold_db);
        let makeup = db_to_lin(cfg.comp_makeup_db);
        let ceiling = db_to_lin(cfg.limiter_ceiling_db.min(0.0));
        let atk = 1.0 - (-1.0 / (cfg.comp_attack_ms.max(0.1) * 48.0)).exp();
        let rel = 1.0 - (-1.0 / (cfg.comp_release_ms.max(1.0) * 48.0)).exp();
        let gate_rel = 1.0 - (-1.0 / (cfg.gate_release_ms.max(1.0) * 48.0)).exp();
        let mut peak = 0f32;
        let mut gr = 0f32;
        for frame in pcm.chunks_exact_mut(2) {
            let level = frame[0].abs().max(frame[1].abs()) * gain;
            // gate envelope with hold
            if level > gate_thr {
                self.gate_env = 1.0;
                self.gate_hold_left = (cfg.gate_hold_ms * 48.0) as usize;
            } else if self.gate_hold_left > 0 {
                self.gate_hold_left -= 1;
            } else {
                self.gate_env += (0.0 - self.gate_env) * gate_rel;
            }
            // compressor envelope
            let coeff = if level > self.comp_env { atk } else { rel };
            self.comp_env += (level - self.comp_env) * coeff;
            let comp_gain = if self.comp_env > comp_thr && cfg.comp_ratio > 1.0 {
                let over_db = lin_to_db(self.comp_env / comp_thr);
                let reduced = over_db * (1.0 - 1.0 / cfg.comp_ratio);
                gr = gr.max(reduced);
                db_to_lin(-reduced) * makeup
            } else {
                makeup
            };
            for (ch, s) in frame.iter_mut().enumerate() {
                let mut v = *s * gain * self.gate_env;
                v = self.eq_low.process(v, ch);
                v = self.eq_mid.process(v, ch);
                v = self.eq_high.process(v, ch);
                v *= comp_gain;
                // soft limiter to ceiling
                if v.abs() > ceiling {
                    v = ceiling * (v / ceiling).tanh();
                }
                *s = v.clamp(-1.0, 1.0);
                peak = peak.max(s.abs());
            }
        }
        self.gain_reduction_db = gr;
        peak
    }
    /// Duck desktop bus when mic sidechain peak exceeds threshold.
    pub fn duck_desktop(&mut self, desktop: &mut [f32], mic_peak: f32) {
        if !self.cfg.ducking_enabled {
            self.duck_gain = 1.0;
            return;
        }
        let target = if lin_to_db(mic_peak) > self.cfg.ducking_threshold_db {
            db_to_lin(self.cfg.ducking_amount_db.min(0.0))
        } else {
            1.0
        };
        // smooth ~80 ms
        let coeff = 1.0f32 - (-1.0f32 / (80.0 * 48.0)).exp();
        for frame in desktop.chunks_exact_mut(2) {
            self.duck_gain += (target - self.duck_gain) * coeff;
            frame[0] *= self.duck_gain;
            frame[1] *= self.duck_gain;
        }
    }
    pub fn duck_gain_db(&self) -> f32 {
        lin_to_db(self.duck_gain)
    }
}

// ================= ReaStream DAW receiver (UDP) =================
// Cockos ReaStream packet format is not publicly documented; this
// receiver accepts ReaStream-style UDP broadcast on the reference
// port and decodes the widely-observed layout used by compatible
// senders (identifier string + float32 interleaved samples) plus raw
// float32/int16 PCM fallback. Documented honestly in UI/audit.

pub const REASTREAM_PORT: u16 = 58775;

pub fn parse_reastream_packet(data: &[u8], identifier: &str) -> Option<Vec<f32>> {
    if data.len() < 8 {
        return None;
    }
    // Observed layout: 32-byte identifier field, then u32 channels,
    // u32 sample rate, then f32 interleaved samples. Accept also a
    // bare identifier prefix.
    let mut offset = 0usize;
    if data.len() > 40 {
        let id_field = &data[..32];
        let id_text: String = id_field
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as char)
            .collect();
        if !identifier.is_empty() && !id_text.is_empty() && id_text != identifier {
            // identifier mismatch: not our stream (only when field is text)
            if id_text.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
                return None;
            }
        }
        if id_text.chars().all(|c| c.is_ascii_graphic() || c == ' ') && !id_text.is_empty() {
            offset = 40; // 32 id + channels + rate
        }
    }
    let payload = &data[offset..];
    if payload.len() % 4 == 0 && payload.len() >= 8 {
        let samples: Vec<f32> = payload
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        if samples.iter().all(|s| s.is_finite() && s.abs() <= 4.0) {
            return Some(samples);
        }
    }
    // int16 fallback
    if payload.len() % 2 == 0 && payload.len() >= 8 {
        return Some(
            payload
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes(c.try_into().unwrap()) as f32 / 32768.0)
                .collect(),
        );
    }
    None
}

pub struct ReaStreamReceiver {
    stop: Arc<AtomicBool>,
    pub packets: Arc<Mutex<u64>>,
    pub port: u16,
}
impl ReaStreamReceiver {
    pub fn start(
        port: u16,
        identifier: String,
        audio: crate::audio::SharedAudio,
    ) -> Result<Self, String> {
        let socket = std::net::UdpSocket::bind(("0.0.0.0", port))
            .map_err(|e| format!("ReaStream UDP bind {port} failed: {e}"))?;
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(200)))
            .ok();
        let port = socket.local_addr().map(|a| a.port()).unwrap_or(port);
        let stop = Arc::new(AtomicBool::new(false));
        let packets = Arc::new(Mutex::new(0u64));
        {
            let stop = stop.clone();
            let packets = packets.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 65536];
                while !stop.load(Ordering::SeqCst) {
                    match socket.recv(&mut buf) {
                        Ok(n) => {
                            if let Some(samples) = parse_reastream_packet(&buf[..n], &identifier) {
                                // normalize to stereo
                                let stereo: Vec<f32> = if samples.len() % 2 == 0 {
                                    samples
                                } else {
                                    samples.iter().flat_map(|s| [*s, *s]).collect()
                                };
                                crate::audio::push_reastream_audio(&audio, &stereo);
                                *packets.lock().unwrap() += 1;
                            }
                        }
                        Err(_) => continue,
                    }
                }
            });
        }
        Ok(Self {
            stop,
            packets,
            port,
        })
    }
    pub fn packets(&self) -> u64 {
        *self.packets.lock().unwrap()
    }
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

// ================= Replay buffer =================

#[derive(Clone)]
pub struct ReplaySample {
    pub video_avcc: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub keyframe: bool,
    pub audio_aac: Vec<Vec<u8>>,
    pub pts_ms: u64,
}

/// Circular buffer of encoded samples; save last N seconds as MP4.
pub struct ReplayBuffer {
    pub capacity_secs: u32,
    samples: VecDeque<ReplaySample>,
}
impl ReplayBuffer {
    pub fn new(capacity_secs: u32) -> Self {
        Self {
            capacity_secs: capacity_secs.clamp(5, 300),
            samples: VecDeque::new(),
        }
    }
    pub fn push(&mut self, sample: ReplaySample) {
        let newest = sample.pts_ms;
        self.samples.push_back(sample);
        let cutoff = newest.saturating_sub(self.capacity_secs as u64 * 1000);
        // keep from the last keyframe at/before cutoff for decodability
        while self.samples.len() > 2 {
            let front_pts = self.samples[0].pts_ms;
            let next_key = self.samples[1].keyframe;
            if front_pts < cutoff && next_key {
                self.samples.pop_front();
            } else if front_pts + 2000 < cutoff {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }
    pub fn push_audio(&mut self, aac: Vec<u8>, pts_ms: u64) {
        if aac.is_empty() {
            return;
        }
        // attach to latest sample if close, else standalone entry
        if let Some(last) = self.samples.back_mut() {
            if pts_ms.abs_diff(last.pts_ms) < 100 {
                last.audio_aac.push(aac);
                return;
            }
        }
        self.samples.push_back(ReplaySample {
            video_avcc: Vec::new(),
            sps: Vec::new(),
            pps: Vec::new(),
            keyframe: false,
            audio_aac: vec![aac],
            pts_ms,
        });
    }

    pub fn buffered_secs(&self) -> f32 {
        match (self.samples.front(), self.samples.back()) {
            (Some(a), Some(b)) => (b.pts_ms.saturating_sub(a.pts_ms)) as f32 / 1000.0,
            _ => 0.0,
        }
    }
    pub fn save_last(
        &self,
        secs: u32,
        path: &std::path::Path,
        width: u32,
        height: u32,
        fps: u32,
        asc: &[u8],
    ) -> Result<u64, String> {
        let last = self
            .samples
            .back()
            .ok_or("Replay buffer is empty (start streaming/recording first)")?;
        let cutoff = last.pts_ms.saturating_sub(secs as u64 * 1000);
        let start_idx = self
            .samples
            .iter()
            .position(|s| s.pts_ms >= cutoff && s.keyframe)
            .or_else(|| self.samples.iter().position(|s| s.keyframe))
            .ok_or("No keyframe in replay buffer yet")?;
        let first = &self.samples[start_idx];
        let spool = path.with_extension("mp4.spool");
        let mut muxer = crate::mp4::Mp4Muxer::new(
            spool,
            width,
            height,
            fps,
            first.sps.clone(),
            first.pps.clone(),
            asc.to_vec(),
            48000,
            2,
        )
        .map_err(|e| e.to_string())?;
        let base = first.pts_ms;
        let mut audio_pts = 0u64;
        for s in self.samples.iter().skip(start_idx) {
            muxer
                .add_video(&crate::mp4::Sample {
                    data: s.video_avcc.clone(),
                    pts_ms: s.pts_ms - base,
                    keyframe: s.keyframe,
                })
                .map_err(|e| e.to_string())?;
            for au in &s.audio_aac {
                muxer
                    .add_audio(&crate::mp4::Sample {
                        data: au.clone(),
                        pts_ms: audio_pts,
                        keyframe: true,
                    })
                    .map_err(|e| e.to_string())?;
                audio_pts += 1024 * 1000 / 48000;
            }
        }
        muxer
            .finalize(&path.to_path_buf())
            .map_err(|e| e.to_string())
    }
}

// ================= Auto-scene switcher =================

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct AutoSceneRule {
    pub window_contains: String,
    pub scene_name: String,
}
pub fn auto_scene_match<'a>(rules: &'a [AutoSceneRule], window_title: &str) -> Option<&'a str> {
    let title = window_title.to_ascii_lowercase();
    rules
        .iter()
        .find(|r| {
            !r.window_contains.trim().is_empty()
                && title.contains(&r.window_contains.trim().to_ascii_lowercase())
        })
        .map(|r| r.scene_name.as_str())
}

/// Foreground window title (Windows) / active window (X11 _NET_ACTIVE_WINDOW
/// is not read here; Linux returns empty and rules simply do not fire).
pub fn foreground_window_title() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 {
                return String::from_utf16_lossy(&buf[..n as usize]);
            }
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

// ================= Plugins =================
// Local plugins: folder plugins/<name>/plugin.json + overlay.html /
// theme.css / preset.json. No DLL/EXE, no path traversal, HTML is
// rendered through the isolated Browser Source engine.

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// overlay.html | theme.css | preset.json relative file
    #[serde(default)]
    pub entry: String,
    #[serde(default)]
    pub kind: String, // overlay | theme | preset
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub manifest: PluginManifest,
    pub dir: std::path::PathBuf,
    pub entry_path: std::path::PathBuf,
}

pub fn scan_plugins(dir: &std::path::Path) -> Result<Vec<PluginInfo>, String> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(out),
    };
    for entry in entries.flatten() {
        let pdir = entry.path();
        if !pdir.is_dir() {
            continue;
        }
        let manifest_path = pdir.join("plugin.json");
        let Ok(text) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let manifest: PluginManifest =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
        // sandbox: entry must stay inside the plugin folder, no binaries
        let entry_rel = if manifest.entry.is_empty() {
            "overlay.html".to_string()
        } else {
            manifest.entry.clone()
        };
        if entry_rel.contains("..")
            || entry_rel.starts_with('/')
            || entry_rel.contains(':')
            || entry_rel.to_ascii_lowercase().ends_with(".dll")
            || entry_rel.to_ascii_lowercase().ends_with(".exe")
        {
            return Err(format!(
                "Plugin {} rejected: entry must be a relative html/css/json inside its folder",
                manifest.name
            ));
        }
        let entry_path = pdir.join(&entry_rel);
        out.push(PluginInfo {
            manifest,
            dir: pdir,
            entry_path,
        });
    }
    out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    Ok(out)
}

/// Install the bundled example clock plugin (real, runs as overlay).
pub fn install_example_plugin(dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let pdir = dir.join("example-clock");
    std::fs::create_dir_all(&pdir).map_err(|e| e.to_string())?;
    std::fs::write(
        pdir.join("plugin.json"),
        r#"{"name":"Example Clock","version":"1.0.0","description":"Live clock overlay (example plugin)","entry":"overlay.html","kind":"overlay"}"#,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        pdir.join("overlay.html"),
        "<!doctype html><html><body style=\"margin:0;background:transparent;font-family:sans-serif\">\
         <div id=\"c\" style=\"color:#fff;font-size:64px;font-weight:700;text-shadow:0 2px 8px #000\"></div>\
         <script>function t(){document.getElementById('c').textContent=new Date().toLocaleTimeString()}t();setInterval(t,250)</script>\
         </body></html>",
    )
    .map_err(|e| e.to_string())?;
    Ok(pdir)
}

// ================= TTS =================

pub struct TtsQueue {
    tx: std::sync::mpsc::Sender<String>,
    pub spoken: Arc<Mutex<u64>>,
}
impl TtsQueue {
    /// Speak into the mix: synthesize to WAV (Windows SAPI via
    /// PowerShell System.Speech; Linux espeak-ng/espeak when present),
    /// decode and queue into the TTS audio channel.
    pub fn start(audio: crate::audio::SharedAudio) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let spoken = Arc::new(Mutex::new(0u64));
        {
            let spoken = spoken.clone();
            std::thread::spawn(move || {
                while let Ok(text) = rx.recv() {
                    match synthesize_tts_wav(&text) {
                        Ok(wav) => {
                            if let Ok(samples) = crate::audio::parse_wav(&wav) {
                                crate::audio::push_tts_audio(&audio, &samples);
                                *spoken.lock().unwrap() += 1;
                            }
                        }
                        Err(_) => {
                            // honest failure: no fake voice; UI shows
                            // TTS unavailable when synth returns Err
                        }
                    }
                }
            });
        }
        Self { tx, spoken }
    }
    pub fn speak(&self, text: &str) {
        let clean: String = text.chars().take(220).collect();
        if !clean.trim().is_empty() {
            let _ = self.tx.send(clean);
        }
    }
}

pub fn tts_available() -> bool {
    #[cfg(windows)]
    {
        true // SAPI ships with Windows
    }
    #[cfg(not(windows))]
    {
        ["espeak-ng", "espeak"].iter().any(|b| {
            std::process::Command::new("which")
                .arg(b)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        })
    }
}

pub fn synthesize_tts_wav(text: &str) -> Result<Vec<u8>, String> {
    let tmp = std::env::temp_dir().join(format!("adistudio-tts-{}.wav", std::process::id()));
    #[cfg(windows)]
    {
        // Windows SAPI through the built-in System.Speech assembly.
        // Text travels via a temp file, never interpolated into code.
        let txt = std::env::temp_dir().join(format!("adistudio-tts-{}.txt", std::process::id()));
        std::fs::write(&txt, text).map_err(|e| e.to_string())?;
        let script = format!(
            "Add-Type -AssemblyName System.Speech; \
             $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $s.SetOutputToWaveFile('{}'); \
             $s.Speak([IO.File]::ReadAllText('{}')); $s.Dispose()",
            tmp.display(),
            txt.display()
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|e| format!("SAPI launch failed: {e}"))?;
        let _ = std::fs::remove_file(&txt);
        if !out.status.success() {
            return Err(format!(
                "SAPI failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
    }
    #[cfg(not(windows))]
    {
        let mut done = false;
        for bin in ["espeak-ng", "espeak"] {
            if let Ok(out) = std::process::Command::new(bin)
                .args(["-w", &tmp.display().to_string(), text])
                .output()
            {
                if out.status.success() {
                    done = true;
                    break;
                }
            }
        }
        if !done {
            return Err("No TTS engine (install espeak-ng; Windows uses built-in SAPI)".into());
        }
    }
    let wav = std::fs::read(&tmp).map_err(|e| format!("TTS output missing: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    Ok(wav)
}

// ================= Pin comment + viewer list + CSS presets =================

#[derive(Default, Clone)]
pub struct LiveExtras {
    pub pinned: Option<(String, String)>, // user, text (local pin)
    pub viewers_seen: Vec<String>,        // up to 20 recent join names
}
impl LiveExtras {
    pub fn observe(&mut self, kind: &str, user: &str) {
        if (kind == "join" || kind == "chat") && !user.is_empty() {
            if let Some(pos) = self.viewers_seen.iter().position(|u| u == user) {
                self.viewers_seen.remove(pos);
            }
            self.viewers_seen.push(user.to_string());
            while self.viewers_seen.len() > 20 {
                self.viewers_seen.remove(0);
            }
        }
    }
    pub fn pin(&mut self, user: &str, text: &str) {
        self.pinned = Some((user.to_string(), text.to_string()));
    }
    pub fn unpin(&mut self) {
        self.pinned = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum CssPreset {
    #[default]
    Default,
    ComicPop,
    RoyalGold,
    SignalHud,
}
impl CssPreset {
    pub fn all() -> [CssPreset; 4] {
        [
            CssPreset::Default,
            CssPreset::ComicPop,
            CssPreset::RoyalGold,
            CssPreset::SignalHud,
        ]
    }
    pub fn label(self) -> &'static str {
        match self {
            CssPreset::Default => "Default",
            CssPreset::ComicPop => "Comic Pop",
            CssPreset::RoyalGold => "Royal Gold",
            CssPreset::SignalHud => "Signal HUD",
        }
    }
    /// (card bg, name color, text color, accent) RGBA
    pub fn colors(self) -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
        match self {
            CssPreset::Default => (
                [22, 27, 38, 220],
                [147, 197, 253, 255],
                [226, 232, 240, 255],
                [37, 99, 235, 255],
            ),
            CssPreset::ComicPop => (
                [255, 241, 118, 235],
                [213, 0, 249, 255],
                [33, 33, 33, 255],
                [255, 64, 129, 255],
            ),
            CssPreset::RoyalGold => (
                [32, 26, 12, 230],
                [250, 204, 21, 255],
                [254, 243, 199, 255],
                [217, 119, 6, 255],
            ),
            CssPreset::SignalHud => (
                [4, 20, 24, 215],
                [45, 212, 191, 255],
                [204, 251, 241, 255],
                [20, 184, 166, 255],
            ),
        }
    }
    /// CSS variables for browser/chatbox widgets using this preset.
    pub fn css(self) -> String {
        let (bg, name, text, accent) = self.colors();
        let rgba = |c: [u8; 4]| {
            format!(
                "rgba({},{},{},{:.2})",
                c[0],
                c[1],
                c[2],
                c[3] as f32 / 255.0
            )
        };
        format!(
            ":root{{--adi-card:{};--adi-name:{};--adi-text:{};--adi-accent:{}}}\
             .adi-chat{{background:var(--adi-card);border-left:4px solid var(--adi-accent);\
             padding:6px 10px;margin:4px 0;border-radius:8px;font-family:sans-serif}}\
             .adi-name{{color:var(--adi-name);font-weight:700}}\
             .adi-text{{color:var(--adi-text)}}",
            rgba(bg),
            rgba(name),
            rgba(text),
            rgba(accent)
        )
    }
}

// Chatbox/counter live snapshot shared with the compositor.
#[derive(Default, Clone)]
pub struct LiveSnapshot {
    pub chat: Vec<(String, String)>, // user, text (latest last)
    pub viewers: u64,
    pub likes: u64,
    pub gifts: u64,
    pub pinned: Option<(String, String)>,
    pub counter_value: i64,
    pub counter_label: String,
    pub timer_started: Option<std::time::Instant>,
    pub timer_label: String,
}
static LIVE_SNAPSHOT: Mutex<Option<LiveSnapshot>> = Mutex::new(None);
pub fn set_live_snapshot(snap: LiveSnapshot) {
    *LIVE_SNAPSHOT.lock().unwrap() = Some(snap);
}
pub fn live_snapshot() -> LiveSnapshot {
    LIVE_SNAPSHOT.lock().unwrap().clone().unwrap_or_default()
}

// ================= Import OBS / Streamlabs / .ttls =================

fn obs_color(v: i64) -> [u8; 3] {
    // OBS colors are ABGR integers
    [
        (v & 0xff) as u8,
        ((v >> 8) & 0xff) as u8,
        ((v >> 16) & 0xff) as u8,
    ]
}

fn map_source_type(t: &str) -> Option<SourceKind> {
    let t = t.to_ascii_lowercase();
    Some(match t.as_str() {
        "color_source" | "color_source_v2" | "color_source_v3" | "color" => SourceKind::Color,
        "text_gdiplus" | "text_gdiplus_v2" | "text_ft2_source" | "text" => SourceKind::Text,
        "image_source" | "image" => SourceKind::Image,
        "slideshow" | "image_slideshow" => SourceKind::ImageSlideshow,
        "monitor_capture" | "display_capture" | "screen_capture" => SourceKind::DisplayCapture,
        "window_capture" => SourceKind::WindowCapture,
        "game_capture" => SourceKind::GameCapture,
        "dshow_input" | "video_capture_device" | "v4l2_input" | "av_capture_input" => {
            SourceKind::Camera
        }
        "ffmpeg_source" | "media_source" | "vlc_source" => SourceKind::Media,
        "browser_source" | "browser" => SourceKind::Browser,
        "scene" => SourceKind::NestedScene,
        "group" => SourceKind::Group,
        _ => return None,
    })
}

fn apply_settings(src: &mut Source, settings: &serde_json::Value) {
    if let Some(c) = settings.get("color").and_then(|v| v.as_i64()) {
        src.color = obs_color(c);
    }
    if let Some(t) = settings.get("text").and_then(|v| v.as_str()) {
        src.text = t.to_string();
    }
    if let Some(f) = settings.get("file").and_then(|v| v.as_str()) {
        src.image_path = f.to_string();
        src.media_path = f.to_string();
    }
    if let Some(u) = settings.get("url").and_then(|v| v.as_str()) {
        src.image_path = u.to_string(); // browser URL stored here like main UI
    }
    if let Some(w) = settings.get("window").and_then(|v| v.as_str()) {
        src.device_name = w.to_string();
    }
}

/// Import an OBS scene-collection JSON (sources[] with id/settings,
/// scene sources carry settings.items[] with pos/scale/crop).
/// Canvas assumed 1920x1080 unless collection carries base dims.
pub fn import_obs(json: &str, next_id: &mut u64) -> Result<Vec<Scene>, String> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("OBS JSON parse: {e}"))?;
    let sources = root
        .get("sources")
        .and_then(|v| v.as_array())
        .ok_or("OBS collection has no sources[]")?;
    let canvas_w = root
        .get("base_width")
        .and_then(|v| v.as_f64())
        .unwrap_or(1920.0);
    let canvas_h = root
        .get("base_height")
        .and_then(|v| v.as_f64())
        .unwrap_or(1080.0);
    let mut by_name: HashMap<String, Source> = HashMap::new();
    let mut scene_defs: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
    for entry in sources {
        let id = entry.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Source")
            .to_string();
        let settings = entry.get("settings").cloned().unwrap_or_default();
        if id == "scene" {
            let items = settings
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            scene_defs.push((name, items));
            continue;
        }
        let Some(kind) = map_source_type(id) else {
            continue;
        };
        *next_id += 1;
        let mut src = Source::new(*next_id, kind, *next_id as usize);
        src.name = name.clone();
        apply_settings(&mut src, &settings);
        by_name.insert(name, src);
    }
    if scene_defs.is_empty() {
        return Err("OBS collection has no scenes".into());
    }
    let mut scenes = Vec::new();
    for (name, items) in scene_defs {
        let mut scene = Scene {
            name,
            sources: Vec::new(),
        };
        for item in items {
            let item_name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let Some(base) = by_name.get(item_name) else {
                continue;
            };
            let mut src = base.clone();
            *next_id += 1;
            src.id = *next_id;
            let pos = item.get("pos");
            let scale = item.get("scale");
            let px = pos
                .and_then(|p| p.get("x"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let py = pos
                .and_then(|p| p.get("y"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let sx = scale
                .and_then(|s| s.get("x"))
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0);
            let sy = scale
                .and_then(|s| s.get("y"))
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0);
            src.x = (px / canvas_w) as f32;
            src.y = (py / canvas_h) as f32;
            // bounds when present, else scale of a nominal full-canvas source
            if let Some(bounds) = item.get("bounds") {
                let bw = bounds.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let bh = bounds.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if bw > 0.0 && bh > 0.0 {
                    src.w = (bw / canvas_w) as f32;
                    src.h = (bh / canvas_h) as f32;
                }
            } else {
                src.w = sx as f32;
                src.h = sy as f32;
            }
            src.visible = item
                .get("visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            src.locked = item
                .get("locked")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            scene.sources.push(src);
        }
        scenes.push(scene);
    }
    Ok(scenes)
}

/// Import Streamlabs Desktop scene-collection JSON (schemaVersion 4:
/// sources with type/settings, scenes with sceneItems sourceId +
/// transform position/scale/crop).
pub fn import_streamlabs(json: &str, next_id: &mut u64) -> Result<Vec<Scene>, String> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Streamlabs JSON parse: {e}"))?;
    // Streamlabs exports nest under "data" in some versions
    let root = root.get("data").cloned().unwrap_or(root);
    let sources = root
        .get("sources")
        .and_then(|v| v.as_array())
        .ok_or("Streamlabs collection has no sources[]")?;
    let mut by_id: HashMap<String, Source> = HashMap::new();
    for entry in sources {
        let sid = entry.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let t = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let Some(kind) = map_source_type(t) else {
            continue;
        };
        *next_id += 1;
        let mut src = Source::new(*next_id, kind, *next_id as usize);
        src.name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Source")
            .to_string();
        if let Some(settings) = entry.get("settings") {
            apply_settings(&mut src, settings);
        }
        by_id.insert(sid.to_string(), src);
    }
    let scenes_json = root
        .get("scenes")
        .and_then(|v| v.as_array())
        .ok_or("Streamlabs collection has no scenes[]")?;
    let mut scenes = Vec::new();
    for s in scenes_json {
        let mut scene = Scene {
            name: s
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Scene")
                .to_string(),
            sources: Vec::new(),
        };
        let items = s
            .get("sceneItems")
            .or_else(|| s.get("nodes"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for item in items {
            let sid = item.get("sourceId").and_then(|v| v.as_str()).unwrap_or("");
            let Some(base) = by_id.get(sid) else { continue };
            let mut src = base.clone();
            *next_id += 1;
            src.id = *next_id;
            if let Some(tr) = item.get("transform") {
                let px = tr
                    .get("position")
                    .and_then(|p| p.get("x"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let py = tr
                    .get("position")
                    .and_then(|p| p.get("y"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let sx = tr
                    .get("scale")
                    .and_then(|p| p.get("x"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                let sy = tr
                    .get("scale")
                    .and_then(|p| p.get("y"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                src.x = (px / 1920.0) as f32;
                src.y = (py / 1080.0) as f32;
                src.w = sx as f32;
                src.h = sy as f32;
            }
            src.visible = item
                .get("visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            scene.sources.push(src);
        }
        scenes.push(scene);
    }
    if scenes.is_empty() {
        return Err("Streamlabs collection has no scenes".into());
    }
    Ok(scenes)
}

/// .ttls portable bundle: JSON {format:"ttls", scenes:[...], media:[...]}
/// as produced by the reference family. AdiStudio scenes deserialize
/// directly when present; otherwise fall back to OBS mapping.
pub fn import_ttls(json: &str, next_id: &mut u64) -> Result<Vec<Scene>, String> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!(".ttls parse: {e}"))?;
    if let Some(scenes) = root.get("scenes") {
        if let Ok(parsed) = serde_json::from_value::<Vec<Scene>>(scenes.clone()) {
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
    }
    if let Some(profile) = root.get("profile") {
        if let Ok(p) = serde_json::from_value::<Profile>(profile.clone()) {
            return Ok(p.scenes);
        }
    }
    import_obs(json, next_id).or_else(|_| import_streamlabs(json, next_id))
}

/// Detect + import any supported collection file by content.
pub fn import_collection(path: &str, next_id: &mut u64) -> Result<(Vec<Scene>, String), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Read {path}: {e}"))?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".ttls") {
        return Ok((import_ttls(&text, next_id)?, ".ttls bundle".into()));
    }
    // Streamlabs carries schemaVersion; OBS carries sources with id=scene
    if text.contains("\"schemaVersion\"") {
        if let Ok(s) = import_streamlabs(&text, next_id) {
            return Ok((s, "Streamlabs".into()));
        }
    }
    if let Ok(s) = import_obs(&text, next_id) {
        return Ok((s, "OBS".into()));
    }
    if let Ok(s) = import_streamlabs(&text, next_id) {
        return Ok((s, "Streamlabs".into()));
    }
    import_ttls(&text, next_id).map(|s| (s, ".ttls/JSON".into()))
}

// ================= Mobile cast: scrcpy / AirPlay =================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CastKind {
    AndroidUsb,
    AndroidWifi,
    IphoneUsb,
    IphoneAirPlay,
}
impl CastKind {
    pub fn label(self) -> &'static str {
        match self {
            CastKind::AndroidUsb => "Android USB (scrcpy)",
            CastKind::AndroidWifi => "Android Wi-Fi (scrcpy)",
            CastKind::IphoneUsb => "iPhone USB",
            CastKind::IphoneAirPlay => "iPhone AirPlay",
        }
    }
}

fn find_binary(names: &[&str]) -> Option<String> {
    for name in names {
        #[cfg(windows)]
        let exe = format!("{name}.exe");
        #[cfg(not(windows))]
        let exe = name.to_string();
        // next to AdiStudio first (bundled), then PATH
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                let cand = dir.join(&exe);
                if cand.exists() {
                    return Some(cand.display().to_string());
                }
                let cand2 = dir.join("tools").join(&exe);
                if cand2.exists() {
                    return Some(cand2.display().to_string());
                }
            }
        }
        if std::process::Command::new(&exe)
            .arg("--version")
            .output()
            .map(|o| o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty())
            .unwrap_or(false)
        {
            return Some(exe);
        }
    }
    None
}

pub fn scrcpy_available() -> Option<String> {
    find_binary(&["scrcpy"])
}
pub fn airplay_receiver_available() -> Option<String> {
    // UxPlay is GPL-3.0: never bundled into AdiStudio; only launched
    // when the user installed it themselves. Same for RPiPlay (GPL).
    find_binary(&["uxplay", "rpiplay"])
}

/// Launch phone cast. scrcpy (Apache-2.0) opens its own window which
/// AdiStudio then captures as a Window/Game source; audio forwards
/// through scrcpy to the desktop output. Returns guidance text.
pub fn launch_cast(kind: CastKind, wifi_addr: &str) -> Result<String, String> {
    match kind {
        CastKind::AndroidUsb | CastKind::AndroidWifi => {
            let scrcpy = scrcpy_available().ok_or(
                "scrcpy not found. Install scrcpy (Apache-2.0, github.com/Genymobile/scrcpy) \
                 or place scrcpy.exe next to AdiStudio, enable USB debugging on the phone, then retry.",
            )?;
            let mut cmd = std::process::Command::new(&scrcpy);
            cmd.args([
                "--window-title",
                "AdiStudio Phone Cast",
                "--audio-source=output",
                "--stay-awake",
            ]);
            if kind == CastKind::AndroidWifi {
                if wifi_addr.trim().is_empty() {
                    return Err("Enter the phone IP:port for Wi-Fi cast (adb tcpip first)".into());
                }
                cmd.arg(format!("--tcpip={}", wifi_addr.trim()));
            }
            cmd.spawn()
                .map_err(|e| format!("scrcpy launch failed: {e}"))?;
            Ok(
                "scrcpy window opened. Add it as Window Capture / Game Capture source; \
                phone audio plays to desktop output and is captured by Desktop Audio."
                    .into(),
            )
        }
        CastKind::IphoneAirPlay => {
            let rx = airplay_receiver_available().ok_or(
                "No AirPlay receiver found. AirPlay receivers (UxPlay/RPiPlay) are GPL and \
                 cannot be bundled into AdiStudio; install UxPlay yourself, then retry. \
                 Or use Mobile Cast RTMP from a phone app.",
            )?;
            std::process::Command::new(&rx)
                .args(["-n", "AdiStudio"])
                .spawn()
                .map_err(|e| format!("AirPlay receiver launch failed: {e}"))?;
            Ok(
                "AirPlay receiver started as 'AdiStudio'. On iPhone: Control Center > \
                Screen Mirroring > AdiStudio. Capture its window as a source."
                    .into(),
            )
        }
        CastKind::IphoneUsb => Err(
            "iPhone USB mirroring needs Apple's proprietary usbmux/QuickTime protocol; \
             use AirPlay or Mobile Cast RTMP instead."
                .into(),
        ),
    }
}

// ================= Multi-guest + YouTube double =================

/// Local guest feed: guest publishes RTMP to AdiStudio ingest on a
/// guest port; shown as Guest source. Platform co-host invite is
/// attempted separately in platform.rs with honest errors.
pub const GUEST_RTMP_PORT: u16 = 1936;
pub fn guest_invite_text(pc_ip: &str) -> String {
    format!(
        "Guest: publish RTMP to rtmp://{pc_ip}:{GUEST_RTMP_PORT}/live/guest \
         (OBS/phone app, H.264+AAC). Your feed appears as the Guest source."
    )
}

pub fn youtube_rtmp_url() -> &'static str {
    "rtmp://a.rtmp.youtube.com/live2"
}
pub fn validate_youtube_key(key: &str) -> Result<(), String> {
    let k = key.trim();
    if k.len() < 10 || k.contains(char::is_whitespace) {
        return Err(
            "YouTube stream key looks invalid (copy it from YouTube Studio > Go Live)".into(),
        );
    }
    Ok(())
}

pub fn local_ip() -> String {
    // UDP connect trick, no traffic sent
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face_frame() -> Frame {
        // synthetic face: skin oval on dark bg with dark eye band
        let mut f = Frame::solid(320, 240, [16, 18, 28, 255]);
        for y in 0..240 {
            for x in 0..320 {
                let dx = (x as f32 - 160.0) / 62.0;
                let dy = (y as f32 - 118.0) / 82.0;
                if dx * dx + dy * dy < 1.0 {
                    let i = ((y * 320 + x) * 4) as usize;
                    f.rgba[i] = 222;
                    f.rgba[i + 1] = 172;
                    f.rgba[i + 2] = 138;
                }
            }
        }
        for y in 92..104 {
            for x in 118..202 {
                let i = ((y * 320 + x) * 4) as usize;
                f.rgba[i] = 40;
                f.rgba[i + 1] = 32;
                f.rgba[i + 2] = 30;
            }
        }
        f
    }

    #[test]
    fn face_detect_and_ar_styles() {
        let f = face_frame();
        let face = detect_face(&f).expect("synthetic face must be detected");
        assert!(face.w > 0.2 && face.h > 0.4, "{face:?}");
        for style in [
            FaceArStyle::Glow,
            FaceArStyle::Glasses,
            FaceArStyle::Sticker,
            FaceArStyle::Elongate,
        ] {
            let mut g = face_frame();
            let before = g.rgba.clone();
            assert!(apply_face_ar(&mut g, style).is_some());
            assert_ne!(before, g.rgba, "{style:?} must change pixels");
        }
        let blank = Frame::solid(320, 240, [16, 18, 28, 255]);
        assert!(detect_face(&blank).is_none());
    }

    #[test]
    fn pro_audio_gate_comp_limiter_ducking() {
        let cfg = ProAudio {
            enabled: true,
            ducking_enabled: true,
            ..Default::default()
        };
        let mut chain = ProChain::new(cfg);
        // loud mic sine -> compressor reduces, limiter caps at -1.5dB
        let mut mic: Vec<f32> = (0..48000)
            .flat_map(|i| {
                let s = (i as f32 * 0.05).sin() * 0.95;
                [s, s]
            })
            .collect();
        let peak = chain.process_mic(&mut mic);
        assert!(peak <= db_to_lin(-1.5) + 0.02, "peak {peak}");
        assert!(
            chain.gain_reduction_db > 1.0,
            "GR {}",
            chain.gain_reduction_db
        );
        // ducking: desktop 0.8 constant ducks under loud mic
        let mut desktop = vec![0.8f32; 48000 * 2];
        chain.duck_desktop(&mut desktop, 0.9);
        let tail = desktop[desktop.len() - 2];
        assert!(tail < 0.35, "ducked tail {tail}");
        assert!(chain.duck_gain_db() < -6.0);
        // gate: silence-ish noise below threshold is attenuated
        let mut quiet = vec![0.001f32; 48000 * 2];
        let qpeak = chain.process_mic(&mut quiet);
        assert!(qpeak < 0.001, "gate peak {qpeak}");
    }

    #[test]
    fn reastream_packet_parse() {
        let mut pkt = vec![0u8; 40];
        pkt[..7].copy_from_slice(b"ADI-DAW");
        pkt[32..36].copy_from_slice(&2u32.to_le_bytes());
        pkt[36..40].copy_from_slice(&48000u32.to_le_bytes());
        for s in [0.5f32, -0.5, 0.25, -0.25] {
            pkt.extend_from_slice(&s.to_le_bytes());
        }
        let got = parse_reastream_packet(&pkt, "ADI-DAW").unwrap();
        assert_eq!(got, vec![0.5, -0.5, 0.25, -0.25]);
        assert!(parse_reastream_packet(&pkt, "OTHER").is_none());
    }

    #[test]
    fn auto_scene_and_plugins_and_pin() {
        let rules = vec![AutoSceneRule {
            window_contains: "Roblox".into(),
            scene_name: "Game".into(),
        }];
        assert_eq!(auto_scene_match(&rules, "Roblox - Bloxburg"), Some("Game"));
        assert_eq!(auto_scene_match(&rules, "Chrome"), None);
        let dir = std::env::temp_dir().join(format!("adi-plugins-{}", std::process::id()));
        install_example_plugin(&dir).unwrap();
        let plugins = scan_plugins(&dir).unwrap();
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].manifest.name, "Example Clock");
        assert!(plugins[0].entry_path.exists());
        let mut extras = LiveExtras::default();
        for i in 0..25 {
            extras.observe("join", &format!("user{i}"));
        }
        assert_eq!(extras.viewers_seen.len(), 20);
        extras.pin("ani", "halo");
        assert_eq!(extras.pinned.as_ref().unwrap().0, "ani");
    }

    #[test]
    fn import_obs_streamlabs_ttls() {
        let obs = r#"{"sources":[
          {"id":"scene","name":"Main","settings":{"items":[
            {"name":"Cam","pos":{"x":960,"y":540},"scale":{"x":0.5,"y":0.5},"visible":true},
            {"name":"Title","pos":{"x":0,"y":900},"bounds":{"x":1920,"y":120}}]}},
          {"id":"dshow_input","name":"Cam","settings":{}},
          {"id":"text_gdiplus","name":"Title","settings":{"text":"Halo"}}
        ]}"#;
        let mut id = 100;
        let scenes = import_obs(obs, &mut id).unwrap();
        assert_eq!(scenes.len(), 1);
        assert_eq!(scenes[0].sources.len(), 2);
        assert!((scenes[0].sources[0].x - 0.5).abs() < 0.01);
        assert_eq!(scenes[0].sources[1].text, "Halo");

        let slobs = r#"{"schemaVersion":4,
          "sources":[{"id":"image_source_1","name":"Logo","type":"image_source","settings":{"file":"C:/logo.png"}}],
          "scenes":[{"name":"S1","sceneItems":[{"sourceId":"image_source_1","visible":true,
            "transform":{"position":{"x":192,"y":108},"scale":{"x":0.25,"y":0.25}}}]}]}"#;
        let scenes = import_streamlabs(slobs, &mut id).unwrap();
        assert_eq!(scenes[0].sources[0].image_path, "C:/logo.png");
        assert!((scenes[0].sources[0].x - 0.1).abs() < 0.01);

        let ttls = r#"{"format":"ttls","scenes":[{"name":"Bundled","sources":[]}]}"#;
        let scenes = import_ttls(ttls, &mut id).unwrap();
        assert_eq!(scenes[0].name, "Bundled");
    }

    #[test]
    #[ignore = "sandbox blocks UDP send (EPERM); run on a normal machine"]
    fn reastream_udp_loopback_into_mixer() {
        let audio = crate::audio::new_shared();
        let rx = ReaStreamReceiver::start(0, "TEST".into(), audio.clone()).unwrap();
        let port = rx.port;
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut pkt = Vec::new();
        let mut id = [0u8; 32];
        id[..4].copy_from_slice(b"TEST");
        pkt.extend_from_slice(&id);
        pkt.extend_from_slice(&2u32.to_le_bytes());
        pkt.extend_from_slice(&48000u32.to_le_bytes());
        for _ in 0..480 {
            pkt.extend_from_slice(&0.5f32.to_le_bytes());
            pkt.extend_from_slice(&0.5f32.to_le_bytes());
        }
        sock.send_to(&pkt, ("127.0.0.1", port)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(rx.packets() >= 1);
        let peak = audio.lock().unwrap().reastream.peak;
        assert!(peak > 0.4, "peak {peak}");
        rx.stop();
    }

    #[test]
    fn tts_synth_or_honest_unavailable() {
        match synthesize_tts_wav("AdiStudio test") {
            Ok(wav) => {
                let pcm = crate::audio::parse_wav(&wav).unwrap();
                assert!(!pcm.is_empty());
            }
            Err(e) => {
                // no SAPI/espeak on this machine: honest error, no fake audio
                assert!(!e.is_empty());
                assert!(!tts_available() || cfg!(windows));
            }
        }
    }

    #[test]
    fn css_presets_and_youtube() {
        for p in CssPreset::all() {
            assert!(p.css().contains("--adi-accent"));
        }
        assert!(validate_youtube_key("abcd-efgh-ijkl-mnop").is_ok());
        assert!(validate_youtube_key("short").is_err());
    }
}
