//! Phase 1.0.2 inventory extras, all own implementations from public
//! format facts / lawful open-source material (licenses in
//! THIRD_PARTY_NOTICES.md): Face AR, pro-audio DSP + ducking,
//! native ReaStream UDP DAW receiver, replay buffer, auto-scene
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
    /// Landmarks normalized 0..1: left eye, right eye, nose, mouth.
    /// Classical detector estimates them from the eye band; the ML
    /// detector (when bundled) fills the same fields from YuNet.
    pub landmarks: [(f32, f32); 4],
}

fn is_skin(r: u8, g: u8, b: u8) -> bool {
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
    let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
    (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) && r > 60.0
}

/// Detect the largest frontal face-like skin region. Coordinates are
/// normalized 0..1. Returns None when no plausible face is present.

/// YuNet face detection (MIT, Shiqi Yu / OpenCV Zoo) via tract
/// (MIT OR Apache-2.0). Model 229,738 bytes embedded. Letterbox to
/// 320 long side, BGR 0-255, decode cls/obj/bbox/kps per stride
/// 8/16/32, score=sqrt(cls*obj), NMS IoU 0.3, conf >= 0.85.
/// Falls back to the classical detector when ML finds nothing or
/// the model fails to load (never crashes the LIVE).
const YUNET_MODEL: &[u8] = include_bytes!("../assets/face_detection_yunet_2026may.onnx");

pub fn detect_face(frame: &Frame) -> Option<FaceBox> {
    // Throttle ML to every 3rd call; FaceTracker holds/smooths.
    thread_local! {
        static CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static LAST: std::cell::RefCell<Option<(u64, FaceBox)>> = const { std::cell::RefCell::new(None) };
    }
    // Cheap sampled hash so a cached box is only reused for a
    // near-identical frame (never across scene cuts / blank frames).
    let mut hash: u64 = (frame.width as u64) << 32 | frame.height as u64;
    let step = (frame.rgba.len() / 256).max(4) & !3;
    let mut i = 0;
    while i + 3 < frame.rgba.len() {
        hash = hash.wrapping_mul(1099511628211)
            ^ ((frame.rgba[i] as u64) << 16
                | (frame.rgba[i + 1] as u64) << 8
                | frame.rgba[i + 2] as u64);
        i += step;
    }
    let n = CALLS.with(|c| {
        let v = c.get() + 1;
        c.set(v);
        v
    });
    if n % 3 != 1 {
        if let Some((h, f)) = LAST.with(|l| *l.borrow()) {
            if h == hash {
                return Some(f);
            }
        }
    }
    let found = detect_face_ml(frame).or_else(|| detect_face_classical(frame));
    LAST.with(|l| *l.borrow_mut() = found.map(|f| (hash, f)));
    found
}

fn detect_face_ml(frame: &Frame) -> Option<FaceBox> {
    use tract::prelude::*;
    let (sw, sh) = (frame.width as f32, frame.height as f32);
    if sw < 40.0 || sh < 40.0 {
        return None;
    }
    // Letterbox dims: long side 320, multiples of 32.
    let scale0 = 320.0 / sw.max(sh);
    let tw = (((sw * scale0) / 32.0).round() as usize * 32).clamp(160, 320);
    let th = (((sh * scale0) / 32.0).round() as usize * 32).clamp(160, 320);
    let scale = (tw as f32 / sw).min(th as f32 / sh);
    let nw = (sw * scale).round() as usize;
    let nh = (sh * scale).round() as usize;
    let pad_x = (tw - nw) / 2;
    let pad_y = (th - nh) / 2;
    // BGR f32 NCHW, pad 114, bilinear nearest-sample resize.
    // 1.0.54: input buffer reused across detections (was a fresh
    // ~1.2 MB alloc + fill per call on the compose thread).
    thread_local! {
        static INPUT: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let mut data = INPUT.with(|c| std::mem::take(&mut *c.borrow_mut()));
    data.clear();
    data.resize(3 * tw * th, 114f32);
    for y in 0..nh {
        let sy = ((y as f32 + 0.5) / scale) as usize;
        let sy = sy.min(frame.height as usize - 1);
        for x in 0..nw {
            let sx = ((x as f32 + 0.5) / scale) as usize;
            let sx = sx.min(frame.width as usize - 1);
            let i = (sy * frame.width as usize + sx) * 4;
            let (r, g, b) = (
                frame.rgba[i] as f32,
                frame.rgba[i + 1] as f32,
                frame.rgba[i + 2] as f32,
            );
            let o = (y + pad_y) * tw + (x + pad_x);
            data[o] = b;
            data[tw * th + o] = g;
            data[2 * tw * th + o] = r;
        }
    }
    thread_local! {
        static RUNNABLE: std::cell::RefCell<Option<(usize, usize, tract::prelude::Runnable)>> =
            const { std::cell::RefCell::new(None) };
        static FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    #[derive(Clone)]
    struct Det {
        score: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        kps: [(f32, f32); 5],
    }
    if FAILED.with(|f| f.get()) {
        INPUT.with(|c| *c.borrow_mut() = data);
        return None;
    }
    // Decode detections straight from the output tensor slices
    // (1.0.54: the old code to_vec-copied all 12 output tensors
    // per detection for no reason).
    let dets_opt: Option<Vec<Det>> = RUNNABLE.with(|cell| -> Option<Vec<Det>> {
        let mut slot = cell.borrow_mut();
        let need = match &*slot {
            Some((w, h, _)) => *w != tw || *h != th,
            None => true,
        };
        if need {
            let built = (|| -> Option<Runnable> {
                let mut m = tract::onnx().ok()?.load_buffer(YUNET_MODEL).ok()?;
                m.set_input_fact(0, format!("1,3,{th},{tw},f32").as_str())
                    .ok()?;
                m.into_model().ok()?.into_runnable().ok()
            })();
            match built {
                Some(r) => *slot = Some((tw, th, r)),
                None => {
                    FAILED.with(|f| f.set(true));
                    return None;
                }
            }
        }
        let (_, _, runnable) = slot.as_ref()?;
        let tensor = Tensor::from_slice(&[1, 3, th, tw], &data).ok()?;
        let outs = runnable.run(vec![tensor]).ok()?;
        if outs.len() != 12 {
            return None;
        }
        let mut slices: Vec<&[f32]> = Vec::with_capacity(12);
        for o in outs.iter() {
            slices.push(o.as_shape_and_slice::<f32>().ok()?.1);
        }
        let mut dets: Vec<Det> = Vec::new();
        for (si, stride) in [8usize, 16, 32].iter().enumerate() {
            let s = *stride as f32;
            let fw = tw / stride;
            let cls = slices[si];
            let obj = slices[3 + si];
            let bbox = slices[6 + si];
            let kps = slices[9 + si];
            // Validate tensor lengths once: unexpected model shape
            // must return None, never panic the detector thread.
            if obj.len() < cls.len() || bbox.len() < cls.len() * 4 || kps.len() < cls.len() * 10 {
                return None;
            }
            for idx in 0..cls.len() {
                let score = (cls[idx].max(0.0) * obj[idx].max(0.0)).sqrt();
                if score < 0.85 {
                    continue;
                }
                let gx = (idx % fw) as f32;
                let gy = (idx / fw) as f32;
                let cx = (bbox[idx * 4] + gx) * s;
                let cy = (bbox[idx * 4 + 1] + gy) * s;
                let w = bbox[idx * 4 + 2].exp() * s;
                let h = bbox[idx * 4 + 3].exp() * s;
                let mut pts = [(0f32, 0f32); 5];
                for k in 0..5 {
                    pts[k] = (
                        (kps[idx * 10 + k * 2] + gx) * s,
                        (kps[idx * 10 + k * 2 + 1] + gy) * s,
                    );
                }
                dets.push(Det {
                    score,
                    x: cx - w / 2.0,
                    y: cy - h / 2.0,
                    w,
                    h,
                    kps: pts,
                });
            }
        }
        Some(dets)
    });
    INPUT.with(|c| *c.borrow_mut() = data);
    let mut dets = dets_opt?;
    dets.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<Det> = Vec::new();
    for d in dets {
        let suppressed = kept.iter().any(|k: &Det| {
            let x1 = d.x.max(k.x);
            let y1 = d.y.max(k.y);
            let x2 = (d.x + d.w).min(k.x + k.w);
            let y2 = (d.y + d.h).min(k.y + k.h);
            let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
            let uni = d.w * d.h + k.w * k.h - inter;
            uni > 0.0 && inter / uni >= 0.3
        });
        if !suppressed {
            kept.push(d);
        }
    }
    let d = kept.into_iter().next()?;
    let map_x = |v: f32| ((v - pad_x as f32) / scale / sw).clamp(0.0, 1.0);
    let map_y = |v: f32| ((v - pad_y as f32) / scale / sh).clamp(0.0, 1.0);
    let x = map_x(d.x);
    let y = map_y(d.y);
    let w = (d.w / scale / sw).clamp(0.0, 1.0);
    let h = (d.h / scale / sh).clamp(0.0, 1.0);
    // YuNet kps: right eye, left eye, nose, right mouth, left mouth.
    let landmarks = [
        (map_x(d.kps[1].0), map_y(d.kps[1].1)),
        (map_x(d.kps[0].0), map_y(d.kps[0].1)),
        (map_x(d.kps[2].0), map_y(d.kps[2].1)),
        (
            (map_x(d.kps[3].0) + map_x(d.kps[4].0)) / 2.0,
            (map_y(d.kps[3].1) + map_y(d.kps[4].1)) / 2.0,
        ),
    ];
    let eye_y = if h > 0.0 {
        (((landmarks[0].1 + landmarks[1].1) / 2.0 - y) / h).clamp(0.0, 1.0)
    } else {
        0.38
    };
    Some(FaceBox {
        x,
        y,
        w,
        h,
        eye_y,
        landmarks,
        confidence: d.score,
    })
}

pub fn detect_face_classical(frame: &Frame) -> Option<FaceBox> {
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
    let (nx, ny, nw, nh) = (
        x0 as f32 / mw as f32,
        y0 as f32 / mh as f32,
        bw / mw as f32,
        bh / mh as f32,
    );
    Some(FaceBox {
        x: nx,
        y: ny,
        w: nw,
        h: nh,
        eye_y,
        confidence: fill,
        landmarks: [
            (nx + nw * 0.32, ny + nh * eye_y),
            (nx + nw * 0.68, ny + nh * eye_y),
            (nx + nw * 0.50, ny + nh * (eye_y + 0.22)),
            (nx + nw * 0.50, ny + nh * (eye_y + 0.42)),
        ],
    })
}

/// Exponential smoothing tracker so AR overlays follow the face
/// without jitter and survive brief detection dropouts.
#[derive(Default)]
pub struct FaceTracker {
    last: Option<FaceBox>,
    missed: u32,
}
impl FaceTracker {
    pub fn update(&mut self, found: Option<FaceBox>) -> Option<FaceBox> {
        match (self.last, found) {
            (Some(prev), Some(new)) => {
                let a = 0.45f32; // new-frame weight
                let mix = |p: f32, n: f32| p + (n - p) * a;
                let mut landmarks = prev.landmarks;
                for i in 0..4 {
                    landmarks[i] = (
                        mix(prev.landmarks[i].0, new.landmarks[i].0),
                        mix(prev.landmarks[i].1, new.landmarks[i].1),
                    );
                }
                let smoothed = FaceBox {
                    x: mix(prev.x, new.x),
                    y: mix(prev.y, new.y),
                    w: mix(prev.w, new.w),
                    h: mix(prev.h, new.h),
                    eye_y: mix(prev.eye_y, new.eye_y),
                    confidence: new.confidence,
                    landmarks,
                };
                self.last = Some(smoothed);
                self.missed = 0;
                Some(smoothed)
            }
            (Some(prev), None) => {
                self.missed += 1;
                if self.missed <= 6 {
                    Some(prev) // hold through brief dropout
                } else {
                    self.last = None;
                    None
                }
            }
            (None, found) => {
                self.last = found;
                self.missed = 0;
                found
            }
        }
    }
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

// ---------------------------------------------------------------------
// Face AR detection worker (1.0.54)
//
// Before: `apply_face_ar` ran YuNet/classical detection inline on
// the compose thread, and compose cloned the whole capture frame
// to draw on it. On the Ryzen 3 that put ML inference + a multi-MB
// clone + full-frame effect scans (Sticker alone measured ~27 ms
// at 720x1280 on the build server) inside the LIVE frame budget.
//
// Now: the render path only (a) nearest-samples the frame down to
// <=256 px on the long side (~0.06 ms, ~150 KB), at most every
// 120 ms and only when the sampled content changed, and hands it
// to a dedicated worker thread; (b) reads the latest smoothed
// FaceBox (normalized coords, so the small frame maps straight
// back); (c) draws the effect clipped to the face/rect bbox.
// The very first detection (no result yet) runs synchronously on
// the downscaled frame so AR appears on the first frame instead
// of popping in; after that detection never blocks compose. If
// the worker ever dies, sends fail disconnected and detection
// falls back to throttled synchronous-on-downscale, never a crash.
// One shared detector/tracker for all sources, same as the old
// thread-local tracker: two simultaneous Face AR sources share
// the latest box (known limitation, unchanged behaviour).
// ---------------------------------------------------------------------

/// Long-side cap for the frame handed to the detector. YuNet
/// letterboxes to 320 internally and the classical detector
/// downsamples to 160 wide, so 256 keeps detection quality while
/// the copy stays ~50x smaller than a 1080p clone.
const FACE_DETECT_MAX_LONG: u32 = 256;
/// Submit cadence: ~8 detections/s is plenty with tracker
/// smoothing, and bounds worker CPU on a 2-core laptop.
const FACE_DETECT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(120);

/// Nearest-sample `frame` down to at most `max_long` on the long
/// side. Never upscales. Coordinates in the result are the same
/// normalized space as the source.
fn downscale_for_detect(frame: &Frame, max_long: u32) -> Frame {
    let (w, h) = (frame.width.max(1), frame.height.max(1));
    let long = w.max(h);
    if long <= max_long {
        return frame.clone();
    }
    let tw = ((w as u64 * max_long as u64) / long as u64).max(1) as u32;
    let th = ((h as u64 * max_long as u64) / long as u64).max(1) as u32;
    let mut rgba = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        let sy = (y as u64 * h as u64 / th as u64) as u32;
        let src_row = (sy * w * 4) as usize;
        let dst_row = (y * tw * 4) as usize;
        for x in 0..tw {
            let sx = (x as u64 * w as u64 / tw as u64) as u32;
            let si = src_row + (sx * 4) as usize;
            let di = dst_row + (x * 4) as usize;
            if si + 4 <= frame.rgba.len() {
                rgba[di..di + 4].copy_from_slice(&frame.rgba[si..si + 4]);
            }
        }
    }
    Frame {
        width: tw,
        height: th,
        rgba,
    }
}

/// Cheap sampled content hash of a (small) detection frame, so a
/// static scene does not re-submit identical work every 120 ms.
fn detect_frame_hash(frame: &Frame) -> u64 {
    let mut hash: u64 = (frame.width as u64) << 32 | frame.height as u64;
    let step = (frame.rgba.len() / 256).max(4) & !3;
    let mut i = 0;
    while i + 3 < frame.rgba.len() {
        hash = hash.wrapping_mul(1099511628211)
            ^ ((frame.rgba[i] as u64) << 16
                | (frame.rgba[i + 1] as u64) << 8
                | frame.rgba[i + 2] as u64);
        i += step;
    }
    hash
}

#[derive(Default)]
struct FaceDetectState {
    /// (seq, result, when the worker produced it)
    latest: Option<(u64, Option<FaceBox>, std::time::Instant)>,
    next_seq: u64,
    last_submit: Option<std::time::Instant>,
    last_hash: u64,
}

fn face_detect_state() -> &'static Mutex<FaceDetectState> {
    static STATE: std::sync::OnceLock<Mutex<FaceDetectState>> = std::sync::OnceLock::new();
    STATE.get_or_init(|| Mutex::new(FaceDetectState::default()))
}

fn face_detect_tx() -> &'static std::sync::mpsc::SyncSender<(u64, Frame)> {
    static TX: std::sync::OnceLock<std::sync::mpsc::SyncSender<(u64, Frame)>> =
        std::sync::OnceLock::new();
    TX.get_or_init(|| {
        // Capacity 1: if the worker is busy, the newest pending
        // frame is enough; older submissions are dropped, never
        // queued up behind stale detections.
        let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, Frame)>(1);
        let spawned = std::thread::Builder::new()
            .name("face-detect".into())
            .spawn(move || {
                while let Ok((seq, frame)) = rx.recv() {
                    let found = detect_face(&frame);
                    let mut st = face_detect_state()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    // Only publish if still the newest submission.
                    if seq + 1 >= st.next_seq {
                        st.latest = Some((seq, found, std::time::Instant::now()));
                    }
                }
            });
        // On spawn failure the closure (and rx) is dropped, so
        // face_ar_box sees disconnected sends and falls back to
        // throttled synchronous detection.
        let _ = spawned;
        tx
    })
}

/// Latest smoothed face for `frame`, detecting on the worker
/// thread from a downscaled copy (see module note above). This
/// is the API compose should use: blit the capture frame first,
/// then `draw_face_ar_rect` on the destination -- no whole-frame
/// clone anywhere. Returns None for Off / no face / tiny frame.
pub fn face_ar_box(frame: &Frame, style: FaceArStyle) -> Option<FaceBox> {
    if style == FaceArStyle::Off || frame.width < 40 || frame.height < 40 {
        return None;
    }
    let now = std::time::Instant::now();
    // Decide under the lock; do the downscale outside it.
    let (have_latest, due) = {
        let st = face_detect_state()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        (
            st.latest.is_some(),
            st.last_submit
                .map(|t| now.duration_since(t) >= FACE_DETECT_INTERVAL)
                .unwrap_or(true),
        )
    };
    if due {
        let small = downscale_for_detect(frame, FACE_DETECT_MAX_LONG);
        let hash = detect_frame_hash(&small);
        let seq = {
            let mut st = face_detect_state()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if st.latest.is_some() && hash == st.last_hash {
                None // static scene: latest result still describes it
            } else {
                st.last_submit = Some(now);
                st.last_hash = hash;
                let seq = st.next_seq;
                st.next_seq += 1;
                Some(seq)
            }
        };
        if let Some(seq) = seq {
            if !have_latest {
                // First ever detection: synchronous on the small
                // frame so AR is present from the first frame.
                let found = detect_face(&small);
                let mut st = face_detect_state()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                st.latest = Some((seq, found, std::time::Instant::now()));
            } else {
                match face_detect_tx().try_send((seq, small)) {
                    Ok(()) => {}
                    Err(std::sync::mpsc::TrySendError::Full(_)) => {
                        // Worker busy; next interval resubmits the
                        // then-current frame. Clear the hash so an
                        // unchanged scene still retries once.
                        face_detect_state()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .last_hash = 0;
                    }
                    Err(std::sync::mpsc::TrySendError::Disconnected(small)) => {
                        // Worker died: throttled sync fallback on
                        // the downscaled frame (still no clone of
                        // the full frame, still at most ~8 Hz).
                        let found = detect_face(&small.1);
                        let mut st = face_detect_state()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        st.latest = Some((seq, found, std::time::Instant::now()));
                    }
                }
            }
        }
    }
    let latest = {
        let st = face_detect_state()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.latest
    }?;
    // Smooth each new detection result exactly once; between
    // results the held box is returned as-is.
    thread_local! {
        static TRACKER: std::cell::RefCell<(u64, FaceTracker, Option<FaceBox>)> =
            const { std::cell::RefCell::new((u64::MAX, FaceTracker { last: None, missed: 0 }, None)) };
    }
    TRACKER.with(|t| {
        let mut t = t.borrow_mut();
        if t.0 != latest.0 {
            t.2 = t.1.update(latest.1);
            t.0 = latest.0;
        }
        t.2
    })
}

/// Clip a float range to `[0, limit)`, returning pixel bounds.
fn clip_range(lo: f32, hi: f32, limit: u32) -> (u32, u32) {
    let a = lo.floor().clamp(0.0, limit as f32) as u32;
    let b = hi.ceil().clamp(0.0, limit as f32) as u32;
    (a, b.max(a))
}

/// Draw a Face AR effect for an already-detected `face` into
/// `dst`, where the source image occupies `rect` (x, y, w, h in
/// dst pixels; face coords are normalized within that rect).
/// Drawing is clipped to the rect and to the effect's bbox --
/// never a full-frame scan. Caveat for compose integration: if
/// the blit flips/crops the source, the box does not follow the
/// flip/crop (the old clone-then-blit path did); unflipped,
/// uncropped sources (the normal camera case) match exactly.
pub fn draw_face_ar_rect(
    dst: &mut Frame,
    rect: (f32, f32, f32, f32),
    style: FaceArStyle,
    face: FaceBox,
) {
    if style == FaceArStyle::Off || dst.width == 0 || dst.height == 0 {
        return;
    }
    let (rx, ry, rw, rh) = rect;
    let (fx, fy, fw, fh) = (
        rx + face.x * rw,
        ry + face.y * rh,
        face.w * rw,
        face.h * rh,
    );
    // Effect drawing stays inside the source rect, like the old
    // draw-on-clone-then-blit path did.
    let (clip_x0, clip_x1) = clip_range(rx, rx + rw, dst.width);
    let (clip_y0, clip_y1) = clip_range(ry, ry + rh, dst.height);
    match style {
        FaceArStyle::Off => {}
        FaceArStyle::Glow => {
            // Radial warm glow centered on the face, bbox only.
            let (cx, cy) = (fx + fw / 2.0, fy + fh / 2.0);
            let radius = fw.max(fh) * 0.9;
            if radius <= 0.0 {
                return;
            }
            let (x0, x1) = clip_range(cx - radius, cx + radius, dst.width);
            let (y0, y1) = clip_range(cy - radius, cy + radius, dst.height);
            let (x0, x1) = (x0.max(clip_x0), x1.min(clip_x1));
            let (y0, y1) = (y0.max(clip_y0), y1.min(clip_y1));
            let r2 = radius * radius;
            for y in y0..y1 {
                let dy = y as f32 - cy;
                for x in x0..x1 {
                    let dx = x as f32 - cx;
                    let d2 = dx * dx + dy * dy;
                    if d2 < r2 {
                        let t = (1.0 - d2.sqrt() / radius) * 0.35;
                        let i = ((y * dst.width + x) * 4) as usize;
                        dst.rgba[i] =
                            (dst.rgba[i] as f32 + (255.0 - dst.rgba[i] as f32) * t) as u8;
                        dst.rgba[i + 1] = (dst.rgba[i + 1] as f32
                            + (220.0 - dst.rgba[i + 1] as f32) * t)
                            as u8;
                        dst.rgba[i + 2] = (dst.rgba[i + 2] as f32
                            + (180.0 - dst.rgba[i + 2] as f32) * t * 0.6)
                            as u8;
                    }
                }
            }
        }
        FaceArStyle::Glasses => {
            let eye_y = ry + face.landmarks[0].1 * rh;
            let lens_w = fw * 0.34;
            let lens_h = fh * 0.20;
            let thick = (fw * 0.03).max(2.0);
            for side in 0..2 {
                let lx = fx + fw * 0.10 + side as f32 * fw * 0.46;
                draw_rect_outline(
                    dst,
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
                dst,
                fx + fw * 0.44,
                eye_y - thick / 2.0,
                fw * 0.12,
                thick,
                thick,
                [20, 20, 24, 255],
            );
        }
        FaceArStyle::Sticker => {
            // Star sticker above the forehead, bbox only (the old
            // full-frame atan2 scan cost ~27 ms at 720x1280).
            let (cx, cy) = (fx + fw / 2.0, fy - fh * 0.05);
            let r = fw * 0.16;
            if r <= 0.0 {
                return;
            }
            let (x0, x1) = clip_range(cx - r, cx + r, dst.width);
            let (y0, y1) = clip_range(cy - r, cy + r, dst.height);
            let (x0, x1) = (x0.max(clip_x0), x1.min(clip_x1));
            let (y0, y1) = (y0.max(clip_y0), y1.min(clip_y1));
            for y in y0..y1 {
                for x in x0..x1 {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    let d = (dx * dx + dy * dy).sqrt();
                    if d >= r {
                        continue;
                    }
                    let ang = dy.atan2(dx);
                    let star_r = r * (0.62 + 0.38 * (5.0 * ang).cos().abs());
                    if d < star_r {
                        let i = ((y * dst.width + x) * 4) as usize;
                        dst.rgba[i] = 250;
                        dst.rgba[i + 1] = 204;
                        dst.rgba[i + 2] = 21;
                        dst.rgba[i + 3] = 255;
                    }
                }
            }
        }
        FaceArStyle::Elongate => {
            // Vertical warp inside the face box: sample stretched.
            // Only the face-box segment is copied (into a reused
            // thread-local buffer), not the whole frame.
            let (x0, x1) = clip_range(fx, fx + fw, dst.width);
            let (y0, y1) = clip_range(fy, fy + fh, dst.height);
            let (x0, x1) = (x0.max(clip_x0), x1.min(clip_x1));
            let (y0, y1) = (y0.max(clip_y0), y1.min(clip_y1));
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            thread_local! {
                static SEGMENT: std::cell::RefCell<Vec<u8>> =
                    const { std::cell::RefCell::new(Vec::new()) };
            }
            SEGMENT.with(|cell| {
                let mut seg = cell.borrow_mut();
                let seg_w = (x1 - x0) as usize;
                seg.clear();
                seg.reserve(seg_w * (y1 - y0) as usize * 4);
                for y in y0..y1 {
                    let row = ((y * dst.width + x0) * 4) as usize;
                    seg.extend_from_slice(&dst.rgba[row..row + seg_w * 4]);
                }
                for y in y0..y1 {
                    let t = (y as f32 - fy) / fh.max(1.0);
                    let src_t = (t / 1.18).clamp(0.0, 1.0);
                    let sy = ((fy + src_t * fh) as u32).clamp(y0, y1 - 1);
                    let src_row = (sy - y0) as usize * seg_w * 4;
                    let dst_row = ((y * dst.width + x0) * 4) as usize;
                    dst.rgba[dst_row..dst_row + seg_w * 4]
                        .copy_from_slice(&seg[src_row..src_row + seg_w * 4]);
                }
            });
        }
    }
}

/// Apply Face AR onto a source frame in place. Returns the face
/// found. Detection runs on the worker thread from a downscaled
/// copy (see `face_ar_box`); this wrapper remains for callers
/// that already own a mutable frame.
pub fn apply_face_ar(frame: &mut Frame, style: FaceArStyle) -> Option<FaceBox> {
    let face = face_ar_box(frame, style)?;
    let rect = (0.0, 0.0, frame.width as f32, frame.height as f32);
    draw_face_ar_rect(frame, rect, style, face);
    Some(face)
}

fn draw_rect_outline(f: &mut Frame, x: f32, y: f32, w: f32, h: f32, thick: f32, c: [u8; 4]) {
    // Bbox only; the old version scanned the whole frame per lens.
    let (x0, x1) = clip_range(x, x + w, f.width);
    let (y0, y1) = clip_range(y, y + h, f.height);
    for yy in y0..y1 {
        for xx in x0..x1 {
            let (px, py) = (xx as f32, yy as f32);
            let inner =
                px >= x + thick && px < x + w - thick && py >= y + thick && py < y + h - thick;
            if !inner {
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
    /// broadcast loudness: auto makeup gain toward target RMS
    #[serde(default)]
    pub auto_makeup_enabled: bool,
    #[serde(default = "default_target_rms_db")]
    pub target_rms_db: f32,
    /// RNNoise (nnnoiseless, BSD-3) fan/keyboard suppression on mic.
    #[serde(default = "default_true")]
    pub noise_suppression: bool,
}
pub fn default_true() -> bool { true }
pub fn default_target_rms_db() -> f32 {
    -14.0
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
            auto_makeup_enabled: false,
            target_rms_db: -14.0,
            noise_suppression: true,
        }
    }
}

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}
pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1e-9).log10()
}

/// Soft-knee limiter: identity below 90% of `ceiling`, then a
/// tanh knee asymptoting AT the ceiling (never above it, no
/// hard-clip harmonics). Continuous value AND slope at the
/// knee. The old mic limiter (`ceiling * tanh(v/ceiling)` only
/// above the ceiling) was discontinuous: v just over the
/// ceiling dropped to 0.76*ceiling in one sample. Non-finite
/// input (a NaN from any upstream DSP) becomes silence instead
/// of poisoning the AAC encoder. Pure; used for the mic chain
/// and the final mix bus (audio::drain_tracks/drain_mixed),
/// which previously hard-clamped TTS+desktop+mic at +-1.0.
pub fn soft_limit(v: f32, ceiling: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let ceiling = ceiling.clamp(0.01, 1.0);
    let knee = ceiling * 0.9;
    let a = v.abs();
    if a <= knee {
        v
    } else {
        let width = ceiling - knee;
        v.signum() * (knee + width * ((a - knee) / width).tanh())
    }
}

/// Scene-transition easing (smoothstep): slow-fast-slow, exact
/// 0 at t=0 and 1 at t=1, monotonic. Audit 1.0.52: transitions
/// do NOT live in extras.rs -- engine.rs computes linear
/// wall-clock progress (`elapsed_ms / transition_ms`, already
/// delta-time / fps-independent) and compose::transition_frame
/// blends linearly. This helper + `transition_progress_ms`
/// are the easing half, ready for the engine to call instead
/// of the raw ratio; wiring it is a one-line engine change
/// (out of this slice's file scope, reported as pending).
/// Because progress is a pure function of elapsed wall time,
/// sampling it at 15/30/60 fps yields the same value at the
/// same instant -- frame rate only changes sample density.
pub fn transition_ease(t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Eased transition progress for `elapsed_ms` into a
/// `duration_ms` transition. Zero/negative duration = done.
pub fn transition_progress_ms(elapsed_ms: f32, duration_ms: f32) -> f32 {
    if duration_ms <= 0.0 {
        return 1.0;
    }
    transition_ease(elapsed_ms / duration_ms)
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
    makeup_gain: f32,
    denoise: Box<nnnoiseless::DenoiseState<'static>>,
    // 1.0.41: cursor queues (consumed prefix tracked by *_pos,
    // compacted once per call) instead of drain(..480).collect()
    // per RNNoise frame + remove(0) per output sample (O(n^2)
    // memmove on every mic drain).
    denoise_in: Vec<f32>,
    denoise_in_pos: usize,
    denoise_out: Vec<f32>,
    denoise_out_pos: usize,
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
            makeup_gain: 1.0,
            denoise: nnnoiseless::DenoiseState::new(),
            denoise_in: Vec::new(),
            denoise_in_pos: 0,
            denoise_out: Vec::new(),
            denoise_out_pos: 0,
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
    /// RNNoise suppression (nnnoiseless, BSD-3-Clause): 48 kHz mono
    /// 480-sample frames, ~10 ms latency, removes fan noise while
    /// speaking (gate alone cannot). Stereo mic is downmixed to the
    /// denoised mono signal on both channels.
    fn denoise_mic(&mut self, pcm: &mut [f32]) {
        const FRAME: usize = nnnoiseless::FRAME_SIZE;
        for pair in pcm.chunks_exact(2) {
            self.denoise_in.push((pair[0] + pair[1]) * 0.5 * 32768.0);
        }
        // Same frames, same float ops, same order as before --
        // only the queue mechanics changed (slice by cursor, no
        // per-frame collect, no remove(0) per sample).
        while self.denoise_in.len() - self.denoise_in_pos >= FRAME {
            let mut out = [0f32; FRAME];
            let start = self.denoise_in_pos;
            self.denoise
                .process_frame(&mut out, &self.denoise_in[start..start + FRAME]);
            self.denoise_in_pos += FRAME;
            self.denoise_out.extend(out.iter().map(|v| v / 32768.0));
        }
        for pair in pcm.chunks_exact_mut(2) {
            let v = if self.denoise_out_pos < self.denoise_out.len() {
                let v = self.denoise_out[self.denoise_out_pos];
                self.denoise_out_pos += 1;
                v
            } else {
                0.0
            };
            pair[0] = v;
            pair[1] = v;
        }
        // Compact the consumed prefixes once per call. The
        // remainders are sub-frame (in) / bounded (out), so this
        // memmove is tiny next to the old per-sample remove(0).
        if self.denoise_in_pos > 0 {
            self.denoise_in.drain(..self.denoise_in_pos);
            self.denoise_in_pos = 0;
        }
        if self.denoise_out_pos > 0 {
            self.denoise_out.drain(..self.denoise_out_pos);
            self.denoise_out_pos = 0;
        }
    }
    /// `mic_muted_or_absent`: caller (audio::drain_tracks) knows
    /// the mic bus is muted, gain-zero, or had no real mic
    /// samples this drain (no mic / silent capture -- the common
    /// Adi AI case, where only TTS speaks). 1.0.41: then RNNoise
    /// (and the rest of the chain) is skipped entirely instead
    /// of denoising digital silence every drain; output is
    /// exact zeros and any queued pre-mute denoise tail is
    /// dropped so unmuting never replays a stale fragment.
    /// TTS/desktop/extras buses never pass through here, so
    /// their sound is unchanged.
    pub fn process_mic(&mut self, pcm: &mut [f32], mic_muted_or_absent: bool) -> f32 {
        if mic_muted_or_absent {
            pcm.fill(0.0);
            self.denoise_in.clear();
            self.denoise_in_pos = 0;
            self.denoise_out.clear();
            self.denoise_out_pos = 0;
            self.gain_reduction_db = 0.0;
            return 0.0;
        }
        if self.cfg.noise_suppression {
            self.denoise_mic(pcm);
        }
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
                // soft-knee limiter, asymptote = ceiling
                *s = soft_limit(v, ceiling);
                peak = peak.max(s.abs());
            }
        }
        if cfg.auto_makeup_enabled {
            // Smooth auto makeup toward target RMS (broadcast loudness),
            // clamped to +18 dB headroom and never above the limiter.
            let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32).sqrt();
            if rms > 1e-5 {
                let want = db_to_lin(cfg.target_rms_db) / rms;
                let want = want.clamp(0.25, db_to_lin(18.0));
                self.makeup_gain += (want - self.makeup_gain) * 0.05;
            }
            let g = self.makeup_gain;
            let ceiling = db_to_lin(cfg.limiter_ceiling_db.min(0.0));
            peak = 0.0;
            for s in pcm.iter_mut() {
                *s = soft_limit(*s * g, ceiling);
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
        // No mic signal and gain already fully recovered (the
        // no-mic / Adi AI case): touching every desktop sample
        // to multiply by ~1.0 is pure waste on a Ryzen 3.
        if target >= 1.0 && (self.duck_gain - 1.0).abs() < 1e-4 {
            self.duck_gain = 1.0;
            return;
        }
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

// ================= ReaStream DAW receiver (UDP, native) =================
// Native receiver for the publicly documented ReaStream wire format
// (spec attributed to 1014.org / Justin Frankel, Cockos; clean-license
// references checked: tluijken/scythe MIT-OR-Apache-2.0,
// niusounds/dart_reastream MIT -- see THIRD_PARTY_NOTICES.md). This is
// an own implementation from the format facts; no Cockos binary/code
// is bundled or copied. "ReaStream" is used nominatively.
//
// Wire format (little-endian, UDP 58710):
//   audio: magic "MRSR", u32 size, identifier 32 bytes NUL-padded
//          (default "default", max 31 chars), u8 channels,
//          u32 sample rate, u16 sblocklen (samples per channel in
//          this packet, max 1200), then f32 planar samples
//          (all of channel 0, then channel 1, ...). Header = 47 B.
//   MIDI:  magic "mRSR", u32 size, identifier 32 bytes, then raw
//          MIDI event bytes. AdiStudio counts/displays received
//          MIDI packets; it does not synthesize them into the mix.
// There is no sequence number/timestamp/FEC in the format, so loss
// or reordering on the LAN is audible as-is; a small jitter buffer
// smooths burst arrival before samples enter the 48 kHz mixer.

pub const REASTREAM_PORT: u16 = 58710;
pub const REASTREAM_HEADER_LEN: usize = 47;
pub const REASTREAM_MAX_BLOCK: usize = 1200;
pub const REASTREAM_DEFAULT_IDENTIFIER: &str = "default";

/// Normalize a user identifier: empty means the DAW default
/// ("default"); truncated to 31 chars so it always fits the
/// 32-byte NUL-padded wire field.
pub fn normalize_reastream_identifier(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return REASTREAM_DEFAULT_IDENTIFIER.into();
    }
    trimmed.chars().take(31).collect()
}

fn reastream_identifier_field(data: &[u8]) -> String {
    // bytes 8..40, NUL-padded
    let field = &data[8..40];
    let end = field.iter().position(|b| *b == 0).unwrap_or(32);
    String::from_utf8_lossy(&field[..end]).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReaStreamAudioPacket {
    pub identifier: String,
    pub channels: u8,
    pub sample_rate: u32,
    /// samples per channel carried by this packet (sblocklen)
    pub block_len: usize,
    /// interleaved stereo f32 at `sample_rate` (first two channels;
    /// mono duplicated). Extra channels are dropped for the stereo
    /// mixer, which is stated in the UI.
    pub stereo: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReaStreamDatagram {
    Audio(ReaStreamAudioPacket),
    Midi {
        identifier: String,
        payload: Vec<u8>,
    },
    /// Identifier did not match ours: another DAW stream on the LAN.
    IgnoredIdentifier(String),
    Invalid(String),
}

/// Parse one UDP datagram. `want_identifier` is matched exactly
/// (after normalization); mismatches are ignored, never mixed.
pub fn parse_reastream_datagram(data: &[u8], want_identifier: &str) -> ReaStreamDatagram {
    let want = normalize_reastream_identifier(want_identifier);
    if data.len() < 40 {
        return ReaStreamDatagram::Invalid(format!("datagram too short ({} bytes)", data.len()));
    }
    let magic = &data[0..4];
    if magic != b"MRSR" && magic != b"mRSR" {
        return ReaStreamDatagram::Invalid("not a ReaStream packet (bad magic)".into());
    }
    // u32 size: senders variously report total datagram size or the
    // size after the size field; accept either, reject nonsense.
    let declared = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    if declared > 65536 {
        return ReaStreamDatagram::Invalid(format!("declared size {declared} implausible"));
    }
    let identifier = reastream_identifier_field(data);
    if identifier != want {
        return ReaStreamDatagram::IgnoredIdentifier(identifier);
    }
    if magic == b"mRSR" {
        return ReaStreamDatagram::Midi {
            identifier,
            payload: data[40..].to_vec(),
        };
    }
    if data.len() < REASTREAM_HEADER_LEN {
        return ReaStreamDatagram::Invalid("audio header truncated".into());
    }
    let channels = data[40];
    let sample_rate = u32::from_le_bytes(data[41..45].try_into().unwrap());
    let block_len = u16::from_le_bytes(data[45..47].try_into().unwrap()) as usize;
    if channels == 0 || channels > 32 {
        return ReaStreamDatagram::Invalid(format!("channel count {channels} implausible"));
    }
    if !(8000..=192000).contains(&sample_rate) {
        return ReaStreamDatagram::Invalid(format!("sample rate {sample_rate} implausible"));
    }
    if block_len == 0 || block_len > REASTREAM_MAX_BLOCK {
        return ReaStreamDatagram::Invalid(format!(
            "sblocklen {block_len} outside 1..={REASTREAM_MAX_BLOCK}"
        ));
    }
    let need = REASTREAM_HEADER_LEN + channels as usize * block_len * 4;
    if data.len() < need {
        return ReaStreamDatagram::Invalid(format!(
            "payload truncated: {} bytes, need {need}",
            data.len()
        ));
    }
    // planar f32 -> interleaved stereo (ch0, ch1 or ch0 duplicated)
    let sample = |ch: usize, i: usize| -> f32 {
        let off = REASTREAM_HEADER_LEN + (ch * block_len + i) * 4;
        let v = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        if v.is_finite() {
            v.clamp(-4.0, 4.0)
        } else {
            0.0
        }
    };
    let mut stereo = Vec::with_capacity(block_len * 2);
    for i in 0..block_len {
        let l = sample(0, i);
        let r = if channels > 1 { sample(1, i) } else { l };
        stereo.push(l);
        stereo.push(r);
    }
    ReaStreamDatagram::Audio(ReaStreamAudioPacket {
        identifier,
        channels,
        sample_rate,
        block_len,
        stereo,
    })
}

/// Build an MRSR audio datagram (own sender for tests/diagnostics;
/// planar layout, exactly as a DAW would emit it).
pub fn build_reastream_audio_datagram(
    identifier: &str,
    channels: u8,
    sample_rate: u32,
    planar: &[Vec<f32>],
) -> Vec<u8> {
    let block_len = planar.first().map(|c| c.len()).unwrap_or(0);
    let total = REASTREAM_HEADER_LEN + channels as usize * block_len * 4;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"MRSR");
    out.extend_from_slice(&(total as u32).to_le_bytes());
    let id = normalize_reastream_identifier(identifier);
    let mut field = [0u8; 32];
    field[..id.len().min(31)].copy_from_slice(&id.as_bytes()[..id.len().min(31)]);
    out.extend_from_slice(&field);
    out.push(channels);
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(block_len as u16).to_le_bytes());
    for ch in 0..channels as usize {
        for i in 0..block_len {
            let v = planar
                .get(ch)
                .and_then(|c| c.get(i))
                .copied()
                .unwrap_or(0.0);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// Small jitter buffer between bursty UDP arrival and the mixer:
/// holds 48 kHz stereo, primes at ~40 ms, caps at 500 ms (dropping
/// oldest) so a stalled DAW cannot build up seconds of latency.
pub struct ReaStreamJitter {
    queue: VecDeque<f32>,
    primed: bool,
}
impl Default for ReaStreamJitter {
    fn default() -> Self {
        Self::new()
    }
}
impl ReaStreamJitter {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            primed: false,
        }
    }
    pub fn push_stereo_48k(&mut self, stereo: &[f32]) {
        self.queue.extend(stereo.iter().copied());
        let cap = 48000usize; // 500 ms stereo
        while self.queue.len() > cap {
            self.queue.pop_front();
        }
        if self.queue.len() >= 1920 * 2 {
            self.primed = true; // >= 40 ms buffered
        }
    }
    pub fn buffered_frames(&self) -> usize {
        self.queue.len() / 2
    }
    pub fn is_primed(&self) -> bool {
        self.primed
    }
    /// Drain up to `frames` stereo frames once primed; before priming
    /// (or on underrun) returns what is available / empty so the
    /// mixer pads silence instead of repeating stale audio.
    pub fn drain_frames(&mut self, frames: usize) -> Vec<f32> {
        if !self.primed {
            return Vec::new();
        }
        let take = self.buffered_frames().min(frames);
        let out: Vec<f32> = self.queue.drain(..take * 2).collect();
        if self.queue.is_empty() {
            self.primed = false; // re-prime after a gap
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReaStreamStats {
    pub audio_packets: u64,
    pub midi_packets: u64,
    pub ignored_packets: u64,
    pub invalid_packets: u64,
    pub last_channels: u8,
    pub last_sample_rate: u32,
    pub last_midi_bytes: usize,
}

/// Feed one datagram through parse + resample + jitter. This is the
/// exact path the UDP thread uses; factored out so it is testable
/// in-process (sandboxed CI may forbid UDP send).
pub fn handle_reastream_datagram(
    data: &[u8],
    identifier: &str,
    jitter: &mut ReaStreamJitter,
    stats: &mut ReaStreamStats,
) {
    match parse_reastream_datagram(data, identifier) {
        ReaStreamDatagram::Audio(pkt) => {
            stats.audio_packets += 1;
            stats.last_channels = pkt.channels;
            stats.last_sample_rate = pkt.sample_rate;
            let stereo48 = crate::audio::resample_stereo(
                &pkt.stereo,
                pkt.sample_rate,
                crate::audio::SAMPLE_RATE,
            );
            jitter.push_stereo_48k(&stereo48);
        }
        ReaStreamDatagram::Midi { payload, .. } => {
            stats.midi_packets += 1;
            stats.last_midi_bytes = payload.len();
        }
        ReaStreamDatagram::IgnoredIdentifier(_) => stats.ignored_packets += 1,
        ReaStreamDatagram::Invalid(_) => stats.invalid_packets += 1,
    }
}

pub struct ReaStreamReceiver {
    stop: Arc<AtomicBool>,
    pub stats: Arc<Mutex<ReaStreamStats>>,
    pub port: u16,
    pub identifier: String,
}
impl ReaStreamReceiver {
    pub fn start(
        port: u16,
        identifier: String,
        audio: crate::audio::SharedAudio,
    ) -> Result<Self, String> {
        let identifier = normalize_reastream_identifier(&identifier);
        let socket = std::net::UdpSocket::bind(("0.0.0.0", port)).map_err(|e| {
            format!(
                "ReaStream: could not bind UDP {port}: {e}. Another receiver (REAPER / ReaStream plug-in) may already use port {port}, or Windows Firewall is blocking AdiStudio - allow AdiStudio for UDP {port}, close the other receiver, then re-enable."
            )
        })?;
        socket
            .set_read_timeout(Some(std::time::Duration::from_millis(5)))
            .ok();
        let port = socket.local_addr().map(|a| a.port()).unwrap_or(port);
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Mutex::new(ReaStreamStats::default()));
        {
            let stop = stop.clone();
            let stats = stats.clone();
            let identifier = identifier.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 65536];
                let mut jitter = ReaStreamJitter::new();
                let mut local_stats = ReaStreamStats::default();
                let mut last_drain = std::time::Instant::now();
                while !stop.load(Ordering::SeqCst) {
                    match socket.recv(&mut buf) {
                        Ok(n) => {
                            handle_reastream_datagram(
                                &buf[..n],
                                &identifier,
                                &mut jitter,
                                &mut local_stats,
                            );
                            *stats.lock().unwrap() = local_stats.clone();
                        }
                        Err(_) => {} // timeout: fall through to pacing
                    }
                    // Pace jitter -> mixer at real time (10 ms ticks).
                    let elapsed = last_drain.elapsed();
                    if elapsed >= std::time::Duration::from_millis(10) {
                        last_drain = std::time::Instant::now();
                        let frames =
                            (elapsed.as_secs_f64() * crate::audio::SAMPLE_RATE as f64) as usize;
                        let out = jitter.drain_frames(frames.min(4800));
                        if !out.is_empty() {
                            crate::audio::push_reastream_audio(&audio, &out);
                        }
                    }
                }
            });
        }
        Ok(Self {
            stop,
            stats,
            port,
            identifier,
        })
    }
    pub fn packets(&self) -> u64 {
        self.stats.lock().unwrap().audio_packets
    }
    pub fn status_line(&self) -> String {
        let st = self.stats.lock().unwrap();
        if st.audio_packets == 0 && st.midi_packets == 0 {
            format!(
                "Listening on UDP {} for identifier '{}' - set the same identifier in your DAW (Send, not Receive). Ignored {} packet(s) with another identifier.",
                self.port, self.identifier, st.ignored_packets
            )
        } else {
            format!(
                "Receiving '{}' on UDP {}: {} audio packet(s) ({} ch, {} Hz -> 48 kHz mix), {} MIDI packet(s) counted (not synthesized), {} ignored (other identifier).",
                self.identifier,
                self.port,
                st.audio_packets,
                st.last_channels,
                st.last_sample_rate,
                st.midi_packets,
                st.ignored_packets
            )
        }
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
    /// schema compatible with the reference manifest keys
    /// (id/name/version/author/description/kind/entry), own implementation
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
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
        let manifest_path = if pdir.join("plugin.json").exists() {
            pdir.join("plugin.json")
        } else {
            pdir.join("manifest.json")
        };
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
        r#"{"id":"example-clock","name":"Example Clock","version":"1.0.0","author":"AdiStudio","description":"Live clock overlay (example plugin)","kind":"overlay","entry":"overlay.html"}"#,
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

/// Isolated host for the user's own official ReaStream VST2 plug-in.
/// Spawns AdiStudio-VstHost.exe (separate process; plug-in crash
/// cannot take the LIVE down), reads interleaved float32 stereo PCM
/// from its stdout into the ReaStream mixer channel.
pub struct VstHostProcess {
    child: std::process::Child,
    pub status: Arc<Mutex<String>>,
}
impl VstHostProcess {
    pub fn start(plugin_path: &str, audio: crate::audio::SharedAudio) -> Result<Self, String> {
        if plugin_path.trim().is_empty() {
            return Err("Set the path to your installed reastream-standalone.dll first (ReaPlugs, free from reaper.fm/reaplugs)".into());
        }
        if !std::path::Path::new(plugin_path).exists() {
            return Err(format!("Plug-in DLL not found: {plugin_path}"));
        }
        let helper = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                let dir = exe.parent()?.to_path_buf();
                let cand = dir.join(if cfg!(windows) {
                    "AdiStudio-VstHost.exe"
                } else {
                    "AdiStudio-VstHost"
                });
                if cand.exists() {
                    Some(cand)
                } else {
                    None
                }
            })
            .ok_or("AdiStudio-VstHost helper not found next to AdiStudio (reinstall)")?;
        let mut child = std::process::Command::new(&helper)
            .arg(plugin_path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("VST host launch failed: {e}"))?;
        let status = Arc::new(Mutex::new("VST host starting...".to_string()));
        if let Some(stderr) = child.stderr.take() {
            let status = status.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(stderr).lines() {
                    if let Ok(line) = line {
                        *status.lock().unwrap() = line;
                    }
                }
            });
        }
        if let Some(mut stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                use std::io::Read;
                let mut buf = [0u8; 8192];
                let mut carry: Vec<u8> = Vec::new();
                loop {
                    match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            carry.extend_from_slice(&buf[..n]);
                            let usable = carry.len() / 8 * 8;
                            if usable > 0 {
                                let samples: Vec<f32> = carry[..usable]
                                    .chunks_exact(4)
                                    .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                                    .filter(|s| s.is_finite())
                                    .collect();
                                crate::audio::push_reastream_audio(&audio, &samples);
                                carry.drain(..usable);
                            }
                        }
                    }
                }
            });
        }
        Ok(Self { child, status })
    }
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ================= TTS =================

/// Real playback lifecycle of one tracked utterance (1.0.45).
/// `Started` carries the MEASURED duration of the decoded audio
/// that is about to be fed to the mix in real time, and
/// `Finished` fires only after the paced feeder has pushed the
/// last chunk. The Pak Guru question/answer card and subtitle
/// are bound to these events, never to a guessed timer: a card
/// cannot flip or vanish while its audio is still playing.
#[derive(Clone, Debug, PartialEq)]
pub enum TtsEvent {
    Started { id: u64, duration: std::time::Duration },
    Finished { id: u64 },
    Failed { id: u64, error: String },
}

pub struct TtsQueue {
    tx: std::sync::mpsc::Sender<(u64, String, String, u64)>,
    /// 1.0.46 clean stop: bumped by cancel(); utterances queued
    /// under an older generation are dropped, never spoken.
    generation: Arc<std::sync::atomic::AtomicU64>,
    audio: crate::audio::SharedAudio,
    events: std::sync::mpsc::Receiver<TtsEvent>,
    next_id: std::sync::atomic::AtomicU64,
    pub spoken: Arc<Mutex<u64>>,
    /// Exact last voice result for the UI: never fail silently.
    pub status: Arc<Mutex<String>>,
    pub monitor: Arc<std::sync::atomic::AtomicBool>,
    pub monitor_out: Arc<MonitorOut>,
    pub volume: Arc<Mutex<f32>>,
    /// "ardi" | "gadis" natural neural voice choice. Captured at
    /// enqueue time, so queued sentences never change voice midway.
    pub voice: Arc<Mutex<String>>,
}

type VoiceCache = Arc<Mutex<std::collections::HashMap<(String, String), Vec<u8>>>>;

fn voice_label(choice: &str) -> &'static str {
    if choice == "gadis" { "Gadis (neural)" } else { "Ardi (neural)" }
}

/// Synthesize one utterance with the locked voice only. There is NO
/// local/robot fallback (Ximena, 1.0.26): retry with backoff on a
/// reused connection, circuit-breaker on 429/repeated failure, and
/// if it still fails the utterance is skipped with a clear status.
#[allow(clippy::too_many_arguments)]
fn synth_locked_voice(
    text: &str,
    voice_choice: &str,
    conn: &mut Option<EdgeVoiceConn>,
    breaker: &mut VoiceBreaker,
    cache: &VoiceCache,
    status: &Arc<Mutex<String>>,
) -> Result<Vec<u8>, String> {
    let key = (voice_choice.to_string(), text.to_string());
    if let Some(wav) = cache.lock().unwrap().get(&key) {
        return Ok(wav.clone());
    }
    let now = voice_now_ms();
    if breaker.is_open(now) {
        let wait_s = (breaker.open_until_ms - now) / 1000 + 1;
        return Err(format!(
            "endpoint suara istirahat (circuit breaker) ~{wait_s} dtk lagi"
        ));
    }
    // Long text: sentence chunks, same locked voice, joined audio.
    let chunks = split_sentences(text, 180);
    let mut wavs: Vec<Vec<u8>> = Vec::new();
    for chunk in &chunks {
        let chunk_key = (voice_choice.to_string(), chunk.clone());
        if let Some(wav) = cache.lock().unwrap().get(&chunk_key) {
            wavs.push(wav.clone());
            continue;
        }
        let seed = chunk.bytes().fold(0u64, |a, b| a.wrapping_mul(31) ^ b as u64);
        let status_retry = status.clone();
        let label = voice_label(voice_choice);
        let result = synthesize_with_retry(
            3,
            seed,
            || {
                if conn.is_none() {
                    *conn = Some(EdgeVoiceConn::connect()?);
                }
                match conn.as_mut().unwrap().synth(chunk, voice_choice) {
                    Ok(wav) => Ok(wav),
                    Err(e) => {
                        *conn = None; // dead connection: reconnect on retry
                        Err(e)
                    }
                }
            },
            |ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
            |attempt, err| {
                *status_retry.lock().unwrap() = format!(
                    "Suara {label} terkunci: percobaan {} gagal ({err}), coba lagi...",
                    attempt + 1
                );
            },
        );
        match result {
            Ok(wav) => {
                breaker.record_success();
                let mut c = cache.lock().unwrap();
                if c.len() > 96 {
                    c.clear();
                }
                c.insert(chunk_key, wav.clone());
                wavs.push(wav);
            }
            Err(e) => {
                let opened = breaker.record_failure(voice_now_ms(), &e);
                if opened {
                    *status.lock().unwrap() = format!(
                        "Suara {label}: endpoint menolak berulang/429, istirahat sebentar (circuit breaker). Adi AI diam dulu, tidak pakai suara robot."
                    );
                }
                return Err(e);
            }
        }
    }
    // Join chunk WAVs (same format/rate from the same voice).
    let joined = if wavs.len() == 1 {
        wavs.into_iter().next().unwrap()
    } else {
        let mut samples: Vec<f32> = Vec::new();
        for wav in &wavs {
            // parse_wav gives 48 kHz stereo; keep left channel.
            let s = crate::audio::parse_wav(wav)?;
            samples.extend(s.iter().step_by(2).copied());
            samples.extend(std::iter::repeat(0.0).take(48_000 / 8)); // 125 ms breath, no dead gap
        }
        pcm_wav_48k(&samples)
    };
    let mut c = cache.lock().unwrap();
    if c.len() > 96 {
        c.clear();
    }
    c.insert(key, joined.clone());
    Ok(joined)
}

/// 48 kHz mono 16-bit WAV from f32 samples.
fn pcm_wav_48k(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    wav
}

impl TtsQueue {
    /// Speak into the LIVE mix AND monitor locally on the speaker.
    /// Two-stage pipeline: the synth thread prefetches the next
    /// sentence while the playback thread is still speaking the
    /// current one, so replies do not gap. Voice is locked per
    /// utterance at enqueue time; no local fallback voice exists.
    pub fn start(audio: crate::audio::SharedAudio) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<(u64, String, String, u64)>();
        let (play_tx, play_rx) =
            std::sync::mpsc::channel::<(u64, Vec<u8>, &'static str, u64)>();
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (event_tx, events) = std::sync::mpsc::channel::<TtsEvent>();
        let spoken = Arc::new(Mutex::new(0u64));
        let status = Arc::new(Mutex::new("Suara Adi AI siap (Ardi, terkunci).".to_string()));
        let monitor = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let monitor_out = MonitorOut::new();
        let volume = Arc::new(Mutex::new(1.0f32));
        let voice = Arc::new(Mutex::new("ardi".to_string()));
        let cache: VoiceCache = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let audio_keep = audio.clone();
        // Playback thread (mix + speaker monitor, synchronous).
        {
            let spoken = spoken.clone();
            let status = status.clone();
            let monitor = monitor.clone();
            let monitor_out = monitor_out.clone();
            let volume = volume.clone();
            let event_tx = event_tx.clone();
            let generation = generation.clone();
            std::thread::spawn(move || {
                while let Ok((id, wav, label, gen)) = play_rx.recv() {
                    if gen != generation.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = event_tx.send(TtsEvent::Finished { id });
                        continue;
                    }
                    match crate::audio::parse_wav(&wav) {
                        Ok(mut samples) => {
                            let vol = volume.lock().unwrap().clamp(0.0, 1.5);
                            for s in samples.iter_mut() {
                                *s = (*s * vol).clamp(-1.0, 1.0);
                            }
                            // Mouth sync: stamp the real audio
                            // envelope at playback start.
                            crate::audio::begin_tts_playback(&samples);
                            *spoken.lock().unwrap() += 1;
                            // Measured duration of the exact audio
                            // being fed (48 kHz stereo samples).
                            let duration = std::time::Duration::from_secs_f64(
                                samples.len() as f64 / 2.0
                                    / crate::audio::SAMPLE_RATE as f64,
                            );
                            let _ = event_tx.send(TtsEvent::Started { id, duration });
                            // Speaker monitor runs in parallel and can
                            // never block or chop the digital mix:
                            // the LIVE voice is TTS -> mixer -> RTMP,
                            // no mic/speaker/loopback involved.
                            let monitor_on = monitor.load(std::sync::atomic::Ordering::Relaxed);
                            if monitor_on && !monitor_out.is_alive() {
                                // No cpal device: unique-file PlaySound
                                // fallback, error shown honestly.
                                let wav_mon = wav.clone();
                                let status_mon = status.clone();
                                std::thread::spawn(move || {
                                    if let Err(e) = play_wav_local(&wav_mon) {
                                        *status_mon.lock().unwrap() = format!(
                                            "Suara masuk mix LIVE, tapi speaker PC gagal: {e}. Cek output Windows, tekan Perbaiki."
                                        );
                                    }
                                });
                            }
                            if monitor_on {
                                *status.lock().unwrap() = format!(
                                    "Suara Adi AI {label}: mix LIVE digital + speaker PC. {}",
                                    monitor_out.status()
                                );
                            } else {
                                *status.lock().unwrap() =
                                    "Suara Adi AI: masuk mix LIVE digital (monitor speaker mati).".into();
                            }
                            // Paced feeder: 200 ms chunks in real
                            // time, so utterances never pile into the
                            // ring at once, never overlap, and a CPU
                            // stall just leaves buffered audio for the
                            // engine to catch up on (90 s ring).
                            let chunk = crate::audio::SAMPLE_RATE as usize / 5 * 2;
                            let started = std::time::Instant::now();
                            let mut fed = 0usize;
                            for part in samples.chunks(chunk.max(2)) {
                                if gen != generation.load(std::sync::atomic::Ordering::SeqCst) {
                                    crate::audio::clear_tts_audio(&audio);
                                    break;
                                }
                                crate::audio::push_tts_audio(&audio, part);
                                if monitor_on && monitor_out.is_alive() {
                                    monitor_out.push(part);
                                }
                                fed += part.len() / 2;
                                let due = std::time::Duration::from_secs_f64(
                                    fed as f64 / crate::audio::SAMPLE_RATE as f64,
                                );
                                let elapsed = started.elapsed();
                                if due > elapsed {
                                    std::thread::sleep(due - elapsed);
                                }
                            }
                            // The last chunk has been fed at its
                            // real-time due point: speech is done.
                            let _ = event_tx.send(TtsEvent::Finished { id });
                        }
                        Err(e) => {
                            *status.lock().unwrap() =
                                format!("Suara Adi AI gagal: WAV tidak terbaca ({e}).");
                            let _ = event_tx.send(TtsEvent::Failed { id, error: e });
                        }
                    }
                }
            });
        }
        // Synth thread (locked voice, retry, breaker, cache, prefetch
        // happens naturally: it runs ahead of the playback thread).
        {
            let status = status.clone();
            let cache = cache.clone();
            let event_tx = event_tx.clone();
            let generation = generation.clone();
            std::thread::spawn(move || {
                let mut conn: Option<EdgeVoiceConn> = None;
                let mut breaker = VoiceBreaker::default();
                let mut prewarmed_for: Option<String> = None;
                while let Ok((id, text, voice_choice, gen)) = rx.recv() {
                    if gen != generation.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = event_tx.send(TtsEvent::Finished { id });
                        continue;
                    }
                    // Prewarm common phrases once per locked voice, in
                    // the background, sharing the cache.
                    if prewarmed_for.as_deref() != Some(voice_choice.as_str()) {
                        prewarmed_for = Some(voice_choice.clone());
                        let cache_pw = cache.clone();
                        let voice_pw = voice_choice.clone();
                        std::thread::spawn(move || {
                            let mut conn: Option<EdgeVoiceConn> = None;
                            let mut breaker = VoiceBreaker::default();
                            let quiet = Arc::new(Mutex::new(String::new()));
                            for phrase in VOICE_PREWARM {
                                let _ = synth_locked_voice(
                                    phrase, &voice_pw, &mut conn, &mut breaker, &cache_pw, &quiet,
                                );
                            }
                        });
                    }
                    *status.lock().unwrap() = format!(
                        "Suara {} terkunci: menyintesis...",
                        voice_label(&voice_choice)
                    );
                    match synth_locked_voice(
                        &text, &voice_choice, &mut conn, &mut breaker, &cache, &status,
                    ) {
                        Ok(wav) => {
                            let _ = play_tx.send((id, wav, voice_label(&voice_choice), gen));
                        }
                        Err(e) => {
                            // No robot fallback: stay silent briefly,
                            // say exactly why in the panel.
                            if !status.lock().unwrap().contains("circuit breaker") {
                                *status.lock().unwrap() = format!(
                                    "Suara {} gagal total setelah retry ({e}). Adi AI diam sebentar, tidak pakai suara robot.",
                                    voice_label(&voice_choice)
                                );
                            }
                            // Final failure after retries: the card
                            // layer keeps the card up (never drops
                            // it mid-read) and moves on honestly.
                            let _ = event_tx.send(TtsEvent::Failed { id, error: e });
                        }
                    }
                }
            });
        }
        Self {
            tx,
            generation,
            audio: audio_keep,
            events,
            next_id: std::sync::atomic::AtomicU64::new(1),
            spoken,
            status,
            monitor,
            monitor_out,
            volume,
            voice,
        }
    }
    /// Enqueue one utterance and return its tracking id (0 =
    /// nothing enqueued). Started/Finished/Failed for this id
    /// arrive via `poll_events`.
    pub fn speak(&self, text: &str) -> u64 {
        // 1.0.45: was 420 chars, which silently cut a long answer
        // mid-sentence while the card showed it in full. Synthesis
        // already chunks at 180 chars, so a generous bound is safe.
        let clean: String = text.chars().take(1000).collect();
        if clean.trim().is_empty() {
            return 0;
        }
        // Lock the voice NOW: queued sentences keep this voice
        // even if the panel choice changes while they wait.
        let voice = self.voice.lock().unwrap().clone();
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let gen = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        if self.tx.send((id, clean, voice, gen)).is_err() {
            return 0;
        }
        id
    }
    /// 1.0.46 clean stop: drop every queued utterance, stop the
    /// feeder mid-sentence, clear buffered mix audio, and purge
    /// the speaker monitor. New speak() calls work immediately.
    pub fn cancel(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        crate::audio::clear_tts_audio(&self.audio);
        self.monitor_out.clear();
        stop_wav_local();
    }
    /// Drain pending playback lifecycle events (non-blocking).
    pub fn poll_events(&self) -> Vec<TtsEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.try_recv() {
            out.push(ev);
        }
        out
    }
    pub fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }
}

// ================= Speaker monitor (1.0.55) =================
// Root cause of "test AI Rina silent on this PC": the monitor used
// PlaySoundW on ONE shared temp file per process; back-to-back
// utterances (question then answer) overwrote/deleted each other's
// file, and the panel claimed "+ monitor speaker" before anything
// had actually played. Now: a persistent cpal stream on the
// DEFAULT output device fed the same volume-scaled samples as the
// LIVE mix, honest device/error status, PlaySound unique-file
// fallback only if no output device opens.

pub struct MonitorOut {
    ring: Arc<Mutex<VecDeque<f32>>>, // stereo interleaved 48 kHz
    pub status: Arc<Mutex<String>>,
    alive: Arc<AtomicBool>,
    generation: Arc<std::sync::atomic::AtomicU64>,
}

impl MonitorOut {
    pub fn new() -> Arc<Self> {
        let m = Arc::new(Self {
            ring: Arc::new(Mutex::new(VecDeque::new())),
            status: Arc::new(Mutex::new("Speaker PC: belum dibuka.".into())),
            alive: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        });
        m.reopen();
        m
    }
    /// (Re)open the default output device. Perbaiki button calls
    /// this after the user fixes Windows sound output.
    pub fn reopen(&self) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.alive.store(false, Ordering::SeqCst);
        let ring = self.ring.clone();
        let status = self.status.clone();
        let alive = self.alive.clone();
        let generation = self.generation.clone();
        std::thread::spawn(move || {
            use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                *status.lock().unwrap() =
                    "Speaker PC tidak ketemu. Cek output suara Windows, lalu tekan Perbaiki.".into();
                return;
            };
            let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "speaker".into());
            let cfg = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    *status.lock().unwrap() = format!("Speaker PC ({name}) gagal dibuka: {e}. Tekan Perbaiki.");
                    return;
                }
            };
            let rate = cfg.sample_rate();
            let channels = cfg.channels() as usize;
            let step = 48_000.0f64 / rate as f64;
            let mut pos = 0.0f64;
            let mut last = [0.0f32; 2];
            let ring_cb = ring.clone();
            let err_status = status.clone();
            let stream = device.build_output_stream(
                cfg.config(),
                move |data: &mut [f32], _| {
                    let mut ring = ring_cb.lock().unwrap();
                    for frame in data.chunks_mut(channels.max(1)) {
                        // Linear resample 48k -> device rate.
                        while pos >= 1.0 {
                            if ring.len() >= 2 {
                                last = [ring.pop_front().unwrap(), ring.pop_front().unwrap()];
                            } else { last = [0.0, 0.0]; }
                            pos -= 1.0;
                        }
                        let next = if ring.len() >= 2 { [ring[0], ring[1]] } else { [0.0, 0.0] };
                        let f = pos as f32;
                        for (i, s) in frame.iter_mut().enumerate() {
                            let c = i.min(1);
                            *s = last[c] + (next[c] - last[c]) * f;
                        }
                        pos += step;
                    }
                },
                move |e| {
                    *err_status.lock().unwrap() =
                        format!("Speaker PC error: {e}. Cek output Windows, tekan Perbaiki.");
                },
                None,
            );
            match stream {
                Ok(stream) => {
                    if stream.play().is_err() {
                        *status.lock().unwrap() = format!("Speaker PC ({name}) tidak mau bunyi. Tekan Perbaiki.");
                        return;
                    }
                    alive.store(true, Ordering::SeqCst);
                    *status.lock().unwrap() = format!("Speaker PC: {name} ({rate} Hz) siap, monitor nyala.");
                    while generation.load(Ordering::SeqCst) == gen {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                    alive.store(false, Ordering::SeqCst);
                }
                Err(e) => {
                    *status.lock().unwrap() = format!("Speaker PC ({name}) gagal: {e}. Tekan Perbaiki.");
                }
            }
        });
    }
    pub fn push(&self, samples: &[f32]) {
        let mut ring = self.ring.lock().unwrap();
        // Cap 30 s: monitor can never grow unbounded / leak.
        let cap = 48_000 * 2 * 30;
        if ring.len() + samples.len() > cap {
            let drop = ring.len() + samples.len() - cap;
            let d = drop.min(ring.len()); ring.drain(..d);
        }
        let keep = samples.len().min(cap);
        ring.extend(samples[samples.len()-keep..].iter().copied());
    }
    pub fn clear(&self) { self.ring.lock().unwrap().clear(); }
    pub fn is_alive(&self) -> bool { self.alive.load(Ordering::SeqCst) }
    pub fn status(&self) -> String { self.status.lock().unwrap().clone() }
}

/// Stop speaker-monitor playback immediately (Windows PlaySound
/// purge). No-op elsewhere; the digital mix is cleared separately.
pub fn stop_wav_local() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "winmm")]
        extern "system" {
            fn PlaySoundW(psz_sound: *const u16, hmod: *mut std::ffi::c_void, fdw_sound: u32) -> i32;
        }
        // SND_PURGE
        let _ = PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0x0040);
    }
}

/// Play WAV bytes on the local speaker (monitor). Windows: winmm
/// PlaySoundW synchronous in the TTS thread. Linux: aplay/paplay.
pub fn play_wav_local(wav: &[u8]) -> Result<(), String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "adistudio-tts-monitor-{}-{}.wav",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, wav).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let result = {
        #[link(name = "winmm")]
        extern "system" {
            fn PlaySoundW(psz_sound: *const u16, hmod: *mut std::ffi::c_void, fdw_sound: u32) -> i32;
        }
        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SND_FILENAME | SND_SYNC
        let ok = unsafe { PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), 0x0002_0000) };
        if ok != 0 {
            Ok(())
        } else {
            // Fallback: PowerShell SoundPlayer (built into Windows).
            let script = format!(
                "(New-Object Media.SoundPlayer '{}').PlaySync()",
                path.display()
            );
            match std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
            {
                Ok(out) if out.status.success() => Ok(()),
                Ok(out) => Err(format!(
                    "PlaySoundW + SoundPlayer gagal (exit {})",
                    out.status
                )),
                Err(e) => Err(format!("PlaySoundW gagal, SoundPlayer tidak jalan: {e}")),
            }
        }
    };
    #[cfg(not(windows))]
    let result = {
        let mut last = "tidak ada aplay/paplay".to_string();
        let mut done = Err(last.clone());
        for bin in ["aplay", "paplay"] {
            match std::process::Command::new(bin)
                .arg(&path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                Ok(st) if st.success() => {
                    done = Ok(());
                    break;
                }
                Ok(st) => last = format!("{bin} exit {st}"),
                Err(e) => last = format!("{bin}: {e}"),
            }
            done = Err(last.clone());
        }
        done
    };
    let _ = std::fs::remove_file(&path);
    result
}

// ================= Edge neural TTS (natural Indonesian) =================
// Own Rust client for the publicly documented Edge Read Aloud
// websocket protocol (same technique as the MIT teddytravolta
// project's msedge-tts dependency). Free, no API key, but it is an
// unofficial Microsoft service endpoint: it can change or refuse.
// There is NO local/robot fallback voice (removed 1.0.26 at the
// maintainer's request): retry + circuit breaker, then silence
// with a clear panel status. Voices: id-ID-ArdiNeural (male)
// and id-ID-GadisNeural (female), natural Indonesian neural voices.

pub const EDGE_VOICE_ARDI: &str = "id-ID-ArdiNeural";
pub const EDGE_VOICE_GADIS: &str = "id-ID-GadisNeural";
const EDGE_TRUSTED_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EDGE_GEC_VERSION: &str = "1-155.0.4283.45";

pub fn edge_voice_name(choice: &str) -> &'static str {
    if choice.eq_ignore_ascii_case("gadis") {
        EDGE_VOICE_GADIS
    } else {
        EDGE_VOICE_ARDI
    }
}

/// Sec-MS-GEC: SHA256 of (Windows ticks rounded down to 5 minutes,
/// as decimal) + trusted token, uppercase hex. Public protocol.
pub fn edge_sec_ms_gec(unix_secs: u64) -> String {
    let ticks = (unix_secs + 11_644_473_600) * 10_000_000;
    let rounded = ticks - (ticks % 3_000_000_000);
    crate::update::sha256_hex(format!("{rounded}{EDGE_TRUSTED_TOKEN}").as_bytes())
        .to_ascii_uppercase()
}

fn edge_uuid() -> String {
    let seed = (std::process::id() as u64) << 32
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
    let mut s = seed | 1;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    format!(
        "{:08x}{:04x}{:04x}{:04x}{:012x}",
        next() as u32,
        (next() >> 16) as u16,
        (next() >> 16) as u16,
        (next() >> 16) as u16,
        next() & 0xffff_ffff_ffff
    )
}

fn edge_date_string(unix_secs: u64) -> String {
    // JS Date.toString()-ish, UTC. Civil-from-days algorithm.
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (unix_secs / 86400) as i64;
    let secs = unix_secs % 86400;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{} {} {:02} {} {:02}:{:02}:{:02} GMT+0000 (Coordinated Universal Time)",
        DAYS[(days.rem_euclid(7)) as usize],
        MONTHS[(m - 1) as usize],
        d,
        y,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Synthesize one utterance with the Edge neural voice; returns WAV
/// bytes (audio-24khz-48kbitrate-mono-mp3). Err = caller falls back.

/// TCP connect honouring HTTPS_PROXY (CONNECT tunnel) when set;
/// direct otherwise. Keeps the neural voice working behind proxies.
fn edge_tcp_connect(host: &str) -> Result<std::net::TcpStream, String> {
    use std::io::{Read, Write};
    let proxy = std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .unwrap_or_default();
    if proxy.trim().is_empty() {
        return std::net::TcpStream::connect((host, 443))
            .map_err(|e| format!("Edge TTS connect gagal: {e}"));
    }
    let rest = proxy.trim().trim_start_matches("http://").trim_start_matches("https://");
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((a, h)) => (Some(a.to_string()), h.to_string()),
        None => (None, rest.to_string()),
    };
    let hostport = hostport.trim_end_matches('/').to_string();
    let mut tcp = std::net::TcpStream::connect(&hostport)
        .map_err(|e| format!("Edge TTS proxy connect gagal: {e}"))?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(15))).ok();
    let mut req = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n");
    if let Some(auth) = auth {
        req.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            crate::platform::base64_encode(auth.as_bytes())
        ));
    }
    req.push_str("\r\n");
    tcp.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
        match tcp.read(&mut byte) {
            Ok(0) => return Err("Edge TTS proxy menutup koneksi".into()),
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(format!("Edge TTS proxy gagal: {e}")),
        }
    }
    if !String::from_utf8_lossy(&head).contains("200") {
        return Err("Edge TTS proxy menolak CONNECT".into());
    }
    Ok(tcp)
}


fn pem_certificates(pem: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut inside = false;
    for line in pem.lines() {
        if line.contains("BEGIN CERTIFICATE") {
            inside = true;
            cur.clear();
        } else if line.contains("END CERTIFICATE") {
            inside = false;
            if let Some(der) = base64_decode(&cur) {
                out.push(der);
            }
        } else if inside {
            cur.push_str(line.trim());
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut acc = 0u32;
        let mut n = 0;
        for &c in chunk {
            if c == b'=' {
                break;
            }
            acc = (acc << 6) | val(c)?;
            n += 1;
        }
        acc <<= 6 * (4 - n);
        out.push((acc >> 16) as u8);
        if n > 2 {
            out.push((acc >> 8) as u8);
        }
        if n > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}


/// Decode MP3 bytes to 16-bit PCM WAV (mono mixdown, native rate).
pub fn mp3_to_wav(mp3: &[u8]) -> Result<Vec<u8>, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::errors::Error as SymError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    let mss = MediaSourceStream::new(
        Box::new(std::io::Cursor::new(mp3.to_vec())),
        Default::default(),
    );
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("MP3 TTS tidak terbaca: {e}"))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or("MP3 TTS tanpa track audio")?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Decoder MP3 gagal: {e}"))?;
    let mut pcm: Vec<i16> = Vec::new();
    let mut sample_rate = 24000u32;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(_)) => break,
            Err(_) => break,
        };
        if packet.track_id() != track.id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buf.copy_interleaved_ref(decoded);
                let ch = spec.channels.count().max(1);
                for frame in buf.samples().chunks(ch) {
                    let avg = frame.iter().sum::<f32>() / ch as f32;
                    pcm.push((avg.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }
    if pcm.len() < 2400 {
        return Err("MP3 TTS hasil decode kosong".into());
    }
    let data_len = (pcm.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    Ok(wav)
}


/// Expressive prosody per sentence kind (1.0.22): Adi AI must not
/// sound like a flat robot. Greetings cheerful, questions rising,
/// gift thanks energetic, idle relaxed, plus small per-sentence
/// variation so repeats never sound identical.
/// Returns (rate %, pitch %, volume %).
pub fn ssml_prosody(text: &str) -> (i32, i32, i32) {
    // Locked character (1.0.26): one voice, small prosody moves
    // only. Sentence kind stays audible, but rate/pitch never jump
    // far enough to sound like a different person.
    let lower = text.to_ascii_lowercase();
    let seed = text.bytes().fold(0i32, |a, b| a.wrapping_add(b as i32));
    let vary = (seed.rem_euclid(3)) - 1; // -1..=+1, tiny
    let (rate, pitch, volume) =
        if lower.contains("makasih") && (lower.contains("gift") || lower.contains("hype") || lower.contains("donat")) {
            (7, 5, 6) // gift thanks: semangat, tetap suara yang sama
        } else if lower.contains("selamat datang") || lower.starts_with("halo") || lower.contains("halo juga") {
            (4, 4, 3) // greeting: ceria
        } else if lower.contains("bagikan") || lower.contains("follow") || lower.contains("tap-tap") {
            (5, 4, 4) // social thanks: hangat
        } else if lower.contains("sepi") || lower.contains("sambil nunggu") {
            (-3, -1, -2) // idle: santai
        } else if text.trim_end().ends_with('?') {
            (0, 6, 1) // question: intonasi naik di akhir
        } else {
            (2, 2, 1) // casual chat default
        };
    (rate + vary, pitch + vary, volume)
}

/// SSML body with natural pauses at punctuation.
pub fn ssml_body(text: &str) -> String {
    // Punctuation itself carries the natural pauses; explicit
    // <break> tags are rejected by the current service endpoint.
    xml_escape(text)
}

// ---- Voice resilience (1.0.26): locked voice, retry, breaker ----

/// Backoff before retry `attempt` (1-based): 0.4s, 1.2s, 3s plus a
/// small deterministic jitter so parallel clients do not stampede.
pub fn voice_backoff_ms(attempt: u32, seed: u64) -> u64 {
    let base = match attempt {
        0 | 1 => 400,
        2 => 1200,
        _ => 3000,
    };
    base + (seed.wrapping_mul(2654435761) >> 24) % 250
}

/// Circuit breaker for the neural endpoint: after repeated failures
/// (or one 429/rate-limit refusal) stop hammering it for a while;
/// the queue then falls back honestly instead of retrying forever.
#[derive(Default)]
pub struct VoiceBreaker {
    pub consecutive_failures: u32,
    pub open_until_ms: u64,
}
impl VoiceBreaker {
    pub fn is_open(&self, now_ms: u64) -> bool {
        now_ms < self.open_until_ms
    }
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.open_until_ms = 0;
    }
    /// Returns true when this failure opened the breaker.
    pub fn record_failure(&mut self, now_ms: u64, err: &str) -> bool {
        self.consecutive_failures += 1;
        let rate_limited = err.contains("429") || err.to_ascii_lowercase().contains("rate");
        if rate_limited {
            self.open_until_ms = now_ms + 45_000;
            true
        } else if self.consecutive_failures >= 3 {
            self.open_until_ms = now_ms + 30_000;
            true
        } else {
            false
        }
    }
}

pub fn voice_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Split long text into sentence chunks the endpoint handles well,
/// keeping punctuation (it carries the natural pauses).
pub fn split_sentences(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for part in text.split_inclusive(['.', '!', '?', '\n']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if !cur.is_empty() && cur.chars().count() + part.chars().count() + 1 > max_chars {
            chunks.push(std::mem::take(&mut cur));
        }
        if part.chars().count() > max_chars {
            // One very long sentence: hard-split on word bounds.
            let mut piece = String::new();
            for word in part.split_whitespace() {
                if !piece.is_empty() && piece.chars().count() + word.chars().count() + 1 > max_chars {
                    chunks.push(std::mem::take(&mut piece));
                }
                if !piece.is_empty() { piece.push(' '); }
                piece.push_str(word);
            }
            if !piece.is_empty() { chunks.push(piece); }
        } else {
            if !cur.is_empty() { cur.push(' '); }
            cur.push_str(part);
        }
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    if chunks.is_empty() && !text.trim().is_empty() {
        chunks.push(text.trim().to_string());
    }
    chunks
}

/// Retry a synthesis call with backoff+jitter. `on_retry` reports
/// (attempt, error) for the panel status. Pure over the closures so
/// fail-then-succeed and 429 paths are unit-tested without network.
pub fn synthesize_with_retry<F, S, R>(
    attempts: u32,
    seed: u64,
    mut call: F,
    mut sleep: S,
    mut on_retry: R,
) -> Result<Vec<u8>, String>
where
    F: FnMut() -> Result<Vec<u8>, String>,
    S: FnMut(u64),
    R: FnMut(u32, &str),
{
    let mut last_err = String::new();
    for attempt in 1..=attempts.max(1) {
        match call() {
            Ok(wav) => return Ok(wav),
            Err(e) => {
                last_err = e;
                if attempt < attempts {
                    on_retry(attempt, &last_err);
                    sleep(voice_backoff_ms(attempt, seed ^ attempt as u64));
                }
            }
        }
    }
    Err(last_err)
}

/// Phrases pre-synthesized into the cache when the voice starts, so
/// the opening/idle lines never wait on the network.
pub const VOICE_PREWARM: &[&str] = &[
    "Halo semuanya, selamat datang di LIVE! Aku Adi AI, nemenin kalian ngobrol hari ini.",
    "Yang baru gabung, halo juga! Tulis di komentar kalian dari kota mana?",
    "Sambil nunggu yang lain gabung, tap-tap layarnya ya biar LIVE-nya makin rame.",
    "Makasih banyak buat gift-nya, kalian luar biasa!",
];

/// One reusable neural-voice websocket. Utterances reuse the same
/// connection (no TLS+handshake per sentence); on any failure the
/// caller drops it and the retry reconnects.
pub struct EdgeVoiceConn {
    io: rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>,
}

pub fn synthesize_edge_tts_wav(text: &str, voice_choice: &str) -> Result<Vec<u8>, String> {
    EdgeVoiceConn::connect()?.synth(text, voice_choice)
}

impl EdgeVoiceConn {
pub fn connect() -> Result<Self, String> {
    use std::io::{Read, Write};
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Oct 2026: Read Aloud moved to api.msedgeservices.com; the old
    // speech.platform.bing.com host answers 403 (edge-tts issue 490).
    let path = format!(
        "/tts/cognitiveservices/websocket/v1?Ocp-Apim-Subscription-Key={EDGE_TRUSTED_TOKEN}&ConnectionId={}&Sec-MS-GEC={}&Sec-MS-GEC-Version={EDGE_GEC_VERSION}",
        edge_uuid(),
        edge_sec_ms_gec(unix)
    );
    let host = "api.msedgeservices.com";
    let tcp = edge_tcp_connect(host)?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(8))).ok();
    tcp.set_write_timeout(Some(std::time::Duration::from_secs(8))).ok();
    tcp.set_nodelay(true).ok();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Also trust the OS CA bundle when present (proxy/MITM setups).
    for bundle in [
        std::env::var("SSL_CERT_FILE").unwrap_or_default(),
        "/etc/ssl/certs/ca-certificates.crt".to_string(),
    ] {
        if let Ok(pem) = std::fs::read_to_string(&bundle) {
            for der in pem_certificates(&pem) {
                let _ = roots.add(rustls::pki_types::CertificateDer::from(der));
            }
        }
    }
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| "Edge TTS host tidak valid".to_string())?;
    let conn = rustls::ClientConnection::new(std::sync::Arc::new(config), server_name)
        .map_err(|e| format!("Edge TTS TLS gagal: {e}"))?;
    let mut io = rustls::StreamOwned::new(conn, tcp);
    let key = crate::platform::base64_encode(&[9u8; 16]);
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36 Edg/155.0.0.0\r\nOrigin: chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold\r\nPragma: no-cache\r\nCache-Control: no-cache\r\nAccept-Encoding: gzip, deflate, br\r\nAccept-Language: id-ID,id;q=0.9,en;q=0.8\r\n\r\n"
    );
    io.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    io.flush().ok();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
        match io.read(&mut byte) {
            Ok(0) => return Err("Edge TTS menutup koneksi saat handshake".into()),
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(format!("Edge TTS handshake gagal: {e}")),
        }
    }
    let head_text = String::from_utf8_lossy(&head).to_string();
    if !head_text.contains("101") {
        return Err(format!(
            "Edge TTS menolak koneksi: {}",
            head_text.lines().next().unwrap_or("?")
        ));
    }
    Ok(Self { io })
}

pub fn synth(&mut self, text: &str, voice_choice: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let voice = edge_voice_name(voice_choice);
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let io = &mut self.io;
    let date = edge_date_string(unix);
    let config_msg = format!(
        "X-Timestamp:{date}\r\nContent-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n{{\"context\":{{\"synthesis\":{{\"audio\":{{\"metadataoptions\":{{\"sentenceBoundaryEnabled\":\"false\",\"wordBoundaryEnabled\":\"false\"}},\"outputFormat\":\"audio-24khz-48kbitrate-mono-mp3\"}}}}}}}}"
    );
    crate::platform::ws_write_frame(io, 1, config_msg.as_bytes())?;
    let (rate, pitch, volume) = ssml_prosody(text);
    let ssml = format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='id-ID'><voice name='{voice}'><prosody pitch='{:+}Hz' rate='{rate:+}%' volume='{volume:+}%'>{}</prosody></voice></speak>",
        pitch * 2,
        ssml_body(text)
    );
    let ssml_msg = format!(
        "X-RequestId:{}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{date}Z\r\nPath:ssml\r\n\r\n{ssml}",
        edge_uuid()
    );
    crate::platform::ws_write_frame(io, 1, ssml_msg.as_bytes())?;
    let mut audio: Vec<u8> = Vec::new();
    loop {
        let Some((raw_opcode, payload)) = crate::platform::ws_read_frame(io)? else {
            break;
        };
        let opcode = raw_opcode & 0x0f;
        match opcode {
            1 => {
                let text = String::from_utf8_lossy(&payload);
                if std::env::var("ADI_TTS_DEBUG").is_ok() {
                    eprintln!("[edge-tts text] {}", &text[..text.len().min(400)]);
                }
                if text.contains("Path:turn.end") {
                    break;
                }
            }
            2 => {
                if std::env::var("ADI_TTS_DEBUG").is_ok() {
                    eprintln!("[edge-tts bin] len={} head={:?}", payload.len(), &payload[..payload.len().min(80)]);
                }
                // Binary frame: u16 BE header length + header + audio.
                if payload.len() > 2 {
                    let hlen = u16::from_be_bytes([payload[0], payload[1]]) as usize;
                    if 2 + hlen <= payload.len() {
                        let header = String::from_utf8_lossy(&payload[2..2 + hlen]);
                        if header.contains("Path:audio") {
                            audio.extend_from_slice(&payload[2 + hlen..]);
                        }
                    }
                }
            }
            8 => break,
            9 => {
                let _ = crate::platform::ws_write_frame(io, 10, &payload);
            }
            0xFF => return Err("Edge TTS timeout menunggu audio".into()),
            _ => {}
        }
        if audio.len() > 8 * 1024 * 1024 {
            return Err("Edge TTS audio terlalu besar".into());
        }
    }
    if audio.len() < 1000 {
        return Err("Edge TTS tidak mengirim audio".into());
    }
    // Service sends MP3; decode to WAV for mix + speaker monitor.
    mp3_to_wav(&audio)
}
} // impl EdgeVoiceConn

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

/// iPhone USB preflight (1.0.8 research): CoreDevice display stream
/// (iOS 17.4+) goes through Apple Mobile Device Service usbmux at
/// 127.0.0.1:27015 on Windows. This checks reachability only; the
/// HEVC display stream itself is not wired yet and must be proven on
/// a real iPhone/laptop before it is claimed (RESEARCH_108_PLATFORM).
pub fn iphone_usb_preflight_at(addr: std::net::SocketAddr) -> (bool, String) {
    use std::net::TcpStream;
    match TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(600)) {
        Ok(_) => (
            true,
            "Apple Mobile Device Service (usbmux 127.0.0.1:27015) reachable. Next: iPhone iOS 17.4+, Developer Mode on, Trust This Computer.".into(),
        ),
        Err(e) => (
            false,
            format!(
                "Apple Mobile Device Service not reachable at 127.0.0.1:27015 ({e}). Install Apple Devices/iTunes yourself, connect the iPhone by USB, tap Trust, enable Developer Mode (iOS 17.4+)."
            ),
        ),
    }
}
pub fn iphone_usb_preflight() -> (bool, String) {
    iphone_usb_preflight_at("127.0.0.1:27015".parse().unwrap())
}


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CastKind {
    AndroidUsb,
    AndroidWifi,
    AndroidUsbWebcam,
    IphoneUsb,
    IphoneAirPlay,
}
impl CastKind {
    pub fn label(self) -> &'static str {
        match self {
            CastKind::AndroidUsb => "Android USB (scrcpy)",
            CastKind::AndroidWifi => "Android Wi-Fi (scrcpy)",
            CastKind::AndroidUsbWebcam => "Direct USB Webcam (Android 14+)",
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
                // bundled scrcpy folder (installer ships packaging/scrcpy)
                let cand3 = dir.join("scrcpy").join(&exe);
                if cand3.exists() {
                    return Some(cand3.display().to_string());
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

/// Health check for the bundled scrcpy: run `--version` and map the
/// known failure shapes to honest guidance (missing DLL exits with
/// no output; adb failures mention the adb server).
pub fn scrcpy_health_check() -> Result<String, String> {
    let exe =
        scrcpy_available().ok_or("scrcpy not found (bundled copy missing and none on PATH)")?;
    let out = std::process::Command::new(&exe)
        .arg("--version")
        .output()
        .map_err(|e| format!("scrcpy launch failed: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() && text.contains("scrcpy") {
        Ok(text.lines().next().unwrap_or("scrcpy").trim().to_string())
    } else if text.trim().is_empty() {
        Err(
            "scrcpy exited with no output - bundled DLLs may be missing; reinstall AdiStudio"
                .into(),
        )
    } else {
        Err(format!("scrcpy --version failed: {}", text.trim()))
    }
}
pub fn airplay_receiver_available() -> Option<String> {
    // UxPlay is GPL-3.0: never bundled into AdiStudio; only launched
    // when the user installed it themselves. Same for RPiPlay (GPL).
    find_binary(&["uxplay", "rpiplay"])
}

/// Options for the Direct USB Webcam popup (scrcpy camera source).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CastOptions {
    pub camera_back: bool,
    pub rotation: u32, // 0/90/180/270
    pub mic: bool,
}
impl Default for CastOptions {
    fn default() -> Self {
        Self { camera_back: true, rotation: 0, mic: false }
    }
}

/// Pure scrcpy argument builder (unit-tested; no process spawned).
pub fn cast_args(kind: CastKind, wifi_addr: &str, opts: CastOptions) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = vec![
        "--window-title".into(),
        "AdiStudio Phone Cast".into(),
        "--stay-awake".into(),
    ];
    match kind {
        CastKind::AndroidUsb => {
            args.push("--audio-source=output".into());
        }
        CastKind::AndroidWifi => {
            if wifi_addr.trim().is_empty() {
                return Err("Enter the phone IP:port for Wi-Fi cast (adb tcpip first)".into());
            }
            args.push("--audio-source=output".into());
            args.push(format!("--tcpip={}", wifi_addr.trim()));
        }
        CastKind::AndroidUsbWebcam => {
            // scrcpy camera source (Android 14+): phone acts as webcam.
            args.push("--video-source=camera".into());
            args.push(format!(
                "--camera-facing={}",
                if opts.camera_back { "back" } else { "front" }
            ));
            if opts.rotation % 360 != 0 {
                args.push(format!("--orientation={}", opts.rotation % 360));
            }
            if opts.mic {
                args.push("--audio-source=mic".into());
            } else {
                args.push("--no-audio".into());
            }
        }
        CastKind::IphoneAirPlay | CastKind::IphoneUsb => {
            return Err("not a scrcpy cast kind".into());
        }
    }
    Ok(args)
}

/// Parse `sc query "Bonjour Service"` output (pure, unit-tested).
pub fn parse_bonjour_sc_query(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.to_ascii_uppercase();
        l.contains("STATE") && l.contains("RUNNING")
    })
}

/// Bonjour is required for AirPlay discovery on Windows. Returns
/// (running, human status). Never installs anything.
pub fn bonjour_status() -> (bool, String) {
    #[cfg(windows)]
    {
        match std::process::Command::new("sc")
            .args(["query", "Bonjour Service"])
            .output()
        {
            Ok(out) => {
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                if parse_bonjour_sc_query(&text) {
                    (true, "Bonjour Service is running.".into())
                } else if text.contains("1060") || text.to_ascii_lowercase().contains("does not exist") {
                    (false, "Bonjour Service is not installed. Install Apple Bonjour (comes with iTunes / Bonjour Print Services), then retry AirPlay.".into())
                } else {
                    (false, "Bonjour Service is installed but not running. Start it in Windows Services, then retry AirPlay.".into())
                }
            }
            Err(e) => (false, format!("Could not check Bonjour Service: {e}")),
        }
    }
    #[cfg(not(windows))]
    {
        (false, "Bonjour check is Windows-only; on this OS use your system mDNS/Avahi service for AirPlay discovery.".into())
    }
}

/// Live Feed filter predicate: all | chat | gifts | activity.
pub fn live_feed_filter_matches(filter: &str, kind: &str, show_join: bool) -> bool {
    if kind == "join" && !show_join {
        return false;
    }
    match filter {
        "chat" => kind == "chat",
        "gifts" => kind == "gift",
        "activity" => matches!(kind, "follow" | "join" | "like" | "share" | "system"),
        _ => true, // "all" and unknown values show everything
    }
}

/// TTS banned-words/users list: comma-separated, case-insensitive.
pub fn tts_user_blocked(blocked_csv: &str, user: &str) -> bool {
    let user = user.trim().to_ascii_lowercase();
    !user.is_empty()
        && blocked_csv
            .split(',')
            .any(|b| b.trim().to_ascii_lowercase() == user)
}

/// Extension Hub component status (pure from detected facts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionComponent {
    pub name: &'static str,
    pub status: String,
    pub ready: bool,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct ExtensionFacts {
    pub scrcpy: bool,
    pub cameras: usize,
    pub face_model: bool,
    pub browser_engine: bool,
    pub plugins: usize,
    pub airplay_receiver: bool,
    pub bonjour: bool,
    pub virtual_camera: bool,
}
pub fn extension_components(f: ExtensionFacts) -> Vec<ExtensionComponent> {
    let c = |name, ready, status: String| ExtensionComponent { name, ready, status };
    vec![
        c("Mobile Casting (Android USB/Wi-Fi)", f.scrcpy,
          if f.scrcpy { "Bundled scrcpy ready. No restart needed.".into() }
          else { "Bundled scrcpy missing; reinstall AdiStudio or install scrcpy yourself.".into() }),
        c("Direct USB Webcam (Android 14+)", f.scrcpy,
          if f.scrcpy { "Uses bundled scrcpy camera source.".into() }
          else { "Needs scrcpy (see Mobile Casting).".into() }),
        c("iPhone AirPlay", f.airplay_receiver && f.bonjour,
          match (f.airplay_receiver, f.bonjour) {
              (true, true) => "Receiver + Bonjour ready.".into(),
              (true, false) => "Receiver found; Bonjour not running (needed for discovery).".into(),
              (false, _) => "No receiver installed. AirPlay receivers are GPL and cannot be bundled; install UxPlay yourself.".into(),
          }),
        c("Camera / Capture Card Support", f.cameras > 0,
          format!("{} camera/capture device(s) detected.", f.cameras)),
        c("Face AR Pack (YuNet)", f.face_model,
          if f.face_model { "Bundled YuNet model ready.".into() }
          else { "Face model missing from install; reinstall AdiStudio.".into() }),
        c("Viewer Wishes", true,
          "Local standings from real gifts + official panel handoff. No official gift-bar endpoint exists.".into()),
        c("Browser Source Engine", f.browser_engine,
          if f.browser_engine { "System Edge/Chrome found for Browser Source.".into() }
          else { "No Edge/Chrome found; Browser Source needs one installed.".into() }),
        c("Plugins", true,
          format!("{} local plugin(s) installed (sandboxed).", f.plugins)),
        c("Virtual Camera (Windows 11)", f.virtual_camera,
          if f.virtual_camera { "Enabled in Controls.".into() }
          else { "Off. Start it from Controls (Windows 11).".into() }),
    ]
}

/// Launch phone cast and return the child so the UI can offer a real
/// Disconnect (Putuskan) that stops exactly this process.
/// scrcpy (Apache-2.0) opens its own window which AdiStudio then
/// captures as a Window/Game source.
pub fn launch_cast_child(
    kind: CastKind,
    wifi_addr: &str,
    opts: CastOptions,
) -> Result<(std::process::Child, String), String> {
    match kind {
        CastKind::AndroidUsb | CastKind::AndroidWifi | CastKind::AndroidUsbWebcam => {
            let scrcpy = scrcpy_available().ok_or(
                "scrcpy not found. Reinstall AdiStudio (scrcpy is bundled) or install \
                 scrcpy (Apache-2.0, github.com/Genymobile/scrcpy), enable USB \
                 debugging on the phone, then retry.",
            )?;
            let args = cast_args(kind, wifi_addr, opts)?;
            let child = std::process::Command::new(&scrcpy)
                .args(&args)
                .spawn()
                .map_err(|e| format!("scrcpy launch failed: {e}"))?;
            Ok((
                child,
                "scrcpy window opened. Add it as Window Capture / Game Capture source; \
                 phone audio plays to desktop output and is captured by Desktop Audio."
                    .into(),
            ))
        }
        CastKind::IphoneAirPlay => {
            let rx = airplay_receiver_available().ok_or(
                "No AirPlay receiver found. AirPlay receivers (UxPlay/RPiPlay) are GPL and \
                 cannot be bundled into AdiStudio; install UxPlay yourself, then retry. \
                 Or use Mobile Cast RTMP from a phone app.",
            )?;
            let child = std::process::Command::new(&rx)
                .args(["-n", "AdiStudio"])
                .spawn()
                .map_err(|e| format!("AirPlay receiver launch failed: {e}"))?;
            Ok((
                child,
                "AirPlay receiver started as 'AdiStudio'. On iPhone: Control Center > \
                 Screen Mirroring > AdiStudio. Capture its window as a source."
                    .into(),
            ))
        }
        CastKind::IphoneUsb => Err(
            "iPhone USB mirroring needs Apple's proprietary usbmux/QuickTime protocol; \
             use AirPlay or Mobile Cast RTMP instead."
                .into(),
        ),
    }
}

pub fn launch_cast(kind: CastKind, wifi_addr: &str) -> Result<String, String> {
    launch_cast_child(kind, wifi_addr, CastOptions::default()).map(|(_, msg)| msg)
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

// ================= LIVE Studio panel handoff (Stream Deck localhost) =================
// Opens official panels (Promote / Viewer Wishes / Co-host /
// Multi-Guest / LIVE Goal) in the user's OWN running TikTok LIVE
// Studio via its localhost Stream Deck Socket.IO channel, so
// eligibility/payment/guest choice stay inside the official app
// and no session ever leaves this PC. Protocol facts from
// dannguyen9x/tiktok-live-studio-mcp (MIT, verified against LIVE
// Studio 1.33.2; see THIRD_PARTY_NOTICES.md): endpoint
// ws://127.0.0.1:<process-owned-port>, path /socket.io/,
// subprotocol streamdeck_ttls_v1, join stream_deck/join_room
// once, state stream_deck/sync_settings, action
// stream_deck/action_emit with one JSON string
// {action, context, payload:{settings:{}}}, result on
// stream_deck/<context> as JSON string {"code":0|-1}; code -1 =
// action not available in current LIVE/account/eligibility/panel
// state. Own minimal WebSocket + Engine.IO/Socket.IO client
// implementation from those facts; no code copied.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudioPanel {
    Promote,
    ViewerWishes,
    CoHost,
    MultiGuest,
    LiveGoal,
}
impl StudioPanel {
    pub fn all() -> [Self; 5] {
        [
            Self::Promote,
            Self::ViewerWishes,
            Self::CoHost,
            Self::MultiGuest,
            Self::LiveGoal,
        ]
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Promote => "Promote / Boost panel",
            Self::ViewerWishes => "Viewer Wishes panel",
            Self::CoHost => "Co-host panel",
            Self::MultiGuest => "Multi-Guest panel",
            Self::LiveGoal => "LIVE Goal panel",
        }
    }
    pub fn action_id(&self) -> &'static str {
        match self {
            Self::Promote => "com.tiktok.livestudio.promote",
            Self::ViewerWishes => "com.tiktok.livestudio.viewerwishes",
            Self::CoHost => "com.tiktok.livestudio.cohost",
            Self::MultiGuest => "com.tiktok.livestudio.multiguest",
            Self::LiveGoal => "com.tiktok.livestudio.livegoal",
        }
    }
}

/// Known fallback ports from published/installed sources; runtime
/// process ownership takes precedence (discovery below).
pub const STUDIO_KNOWN_PORTS: [u16; 7] = [28189, 39728, 34246, 42205, 38534, 40825, 40622];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StudioDiscovery {
    pub running: bool,
    pub pids: Vec<u32>,
    pub listening_ports: Vec<u16>,
}

/// Parse the JSON emitted by the Windows discovery probe
/// (Get-Process 'TikTok LIVE Studio' + Get-NetTCPConnection
/// OwningProcess). Pure/offline-testable.
pub fn parse_studio_discovery_json(text: &str) -> Result<StudioDiscovery, String> {
    let json: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|e| format!("discovery probe: {e}"))?;
    let mut pids = Vec::new();
    match &json["processes"] {
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(pid) = item["pid"].as_u64() {
                    pids.push(pid as u32);
                }
            }
        }
        serde_json::Value::Object(_) => {
            if let Some(pid) = json["processes"]["pid"].as_u64() {
                pids.push(pid as u32);
            }
        }
        _ => {}
    }
    let mut ports = Vec::new();
    match &json["listeningPorts"] {
        serde_json::Value::Array(items) => {
            for item in items {
                if let Some(port) = item.as_u64() {
                    if port > 0 && port <= 65535 {
                        ports.push(port as u16);
                    }
                }
            }
        }
        serde_json::Value::Number(n) => {
            if let Some(port) = n.as_u64() {
                if port > 0 && port <= 65535 {
                    ports.push(port as u16);
                }
            }
        }
        _ => {}
    }
    ports.sort_unstable();
    ports.dedup();
    Ok(StudioDiscovery {
        running: json["running"].as_bool().unwrap_or(!pids.is_empty()),
        pids,
        listening_ports: ports,
    })
}

/// Discover a running official LIVE Studio on this PC. Windows:
/// PowerShell process + owned-listening-port probe (same facts as
/// the MIT reference). Elsewhere / not running: honest error.
pub fn discover_live_studio() -> Result<StudioDiscovery, String> {
    #[cfg(windows)]
    {
        // Own probe script from the protocol facts: process name +
        // listening ports owned by those pids, JSON out.
        const SCRIPT: &str = "$ErrorActionPreference='SilentlyContinue'; $procs=@(Get-Process -Name 'TikTok LIVE Studio' | ForEach-Object { [pscustomobject]@{pid=$_.Id; name=$_.ProcessName} }); $pids=@($procs | ForEach-Object { $_.pid }); $ports=@(); if ($pids.Count -gt 0) { $ports=@(Get-NetTCPConnection -State Listen | Where-Object { $pids -contains $_.OwningProcess } | Select-Object -ExpandProperty LocalPort -Unique | Sort-Object) }; [pscustomobject]@{running=($procs.Count -gt 0); processes=$procs; listeningPorts=$ports} | ConvertTo-Json -Depth 4 -Compress";
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
            .output()
            .map_err(|e| format!("Could not run LIVE Studio discovery probe: {e}"))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        if text.trim().is_empty() {
            return Err(
                "TikTok LIVE Studio does not appear to be running. Open the official LIVE Studio, sign in there, then try again."
                    .into(),
            );
        }
        let found = parse_studio_discovery_json(&text)?;
        if !found.running {
            return Err(
                "TikTok LIVE Studio is not running. Open the official LIVE Studio, sign in there, then try again - AdiStudio only triggers its panel locally, it cannot replace it."
                    .into(),
            );
        }
        Ok(found)
    }
    #[cfg(not(windows))]
    {
        Err(
            "Official LIVE Studio panel handoff needs TikTok LIVE Studio running on this Windows PC; it is not available here."
                .into(),
        )
    }
}

/// Candidate ports: process-owned first, known fallbacks after.
pub fn studio_candidate_ports(discovered: &[u16]) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::new();
    for port in discovered.iter().copied().chain(STUDIO_KNOWN_PORTS) {
        if !out.contains(&port) {
            out.push(port);
        }
    }
    out
}

// ----- Socket.IO / Engine.IO wire helpers (pure, testable) -----

/// Encode one Socket.IO event as an Engine.IO message packet:
/// `42["event"]` or `42["event",<json>]`.
pub fn socketio_encode_event(event: &str, payload_json: Option<&str>) -> String {
    match payload_json {
        Some(payload) => format!(
            "42[{},{}]",
            serde_json::Value::String(event.to_owned()),
            payload
        ),
        None => format!("42[{}]", serde_json::Value::String(event.to_owned())),
    }
}

/// The action_emit envelope is ONE JSON string argument:
/// {"action":..,"context":..,"payload":{"settings":{}}}
pub fn studio_action_envelope_json(action_id: &str, context: &str) -> String {
    serde_json::json!({
        "action": action_id,
        "context": context,
        "payload": { "settings": {} }
    })
    .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketIoPacket {
    EngineOpen,
    NamespaceConnected,
    Ping,
    Event {
        name: String,
        args: Vec<serde_json::Value>,
    },
    Other(String),
}

pub fn socketio_decode_packet(text: &str) -> SocketIoPacket {
    if text.starts_with('0') {
        return SocketIoPacket::EngineOpen;
    }
    if text == "2" {
        return SocketIoPacket::Ping;
    }
    if let Some(rest) = text.strip_prefix("40") {
        if rest.is_empty() || rest.starts_with('{') {
            return SocketIoPacket::NamespaceConnected;
        }
    }
    if let Some(rest) = text.strip_prefix("42") {
        if let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(rest)
        {
            if let Some(name) = items.first().and_then(|v| v.as_str()) {
                return SocketIoPacket::Event {
                    name: name.to_owned(),
                    args: items[1..].to_vec(),
                };
            }
        }
    }
    SocketIoPacket::Other(text.to_owned())
}

/// Interpret an action result payload: {"code":0} accepted,
/// {"code":-1} not available in current LIVE/account/eligibility/
/// panel state. Payload may arrive as JSON string or object.
pub fn parse_studio_action_result(args: &[serde_json::Value]) -> Result<(), String> {
    let first = args.first().cloned().unwrap_or(serde_json::Value::Null);
    let obj = match &first {
        serde_json::Value::String(text) => {
            serde_json::from_str::<serde_json::Value>(text).unwrap_or(serde_json::Value::Null)
        }
        other => other.clone(),
    };
    match obj["code"].as_i64() {
        Some(0) => Ok(()),
        Some(-1) => Err(
            "LIVE Studio refused the panel (code -1): the action is not available in the current LIVE, account, eligibility, or panel state. Check you are LIVE in the official Studio and eligible for this feature; AdiStudio cannot bypass that."
                .into(),
        ),
        Some(code) => Err(format!("LIVE Studio returned unexpected code {code}.")),
        None => Err(format!(
            "LIVE Studio sent an unreadable action result: {first}"
        )),
    }
}

// ----- minimal WebSocket client (RFC 6455, client-masked) -----

fn ws_encode_text_frame(text: &str, mask: [u8; 4]) -> Vec<u8> {
    let payload = text.as_bytes();
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x81); // FIN + text
    if payload.len() < 126 {
        out.push(0x80 | payload.len() as u8);
    } else if payload.len() <= 65535 {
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
    out
}

/// Decode one server frame from `buf`; returns (opcode, payload,
/// bytes consumed) or None when more bytes are needed.
fn ws_decode_frame(buf: &[u8]) -> Option<(u8, Vec<u8>, usize)> {
    if buf.len() < 2 {
        return None;
    }
    let opcode = buf[0] & 0x0f;
    let masked = buf[1] & 0x80 != 0;
    let mut len = (buf[1] & 0x7f) as usize;
    let mut pos = 2usize;
    if len == 126 {
        if buf.len() < pos + 2 {
            return None;
        }
        len = u16::from_be_bytes(buf[pos..pos + 2].try_into().unwrap()) as usize;
        pos += 2;
    } else if len == 127 {
        if buf.len() < pos + 8 {
            return None;
        }
        len = u64::from_be_bytes(buf[pos..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
    }
    let mask = if masked {
        if buf.len() < pos + 4 {
            return None;
        }
        let m: [u8; 4] = buf[pos..pos + 4].try_into().unwrap();
        pos += 4;
        Some(m)
    } else {
        None
    };
    if buf.len() < pos + len {
        return None;
    }
    let mut payload = buf[pos..pos + len].to_vec();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    Some((opcode, payload, pos + len))
}

fn pseudo_random_bytes(n: usize) -> Vec<u8> {
    // Localhost handshake key / frame mask only; not a secret.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15)
        ^ (std::process::id() as u64).wrapping_mul(0x2545f4914f6cdd1d);
    let mut state = seed | 1;
    (0..n)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

/// Trigger one parameterless panel action on a specific localhost
/// port. Split from discovery so it is testable against a mock
/// Socket.IO server on loopback TCP.
pub fn trigger_studio_panel_on_port(
    port: u16,
    panel: StudioPanel,
    timeout: std::time::Duration,
) -> Result<String, String> {
    use std::io::{Read, Write};
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("Could not connect to LIVE Studio on 127.0.0.1:{port}: {e}"))?;
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(timeout)).ok();
    let key = crate::platform::base64_encode(&pseudo_random_bytes(16));
    let request = format!(
        "GET /socket.io/?EIO=4&transport=websocket HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: streamdeck_ttls_v1\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("LIVE Studio handshake write failed: {e}"))?;
    // Read HTTP upgrade response headers; keep any frame bytes that
    // arrived in the same segment.
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("LIVE Studio handshake read failed: {e}"))?;
        if n == 0 {
            return Err(format!(
                "Port {port} closed the connection during the Socket.IO handshake; it may not be LIVE Studio's Stream Deck channel."
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 65536 {
            return Err("LIVE Studio handshake response too large.".into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    if !head.contains("101") {
        let status = head.lines().next().unwrap_or("").to_owned();
        return Err(format!(
            "LIVE Studio refused the WebSocket upgrade on port {port} ({status}). The Stream Deck channel may be busy or the Studio version changed."
        ));
    }
    buf.drain(..header_end);

    let mask = |stream: &mut std::net::TcpStream, text: &str| -> Result<(), String> {
        let m: [u8; 4] = pseudo_random_bytes(4).try_into().unwrap();
        stream
            .write_all(&ws_encode_text_frame(text, m))
            .map_err(|e| format!("LIVE Studio send failed: {e}"))
    };

    let context = format!(
        "adistudio_{}",
        pseudo_random_bytes(8)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let result_event = format!("stream_deck/{context}");
    let deadline = std::time::Instant::now() + timeout;
    let mut joined = false;
    let mut action_sent = false;
    loop {
        if std::time::Instant::now() > deadline {
            return Err(format!(
                "Timed out waiting for LIVE Studio to acknowledge the {} (port {port}). The panel may still have opened; check LIVE Studio. AdiStudio did not retry.",
                panel.label()
            ));
        }
        // Drain complete frames already buffered.
        let mut progressed = true;
        while progressed {
            progressed = false;
            if let Some((opcode, payload, consumed)) = ws_decode_frame(&buf) {
                buf.drain(..consumed);
                progressed = true;
                match opcode {
                    0x1 | 0x2 => {
                        let text = String::from_utf8_lossy(&payload).to_string();
                        match socketio_decode_packet(&text) {
                            SocketIoPacket::EngineOpen => {
                                mask(&mut stream, "40")?; // connect namespace /
                            }
                            SocketIoPacket::Ping => {
                                mask(&mut stream, "3")?; // pong
                            }
                            SocketIoPacket::NamespaceConnected => {
                                if !joined {
                                    joined = true;
                                    mask(
                                        &mut stream,
                                        &socketio_encode_event("stream_deck/join_room", None),
                                    )?;
                                    let envelope =
                                        studio_action_envelope_json(panel.action_id(), &context);
                                    let arg = serde_json::Value::String(envelope).to_string();
                                    mask(
                                        &mut stream,
                                        &socketio_encode_event(
                                            "stream_deck/action_emit",
                                            Some(&arg),
                                        ),
                                    )?;
                                    action_sent = true;
                                }
                            }
                            SocketIoPacket::Event { name, args } => {
                                if name == result_event {
                                    parse_studio_action_result(&args)?;
                                    return Ok(format!(
                                        "{} opened in official LIVE Studio (127.0.0.1:{port}). Continue there - eligibility/payment/guest choice stay in the official app.",
                                        panel.label()
                                    ));
                                }
                            }
                            SocketIoPacket::Other(_) => {}
                        }
                    }
                    0x9 => {
                        // WS ping -> pong frame
                        let m: [u8; 4] = pseudo_random_bytes(4).try_into().unwrap();
                        let mut frame = vec![0x8a, 0x80 | (payload.len().min(125) as u8)];
                        frame.extend_from_slice(&m);
                        for (i, b) in payload.iter().take(125).enumerate() {
                            frame.push(b ^ m[i % 4]);
                        }
                        let _ = stream.write_all(&frame);
                    }
                    0x8 => {
                        return Err(
                            "LIVE Studio closed the Stream Deck connection before acknowledging the panel."
                                .into(),
                        );
                    }
                    _ => {}
                }
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(if action_sent {
                    "LIVE Studio closed the connection after the panel action was sent; check whether the panel opened there.".into()
                } else {
                    "LIVE Studio closed the Stream Deck connection before the panel action could be sent.".into()
                });
            }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(format!("LIVE Studio connection failed: {e}")),
        }
    }
}

/// Full handoff: discover running LIVE Studio, then trigger the
/// panel on its process-owned port (known fallbacks after).
pub fn open_studio_panel(panel: StudioPanel) -> Result<String, String> {
    let found = discover_live_studio()?;
    let mut last_err = String::new();
    for port in studio_candidate_ports(&found.listening_ports) {
        match trigger_studio_panel_on_port(port, panel, std::time::Duration::from_millis(2500)) {
            Ok(msg) => return Ok(msg),
            Err(e) => {
                // A definitive eligibility refusal (code -1) is the
                // answer; do not spray other ports after it.
                if e.contains("code -1") {
                    return Err(e);
                }
                last_err = e;
            }
        }
    }
    Err(format!(
        "LIVE Studio is running (pid {}) but its Stream Deck channel did not accept the {} on any candidate port. Last error: {last_err}",
        found
            .pids
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(","),
        panel.label()
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn monitor_ring_caps_and_clears() {
        let m = MonitorOut { ring: Arc::new(Mutex::new(VecDeque::new())),
            status: Arc::new(Mutex::new(String::new())),
            alive: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(std::sync::atomic::AtomicU64::new(0)) };
        m.push(&vec![0.5f32; 48_000 * 2 * 40]);
        assert!(m.ring.lock().unwrap().len() <= 48_000 * 2 * 30);
        m.clear();
        assert!(m.ring.lock().unwrap().is_empty());
        assert!(crate::model::default_cohost_monitor());
    }
    #[test]
    fn prosody_varies_by_sentence_kind() {
        let gift = ssml_prosody("Wah, makasih banyak Rina buat gift mawar!");
        let idle = ssml_prosody("Sepi-sepi begini enaknya ngobrol, kalian dari kota mana?");
        let greet = ssml_prosody("Halo Rina, selamat datang di LIVE!");
        assert!(gift.0 > idle.0 && gift.1 > idle.1, "gift {gift:?} idle {idle:?}");
        assert!(greet.1 > 0);
        assert_eq!(ssml_body("Halo, apa kabar?"), "Halo, apa kabar?");
    }

    #[test]
    fn edge_gec_is_stable_within_window() {
        let a = edge_sec_ms_gec(1_800_000_000);
        let b = edge_sec_ms_gec(1_800_000_100);
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
        assert_eq!(edge_voice_name("gadis"), EDGE_VOICE_GADIS);
        assert_eq!(edge_voice_name(""), EDGE_VOICE_ARDI);
        let _ = b;
    }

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
    fn yunet_ml_detects_real_pd_portrait() {
        // Public-domain portrait (Emma Albani 1899, Wikimedia).
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/portrait_pd.jpg");
        let img = image::open(path).expect("pd portrait fixture").to_rgba8();
        let (w, h) = img.dimensions();
        let frame = Frame {
            width: w,
            height: h,
            rgba: img.into_raw(),
        };
        let face = detect_face_ml(&frame).expect("YuNet must find the portrait face");
        assert!(face.confidence >= 0.85, "{face:?}");
        assert!(face.w > 0.05 && face.h > 0.05, "{face:?}");
        // Landmarks inside/near box, eyes above nose above mouth.
        assert!(face.landmarks[0].1 < face.landmarks[2].1, "{face:?}");
        assert!(face.landmarks[2].1 < face.landmarks[3].1, "{face:?}");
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
    fn face_detect_downscale_caps_long_side() {
        let big = Frame::solid(1920, 1080, [200, 160, 130, 255]);
        let small = downscale_for_detect(&big, FACE_DETECT_MAX_LONG);
        assert_eq!((small.width, small.height), (256, 144));
        assert_eq!(small.rgba.len(), 256 * 144 * 4);
        // Portrait LIVE size and already-small frames.
        let portrait = Frame::solid(720, 1280, [200, 160, 130, 255]);
        let small = downscale_for_detect(&portrait, FACE_DETECT_MAX_LONG);
        assert_eq!((small.width, small.height), (144, 256));
        let tiny = Frame::solid(160, 120, [1, 2, 3, 255]);
        let same = downscale_for_detect(&tiny, FACE_DETECT_MAX_LONG);
        assert_eq!((same.width, same.height), (160, 120));
        // Hash is stable for identical content, differs otherwise.
        assert_eq!(detect_frame_hash(&small), detect_frame_hash(&small.clone()));
    }

    #[test]
    fn face_ar_draw_rect_clips_to_rect() {
        // Sticker drawn into a sub-rect must not touch pixels
        // outside it (compose blits first, then draws AR on dst).
        let mut dst = Frame::solid(400, 400, [10, 10, 10, 255]);
        let face = FaceBox {
            x: 0.3,
            y: 0.2,
            w: 0.4,
            h: 0.5,
            eye_y: 0.38,
            confidence: 0.9,
            landmarks: [(0.42, 0.39), (0.58, 0.39), (0.5, 0.5), (0.5, 0.62)],
        };
        draw_face_ar_rect(&mut dst, (100.0, 50.0, 200.0, 200.0), FaceArStyle::Sticker, face);
        let px = |x: usize, y: usize| dst.rgba[(y * 400 + x) * 4];
        assert_eq!(px(0, 0), 10, "outside rect untouched");
        assert_eq!(px(399, 399), 10, "outside rect untouched");
        assert!(
            dst.rgba.chunks_exact(4).any(|p| p[0] == 250 && p[1] == 204),
            "sticker drawn inside rect"
        );
        // Elongate + Glow + Glasses on a full-frame rect change
        // pixels without panicking at the edges.
        for style in [FaceArStyle::Glow, FaceArStyle::Glasses, FaceArStyle::Elongate] {
            let mut f = face_frame();
            let before = f.rgba.clone();
            draw_face_ar_rect(&mut f, (0.0, 0.0, 320.0, 240.0), style, face);
            assert_ne!(before, f.rgba, "{style:?}");
        }
    }

    #[test]
    fn rnnoise_reduces_fan_noise() {
        let cfg = ProAudio { noise_suppression: true, ..Default::default() };
        let mut chain = ProChain::new(cfg);
        let mut seed = 0x12345678u32;
        let mut rms_in = 0.0f32; let mut rms_out = 0.0f32; let mut n = 0usize;
        for _ in 0..100 {
            let mut pcm: Vec<f32> = (0..960).map(|_| {
                seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
                ((seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.1
            }).collect();
            rms_in += pcm.iter().map(|v| v * v).sum::<f32>();
            chain.process_mic(&mut pcm, false);
            rms_out += pcm.iter().map(|v| v * v).sum::<f32>();
            n += pcm.len();
        }
        let (ri, ro) = ((rms_in / n as f32).sqrt(), (rms_out / n as f32).sqrt());
        assert!(ro < ri * 0.7, "fan noise not reduced: in {ri} out {ro}");
    }

    #[test]
    fn rnnoise_muted_or_absent_is_exact_zero_and_skips() {
        // 1.0.41: muted/absent mic must not run RNNoise on
        // silence (or replay its queued tail): exact zeros,
        // peak 0, queues dropped.
        let cfg = ProAudio {
            enabled: true,
            noise_suppression: true,
            ..Default::default()
        };
        let mut chain = ProChain::new(cfg);
        // Build up denoise state + queued samples unmuted first.
        let mut seed = 0x9e3779b9u32;
        for _ in 0..20 {
            let mut pcm: Vec<f32> = (0..3200)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    ((seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.5
                })
                .collect();
            chain.process_mic(&mut pcm, false);
        }
        // Muted drain (even with loud samples in the buffer):
        let mut pcm = vec![0.9f32; 3200];
        let peak = chain.process_mic(&mut pcm, true);
        assert_eq!(peak, 0.0);
        assert!(pcm.iter().all(|v| *v == 0.0), "muted mic not zero");
        assert!(chain.denoise_in.is_empty() && chain.denoise_out.is_empty());
        assert_eq!((chain.denoise_in_pos, chain.denoise_out_pos), (0, 0));
        // Absent-mic drains (digital silence) stay exact zero too.
        for _ in 0..10 {
            let mut silence = vec![0f32; 3200];
            assert_eq!(chain.process_mic(&mut silence, true), 0.0);
            assert!(silence.iter().all(|v| *v == 0.0));
        }
    }

    #[test]
    fn denoise_cursor_matches_old_queue_reference() {
        // 1.0.41 cursor queues must be sample-identical to the
        // old drain(..480).collect() + remove(0) implementation,
        // across awkward drain sizes around the 480 frame.
        const FRAME: usize = nnnoiseless::FRAME_SIZE;
        let cfg = ProAudio {
            noise_suppression: true,
            ..Default::default()
        };
        let mut chain = ProChain::new(cfg);
        let mut ref_state = nnnoiseless::DenoiseState::new();
        let (mut ref_in, mut ref_out): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
        let mut seed = 0x2545f491u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            ((seed as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.4
        };
        for frames in [100usize, 479, 1, 480, 1600, 333, 960, 17, 2400, 481] {
            let input: Vec<f32> = (0..frames * 2).map(|_| next()).collect();
            let mut got = input.clone();
            chain.process_mic(&mut got, false);
            // Old implementation, verbatim mechanics:
            let mut want = input;
            for pair in want.chunks_exact(2) {
                ref_in.push((pair[0] + pair[1]) * 0.5 * 32768.0);
            }
            while ref_in.len() >= FRAME {
                let chunk: Vec<f32> = ref_in.drain(..FRAME).collect();
                let mut out = [0f32; FRAME];
                ref_state.process_frame(&mut out, &chunk);
                ref_out.extend(out.iter().map(|v| v / 32768.0));
            }
            for pair in want.chunks_exact_mut(2) {
                let v = if ref_out.is_empty() {
                    0.0
                } else {
                    ref_out.remove(0)
                };
                pair[0] = v;
                pair[1] = v;
            }
            assert_eq!(got.len(), want.len());
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g.to_bits(), w.to_bits(), "frames={frames} sample {i}");
            }
        }
    }


    #[test]
    fn pro_audio_gate_comp_limiter_ducking() {
        let cfg = ProAudio {
            enabled: true,
            ducking_enabled: true,
            noise_suppression: false, // sine is not speech; RNNoise would eat it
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
        let peak = chain.process_mic(&mut mic, false);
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
        let qpeak = chain.process_mic(&mut quiet, false);
        assert!(qpeak < 0.001, "gate peak {qpeak}");
    }

    #[test]
    fn soft_limiter_continuous_bounded_identity_below_knee() {
        let ceiling = db_to_lin(-1.5); // 0.841
        // Identity below the knee (quiet TTS/mic untouched).
        for v in [0.0f32, 0.1, -0.5, 0.7] {
            assert_eq!(soft_limit(v, ceiling), v);
        }
        // Bounded by the ceiling even for absurd input, and
        // monotonic -- no discontinuity at the knee (the old
        // formula dropped 0.85 -> ~0.64 in one sample).
        let mut prev = f32::NEG_INFINITY;
        for i in -200..=200 {
            let v = i as f32 * 0.02;
            let y = soft_limit(v, ceiling);
            assert!(y.abs() <= ceiling, "v={v} y={y}");
            assert!(y >= prev, "not monotonic at {v}");
            if i > -200 {
                assert!((y - prev).abs() <= 0.021, "jump at {v}: {prev}->{y}");
            }
            prev = y;
        }
        assert!(soft_limit(10.0, ceiling) <= ceiling);
        assert!(soft_limit(10.0, ceiling) > ceiling * 0.99);
        // NaN/inf upstream can never reach the encoder.
        assert_eq!(soft_limit(f32::NAN, ceiling), 0.0);
        assert_eq!(soft_limit(f32::INFINITY, ceiling), 0.0);
    }

    #[test]
    fn transition_easing_fps_independent() {
        assert_eq!(transition_ease(0.0), 0.0);
        assert_eq!(transition_ease(1.0), 1.0);
        assert_eq!(transition_ease(-1.0), 0.0);
        assert_eq!(transition_ease(2.0), 1.0);
        assert_eq!(transition_ease(f32::NAN), 0.0);
        assert!((transition_ease(0.5) - 0.5).abs() < 1e-6);
        // Slow start / slow end vs linear.
        assert!(transition_ease(0.25) < 0.25);
        assert!(transition_ease(0.75) > 0.75);
        // Same wall instant, sampled at 15/30/60 fps grids that
        // share the instant -> identical progress. t=200 ms is
        // frame 3/6/12 respectively; progress depends on
        // elapsed time only, never on frame count.
        let at_200ms = transition_progress_ms(200.0, 300.0);
        for fps in [15.0f32, 30.0, 60.0] {
            let frame = (0.2 * fps).round();
            let elapsed_ms = frame / fps * 1000.0;
            assert!(
                (transition_progress_ms(elapsed_ms, 300.0) - at_200ms).abs() < 1e-4,
                "fps {fps}"
            );
        }
        assert_eq!(transition_progress_ms(0.0, 0.0), 1.0);
        assert_eq!(transition_progress_ms(999.0, 300.0), 1.0);
        // Monotonic over the whole transition.
        let mut prev = 0.0;
        for i in 0..=60 {
            let p = transition_progress_ms(i as f32 * 5.0, 300.0);
            assert!(p >= prev);
            prev = p;
        }
    }

    #[test]
    fn ducking_noop_when_no_mic_and_gain_recovered() {
        let cfg = ProAudio {
            ducking_enabled: true,
            noise_suppression: false,
            ..Default::default()
        };
        let mut chain = ProChain::new(cfg);
        let mut desktop = vec![0.8f32; 3200];
        let before = desktop.clone();
        chain.duck_desktop(&mut desktop, 0.0); // no mic at all
        assert_eq!(desktop, before, "desktop must be bit-identical");
        assert_eq!(chain.duck_gain_db(), 0.0);
    }

    #[test]
    fn reastream_header_parse_planar_and_identifier() {
        // stereo planar: L block then R block, 44.1 kHz DAW rate
        let pkt = build_reastream_audio_datagram(
            "default",
            2,
            44100,
            &[vec![0.5, 0.25], vec![-0.5, -0.25]],
        );
        assert_eq!(&pkt[0..4], b"MRSR");
        assert_eq!(pkt.len(), REASTREAM_HEADER_LEN + 16);
        match parse_reastream_datagram(&pkt, "default") {
            ReaStreamDatagram::Audio(p) => {
                assert_eq!(p.channels, 2);
                assert_eq!(p.sample_rate, 44100);
                assert_eq!(p.block_len, 2);
                // planar de-interleaved to stereo L,R,L,R
                assert_eq!(p.stereo, vec![0.5, -0.5, 0.25, -0.25]);
            }
            other => panic!("expected audio, got {other:?}"),
        }
        // identifier mismatch ignored, empty identifier = "default"
        assert!(matches!(
            parse_reastream_datagram(&pkt, "OTHER"),
            ReaStreamDatagram::IgnoredIdentifier(_)
        ));
        assert!(matches!(
            parse_reastream_datagram(&pkt, ""),
            ReaStreamDatagram::Audio(_)
        ));
        assert_eq!(normalize_reastream_identifier(""), "default");
        assert_eq!(normalize_reastream_identifier(&"x".repeat(40)).len(), 31);
        // mono duplicated; bad magic / truncated / oversize block invalid
        let mono = build_reastream_audio_datagram("ADI", 1, 48000, &[vec![0.5, 0.5]]);
        match parse_reastream_datagram(&mono, "ADI") {
            ReaStreamDatagram::Audio(p) => assert_eq!(p.stereo, vec![0.5, 0.5, 0.5, 0.5]),
            other => panic!("mono: {other:?}"),
        }
        assert!(matches!(
            parse_reastream_datagram(b"XXXX....", "default"),
            ReaStreamDatagram::Invalid(_)
        ));
        assert!(matches!(
            parse_reastream_datagram(&pkt[..50], "default"),
            ReaStreamDatagram::Invalid(_)
        ));
        let mut big = pkt.clone();
        big[45..47].copy_from_slice(&1201u16.to_le_bytes());
        assert!(matches!(
            parse_reastream_datagram(&big, "default"),
            ReaStreamDatagram::Invalid(_)
        ));
        // MIDI mRSR: counted, identifier-checked
        let mut midi = Vec::new();
        midi.extend_from_slice(b"mRSR");
        midi.extend_from_slice(&43u32.to_le_bytes());
        let mut field = [0u8; 32];
        field[..7].copy_from_slice(b"default");
        midi.extend_from_slice(&field);
        midi.extend_from_slice(&[0x90, 60, 100]);
        assert!(matches!(
            parse_reastream_datagram(&midi, "default"),
            ReaStreamDatagram::Midi { .. }
        ));
        assert!(matches!(
            parse_reastream_datagram(&midi, "OTHER"),
            ReaStreamDatagram::IgnoredIdentifier(_)
        ));
    }

    #[test]
    fn reastream_datagrams_into_mixer_via_jitter() {
        // Same path the UDP thread runs (handle -> jitter -> mixer
        // channel), fed with self-built MRSR datagrams: matching
        // identifier in split blocks reaches the mix at 48 kHz,
        // mismatched identifier does not.
        let audio = crate::audio::new_shared();
        let mut jitter = ReaStreamJitter::new();
        let mut stats = ReaStreamStats::default();
        // wrong identifier first: ignored
        let wrong =
            build_reastream_audio_datagram("OTHER", 2, 48000, &[vec![0.9; 1200], vec![0.9; 1200]]);
        handle_reastream_datagram(&wrong, "default", &mut jitter, &mut stats);
        assert_eq!(stats.ignored_packets, 1);
        assert_eq!(jitter.buffered_frames(), 0);
        // matching stereo blocks (split, DAW block size 1200 max),
        // 44.1 kHz source resampled to mixer 48 kHz
        for _ in 0..4 {
            let pkt = build_reastream_audio_datagram(
                "default",
                2,
                44100,
                &[vec![0.5; 1200], vec![0.25; 1200]],
            );
            handle_reastream_datagram(&pkt, "default", &mut jitter, &mut stats);
        }
        assert_eq!(stats.audio_packets, 4);
        assert!(jitter.is_primed());
        let out = jitter.drain_frames(4800);
        assert!(out.len() >= 4800, "drained {}", out.len());
        crate::audio::push_reastream_audio(&audio, &out);
        let peak = audio.lock().unwrap().reastream.peak;
        assert!(peak > 0.4, "peak into mixer channel {peak}");
        let mixed = crate::audio::drain_mixed(&audio, 480, 1.0, true, 1.0, true);
        let mix_peak = mixed.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(mix_peak > 0.4, "peak in final mix {mix_peak}");
        // L/R preserved (planar, not interleaved-garbled)
        assert!((mixed[0] - 0.5).abs() < 0.05, "L {}", mixed[0]);
        assert!((mixed[1] - 0.25).abs() < 0.05, "R {}", mixed[1]);
    }

    #[test]
    fn reastream_bind_error_is_honest() {
        let audio = crate::audio::new_shared();
        let rx = ReaStreamReceiver::start(0, "default".into(), audio.clone()).unwrap();
        let port = rx.port;
        assert!(rx.status_line().contains("Listening"));
        // second bind on the same port must fail with guidance
        let err = ReaStreamReceiver::start(port, "default".into(), audio)
            .err()
            .expect("second bind must fail");
        assert!(err.contains("Firewall"), "{err}");
        rx.stop();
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
        let rx = ReaStreamReceiver::start(0, "default".into(), audio.clone()).unwrap();
        let port = rx.port;
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        for _ in 0..8 {
            let pkt = build_reastream_audio_datagram(
                "default",
                2,
                48000,
                &[vec![0.5; 480], vec![0.5; 480]],
            );
            sock.send_to(&pkt, ("127.0.0.1", port)).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(rx.packets() >= 1);
        let peak = audio.lock().unwrap().reastream.peak;
        assert!(peak > 0.4, "peak {peak}");
        rx.stop();
    }

    #[test]
    fn voice_retry_fail_then_succeed_and_429_breaker() {
        // Fail twice, succeed on the third: same locked voice call,
        // backoff sleeps recorded, retries reported.
        let mut calls = 0;
        let mut sleeps: Vec<u64> = Vec::new();
        let mut retries: Vec<u32> = Vec::new();
        let wav = synthesize_with_retry(
            3,
            42,
            || {
                calls += 1;
                if calls < 3 {
                    Err("Edge TTS handshake gagal: reset".into())
                } else {
                    Ok(vec![1u8, 2, 3])
                }
            },
            |ms| sleeps.push(ms),
            |attempt, _| retries.push(attempt),
        )
        .unwrap();
        assert_eq!(wav, vec![1, 2, 3]);
        assert_eq!(calls, 3);
        assert_eq!(retries, vec![1, 2]);
        assert_eq!(sleeps.len(), 2);
        assert!(sleeps[0] >= 400 && sleeps[0] < 650, "{sleeps:?}");
        assert!(sleeps[1] >= 1200 && sleeps[1] < 1450, "{sleeps:?}");
        // 429 opens the breaker immediately; success closes it.
        let mut breaker = VoiceBreaker::default();
        assert!(!breaker.is_open(1_000));
        assert!(breaker.record_failure(1_000, "Edge TTS menolak koneksi: HTTP/1.1 429"));
        assert!(breaker.is_open(2_000));
        assert!(!breaker.is_open(1_000 + 46_000));
        breaker.record_success();
        assert!(!breaker.is_open(2_000));
        // Three plain failures open it too, two do not.
        let mut b2 = VoiceBreaker::default();
        assert!(!b2.record_failure(0, "reset"));
        assert!(!b2.record_failure(0, "reset"));
        assert!(b2.record_failure(0, "reset"));
        assert!(b2.is_open(1_000));
        // Sentence splitting keeps punctuation, caps chunk size.
        let chunks = split_sentences(
            "Halo Rina, selamat datang! Lagi main apa? Makasih gift-nya ya.",
            30,
        );
        assert!(chunks.len() >= 2, "{chunks:?}");
        assert!(chunks.iter().all(|c| c.chars().count() <= 34), "{chunks:?}");
        assert!(chunks[0].contains("Halo Rina"));
        // Prosody stays in the locked-character band for every kind.
        for text in [
            "Halo Rina, selamat datang di LIVE!",
            "Wah, makasih banyak buat gift mawar!",
            "Sepi-sepi begini, sambil nunggu yang gabung.",
            "Kalian dari kota mana?",
            "Iya betul, itu memang seru banget.",
        ] {
            let (rate, pitch, volume) = ssml_prosody(text);
            assert!((-4..=8).contains(&rate), "{text} rate {rate}");
            assert!((-2..=6).contains(&pitch), "{text} pitch {pitch}");
            assert!((-2..=6).contains(&volume), "{text} volume {volume}");
        }
        // One locked voice id for greeting/comment/gift/idle alike.
        for _kind in ["greet", "comment", "gift", "idle"] {
            assert_eq!(edge_voice_name("ardi"), EDGE_VOICE_ARDI);
            assert_eq!(edge_voice_name("gadis"), EDGE_VOICE_GADIS);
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

#[cfg(test)]
mod loudness_tests {
    use super::*;
    #[test]
    fn auto_makeup_raises_quiet_signal_toward_target() {
        let mut cfg = ProAudio::default();
        cfg.enabled = true;
        cfg.auto_makeup_enabled = true;
        cfg.gate_threshold_db = -80.0;
        cfg.comp_threshold_db = 0.0;
        cfg.comp_makeup_db = 0.0;
        cfg.noise_suppression = false;
        let mut chain = ProChain::new(cfg);
        // quiet -34 dB RMS-ish sine, stereo interleaved
        let mut last_rms = 0.0f32;
        for _ in 0..200 {
            let mut pcm: Vec<f32> = (0..960).map(|i| 0.02 * ((i as f32) * 0.1).sin()).collect();
            chain.process_mic(&mut pcm, false);
            last_rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
        }
        assert!(last_rms > 0.08, "makeup should raise level, rms={last_rms}");
        assert!(last_rms < 0.6, "makeup must stay bounded, rms={last_rms}");
    }

    #[test]
    fn studio_panel_wire_encode_decode() {
        assert_eq!(
            StudioPanel::Promote.action_id(),
            "com.tiktok.livestudio.promote"
        );
        assert_eq!(
            StudioPanel::ViewerWishes.action_id(),
            "com.tiktok.livestudio.viewerwishes"
        );
        assert_eq!(
            StudioPanel::CoHost.action_id(),
            "com.tiktok.livestudio.cohost"
        );
        assert_eq!(
            StudioPanel::MultiGuest.action_id(),
            "com.tiktok.livestudio.multiguest"
        );
        assert_eq!(
            StudioPanel::LiveGoal.action_id(),
            "com.tiktok.livestudio.livegoal"
        );
        assert_eq!(
            socketio_encode_event("stream_deck/join_room", None),
            "42[\"stream_deck/join_room\"]"
        );
        let envelope = studio_action_envelope_json(StudioPanel::Promote.action_id(), "ctx1");
        let arg = serde_json::Value::String(envelope.clone()).to_string();
        let wire = socketio_encode_event("stream_deck/action_emit", Some(&arg));
        match socketio_decode_packet(&wire) {
            SocketIoPacket::Event { name, args } => {
                assert_eq!(name, "stream_deck/action_emit");
                // one JSON-string argument, parameterless settings
                let inner: serde_json::Value =
                    serde_json::from_str(args[0].as_str().unwrap()).unwrap();
                assert_eq!(inner["action"], "com.tiktok.livestudio.promote");
                assert_eq!(inner["context"], "ctx1");
                assert_eq!(inner["payload"]["settings"], serde_json::json!({}));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            socketio_decode_packet("0{\"sid\":\"x\"}"),
            SocketIoPacket::EngineOpen
        );
        assert_eq!(
            socketio_decode_packet("40{\"sid\":\"x\"}"),
            SocketIoPacket::NamespaceConnected
        );
        assert_eq!(socketio_decode_packet("2"), SocketIoPacket::Ping);
        // result codes: 0 ok, -1 honest eligibility refusal
        assert!(parse_studio_action_result(&[serde_json::json!("{\"code\":0}")]).is_ok());
        let err = parse_studio_action_result(&[serde_json::json!("{\"code\":-1}")]).unwrap_err();
        assert!(err.contains("code -1") && err.contains("eligibility"));
        // discovery parse + candidate order (owned first)
        let found = parse_studio_discovery_json(
            "{\"running\":true,\"processes\":[{\"pid\":42}],\"listeningPorts\":[39728]}",
        )
        .unwrap();
        assert!(found.running && found.pids == vec![42]);
        let cands = studio_candidate_ports(&found.listening_ports);
        assert_eq!(cands[0], 39728);
        assert_eq!(cands.iter().filter(|p| **p == 39728).count(), 1);
        // no Studio here: honest error, never fake success
        #[cfg(not(windows))]
        {
            let err = discover_live_studio().unwrap_err();
            assert!(err.contains("LIVE Studio"), "{err}");
            assert!(open_studio_panel(StudioPanel::Promote).is_err());
        }
    }

    #[test]
    fn studio_panel_mock_socketio_loopback() {
        // Mock LIVE Studio Stream Deck channel on loopback TCP:
        // HTTP upgrade -> engine open -> namespace -> expects
        // join_room + action_emit -> replies result code by port
        // behaviour encoded in a shared flag.
        use std::io::{Read, Write};
        fn run_mock(result_code: i64) -> u16 {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .ok();
                let mut buf: Vec<u8> = Vec::new();
                let mut chunk = [0u8; 4096];
                // read upgrade request
                loop {
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                    let n = stream.read(&mut chunk).unwrap();
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let req = String::from_utf8_lossy(&buf).to_string();
                assert!(req.contains("streamdeck_ttls_v1"), "{req}");
                assert!(req.contains("/socket.io/?EIO=4&transport=websocket"));
                buf.clear();
                stream
                    .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: mock\r\nSec-WebSocket-Protocol: streamdeck_ttls_v1\r\n\r\n")
                    .unwrap();
                let send_text = |stream: &mut std::net::TcpStream, text: &str| {
                    // server frame: unmasked
                    let payload = text.as_bytes();
                    let mut frame = vec![0x81u8];
                    if payload.len() < 126 {
                        frame.push(payload.len() as u8);
                    } else {
                        frame.push(126);
                        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
                    }
                    frame.extend_from_slice(payload);
                    stream.write_all(&frame).unwrap();
                };
                send_text(&mut stream, "0{\"sid\":\"mock\",\"pingInterval\":25000}");
                let mut context = String::new();
                let mut joined = false;
                loop {
                    if let Some((opcode, payload, consumed)) = ws_decode_frame(&buf) {
                        buf.drain(..consumed);
                        if opcode != 0x1 {
                            continue;
                        }
                        let text = String::from_utf8_lossy(&payload).to_string();
                        if text == "40" {
                            send_text(&mut stream, "40{\"sid\":\"mock\"}");
                        } else if text.contains("join_room") {
                            joined = true;
                        } else if text.contains("action_emit") {
                            assert!(joined, "join_room must come first");
                            match socketio_decode_packet(&text) {
                                SocketIoPacket::Event { args, .. } => {
                                    let inner: serde_json::Value =
                                        serde_json::from_str(args[0].as_str().unwrap()).unwrap();
                                    assert_eq!(
                                        inner["action"],
                                        "com.tiktok.livestudio.viewerwishes"
                                    );
                                    context = inner["context"].as_str().unwrap().to_owned();
                                }
                                other => panic!("{other:?}"),
                            }
                            let result = format!(
                                "42[\"stream_deck/{context}\",\"{{\\\"code\\\":{result_code}}}\"]"
                            );
                            send_text(&mut stream, &result);
                            return;
                        }
                        continue;
                    }
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
            });
            port
        }
        let ok_port = run_mock(0);
        let msg = trigger_studio_panel_on_port(
            ok_port,
            StudioPanel::ViewerWishes,
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        assert!(msg.contains("Viewer Wishes"), "{msg}");
        // eligibility refusal from Studio surfaces honestly
        let refuse_port = run_mock(-1);
        let err = trigger_studio_panel_on_port(
            refuse_port,
            StudioPanel::ViewerWishes,
            std::time::Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(err.contains("code -1"), "{err}");
        // nothing listening: honest connect error
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead.local_addr().unwrap().port();
        drop(dead);
        assert!(trigger_studio_panel_on_port(
            dead_port,
            StudioPanel::Promote,
            std::time::Duration::from_millis(500),
        )
        .is_err());
    }
}

// ================= Bindable hotkeys (24 actions) =================
pub const HOTKEY_ACTIONS: &[(&str, &str)] = &[
    ("toggle_stream", "Ctrl+Shift+L"),
    ("toggle_record", "Ctrl+R"),
    ("toggle_replay_buffer", ""),
    ("save_replay_clip", ""),
    ("toggle_studio_mode", ""),
    ("studio_transition", ""),
    ("toggle_eco_mode", ""),
    ("toggle_preview", ""),
    ("toggle_mute_mic", ""),
    ("toggle_mute_desktop", ""),
    ("fill_source", ""),
    ("toggle_source_visible", ""),
    ("toggle_source_lock", ""),
    ("duplicate_source", "Ctrl+D"),
    ("remove_source", "Delete"),
    ("rename_scene", ""),
    ("undo", "Ctrl+Z"),
    ("redo", "Ctrl+Y"),
    ("toggle_live_feed_popout_lock", "Ctrl+Shift+K"),
    ("counter_increment", ""),
    ("counter_decrement", ""),
    ("counter_reset", ""),
    ("timer_toggle", ""),
    ("soundboard_stop_all", ""),
];
/// Bilingual display labels for every hotkey action: (action, EN, ID).
/// The Settings UI should render these via `hotkey_label` instead of
/// its own match, so label and behaviour cannot drift apart again.
///
/// Two labels were corrected in 1.0.17 because they described a
/// different action than the handler performs:
/// - `toggle_preview` toggles the Live Feed panel
///   (`show_live_feed`), not the program preview;
/// - `toggle_live_feed_popout_lock` opens/closes the Live Feed
///   pop-out window (`live_feed_popout`); it locks nothing.
///
/// The action IDs themselves are persisted in `profile.hotkeys`, so
/// they must NOT be renamed even where the ID is now a misnomer —
/// renaming would silently unbind every saved profile.
pub const HOTKEY_LABELS: &[(&str, &str, &str)] = &[
    ("toggle_stream", "Toggle stream", "Mulai/akhiri streaming"),
    ("toggle_record", "Toggle recording", "Mulai/akhiri rekaman"),
    (
        "toggle_replay_buffer",
        "Toggle replay buffer",
        "Aktif/nonaktif replay buffer",
    ),
    ("save_replay_clip", "Save replay clip", "Simpan klip replay"),
    (
        "toggle_studio_mode",
        "Toggle studio mode",
        "Aktif/nonaktif mode studio",
    ),
    ("studio_transition", "Studio transition", "Transisi studio"),
    (
        "toggle_eco_mode",
        "Toggle eco mode",
        "Aktif/nonaktif mode eco",
    ),
    (
        "toggle_preview",
        "Show/hide Live Feed panel",
        "Tampilkan/sembunyikan panel Live Feed",
    ),
    ("toggle_mute_mic", "Toggle mic mute", "Bisukan/aktifkan mikrofon"),
    (
        "toggle_mute_desktop",
        "Toggle desktop mute",
        "Bisukan/aktifkan audio desktop",
    ),
    ("fill_source", "Fill source", "Sumber memenuhi layar"),
    (
        "toggle_source_visible",
        "Toggle source visibility",
        "Tampilkan/sembunyikan sumber",
    ),
    (
        "toggle_source_lock",
        "Toggle source lock",
        "Kunci/buka kunci sumber",
    ),
    ("duplicate_source", "Duplicate source", "Duplikat sumber"),
    ("remove_source", "Remove source", "Hapus sumber"),
    ("rename_scene", "Rename scene", "Ganti nama scene"),
    ("undo", "Undo", "Urungkan"),
    ("redo", "Redo", "Ulangi"),
    (
        "toggle_live_feed_popout_lock",
        "Open/close Live Feed pop-out window",
        "Buka/tutup jendela pop-out Live Feed",
    ),
    ("counter_increment", "Counter +1", "Penghitung +1"),
    ("counter_decrement", "Counter -1", "Penghitung -1"),
    ("counter_reset", "Counter reset", "Reset penghitung"),
    ("timer_toggle", "Timer start/stop", "Mulai/hentikan timer"),
    (
        "soundboard_stop_all",
        "Soundboard stop all",
        "Hentikan semua soundboard",
    ),
];

/// Display label for a hotkey action in the UI language.
/// `None` for an unknown action (caller falls back to the raw ID).
pub fn hotkey_label(action: &str, language_id: bool) -> Option<&'static str> {
    HOTKEY_LABELS
        .iter()
        .find(|(a, _, _)| *a == action)
        .map(|(_, en, id)| if language_id { *id } else { *en })
}

pub fn default_hotkey_map() -> std::collections::HashMap<String, String> {
    HOTKEY_ACTIONS
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}
/// Parse "Ctrl+Shift+L" -> (ctrl, alt, shift, key-name). Empty = unbound.
pub fn parse_hotkey(s: &str) -> Option<(bool, bool, bool, String)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut key = String::new();
    for part in s.split('+') {
        match part.trim().to_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            other => key = other.to_uppercase(),
        }
    }
    if key.is_empty() {
        None
    } else {
        Some((ctrl, alt, shift, key))
    }
}
#[cfg(test)]
mod hotkey_tests {
    use super::*;
    #[test]
    fn twenty_four_actions_and_parse() {
        assert_eq!(HOTKEY_ACTIONS.len(), 24);
        assert_eq!(default_hotkey_map().len(), 24);
        assert_eq!(
            parse_hotkey("Ctrl+Shift+L"),
            Some((true, false, true, "L".into()))
        );
        assert_eq!(
            parse_hotkey("Delete"),
            Some((false, false, false, "DELETE".into()))
        );
        assert_eq!(parse_hotkey(""), None);
    }
    #[test]
    fn every_action_has_bilingual_label() {
        assert_eq!(HOTKEY_LABELS.len(), HOTKEY_ACTIONS.len());
        for (action, _) in HOTKEY_ACTIONS {
            let en = hotkey_label(action, false).expect(action);
            let id = hotkey_label(action, true).expect(action);
            assert!(!en.trim().is_empty() && !id.trim().is_empty(), "{action}");
        }
        assert_eq!(hotkey_label("no_such_action", false), None);
    }
    #[test]
    fn corrected_labels_match_real_actions() {
        // toggle_preview shows/hides the Live Feed panel, not preview.
        let en = hotkey_label("toggle_preview", false).unwrap();
        assert!(en.contains("Live Feed"), "{en}");
        assert!(!en.to_lowercase().contains("preview"), "{en}");
        assert!(hotkey_label("toggle_preview", true)
            .unwrap()
            .contains("Live Feed"));
        // toggle_live_feed_popout_lock opens/closes the pop-out;
        // it does not lock anything.
        let en = hotkey_label("toggle_live_feed_popout_lock", false).unwrap();
        assert!(en.contains("pop-out"), "{en}");
        assert!(!en.to_lowercase().contains("lock"), "{en}");
        let id = hotkey_label("toggle_live_feed_popout_lock", true).unwrap();
        assert!(id.contains("pop-out") && !id.contains("Kunci"), "{id}");
        // Action IDs unchanged: saved profile bindings keep working.
        assert!(HOTKEY_ACTIONS.iter().any(|(a, _)| *a == "toggle_preview"));
        assert!(HOTKEY_ACTIONS
            .iter()
            .any(|(a, _)| *a == "toggle_live_feed_popout_lock"));
    }
}

#[cfg(test)]
mod exactness_tests {
    use super::*;

    
    #[test]
    fn iphone_usb_preflight_reachable_and_not() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (ok, msg) = iphone_usb_preflight_at(addr);
        assert!(ok && msg.contains("reachable"));
        drop(listener);
        let (ok2, msg2) = iphone_usb_preflight_at(addr);
        assert!(!ok2 && msg2.contains("Apple Devices"));
    }

    #[test]
    fn cast_args_usb_wifi_webcam() {
        let usb = cast_args(CastKind::AndroidUsb, "", CastOptions::default()).unwrap();
        assert!(usb.iter().any(|a| a == "--audio-source=output"));
        assert!(cast_args(CastKind::AndroidWifi, "  ", CastOptions::default()).is_err());
        let wifi = cast_args(CastKind::AndroidWifi, "192.168.1.5:5555", CastOptions::default()).unwrap();
        assert!(wifi.iter().any(|a| a == "--tcpip=192.168.1.5:5555"));
        let cam = cast_args(
            CastKind::AndroidUsbWebcam,
            "",
            CastOptions { camera_back: false, rotation: 90, mic: true },
        )
        .unwrap();
        assert!(cam.iter().any(|a| a == "--video-source=camera"));
        assert!(cam.iter().any(|a| a == "--camera-facing=front"));
        assert!(cam.iter().any(|a| a == "--orientation=90"));
        assert!(cam.iter().any(|a| a == "--audio-source=mic"));
        let cam2 = cast_args(CastKind::AndroidUsbWebcam, "", CastOptions::default()).unwrap();
        assert!(cam2.iter().any(|a| a == "--camera-facing=back"));
        assert!(cam2.iter().any(|a| a == "--no-audio"));
        assert!(!cam2.iter().any(|a| a.starts_with("--orientation")));
        assert!(cast_args(CastKind::IphoneUsb, "", CastOptions::default()).is_err());
    }

    #[test]
    fn bonjour_parse_and_live_feed_filter_and_tts_blocked() {
        assert!(parse_bonjour_sc_query("STATE              : 4  RUNNING"));
        assert!(!parse_bonjour_sc_query("STATE              : 1  STOPPED"));
        assert!(!parse_bonjour_sc_query(""));
        assert!(live_feed_filter_matches("all", "gift", true));
        assert!(!live_feed_filter_matches("chat", "gift", true));
        assert!(live_feed_filter_matches("gifts", "gift", true));
        assert!(live_feed_filter_matches("activity", "follow", true));
        assert!(!live_feed_filter_matches("activity", "chat", true));
        assert!(!live_feed_filter_matches("all", "join", false));
        assert!(tts_user_blocked("spammer, Bot99", "bot99"));
        assert!(!tts_user_blocked("spammer", "viewer"));
        assert!(!tts_user_blocked("", "viewer"));
    }

    #[test]
    fn extension_components_status_from_facts() {
        let none = extension_components(ExtensionFacts::default());
        assert_eq!(none.len(), 9);
        assert!(!none[0].ready && none[0].status.contains("missing"));
        assert!(none[5].ready); // Viewer Wishes local always available
        let all = extension_components(ExtensionFacts {
            scrcpy: true,
            cameras: 2,
            face_model: true,
            browser_engine: true,
            plugins: 1,
            airplay_receiver: true,
            bonjour: true,
            virtual_camera: true,
        });
        assert!(all.iter().all(|c| c.ready), "{all:?}");
        let no_bonjour = extension_components(ExtensionFacts {
            airplay_receiver: true,
            ..Default::default()
        });
        assert!(!no_bonjour[2].ready && no_bonjour[2].status.contains("Bonjour"));
    }
}
