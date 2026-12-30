//! CPU compositor: renders a scene into an RGBA frame.
//! Used for both preview (scaled by egui) and encoder input.

use crate::model::{Orientation, OutputPreset, Scene, Source, SourceKind};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// RGBA8, tightly packed
    pub rgba: Vec<u8>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        }
    }
}

// 1.0.52 frame-buffer pool: dropping a large frame returns its
// allocation to a small thread-local pool (max 2), and
// resize_to reuses it. Preview compose (UI thread) and capture
// frames otherwise allocate + free multi-MB buffers at frame
// rate, competing with the LIVE on a 2-core laptop. Buffers
// are fully repainted by every consumer (render fills the
// background; Frame::new zeroes), so no stale pixels leak.
thread_local! {
    static FRAME_POOL: std::cell::RefCell<Vec<Vec<u8>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl Drop for Frame {
    fn drop(&mut self) {
        if self.rgba.len() >= 256 * 1024 {
            let buf = std::mem::take(&mut self.rgba);
            let _ = FRAME_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                if pool.len() < 2 {
                    pool.push(buf);
                }
            });
        }
    }
}

impl Frame {
    pub fn new(width: u32, height: u32) -> Self {
        let mut f = Self::default();
        f.resize_to(width, height);
        f.rgba.fill(0);
        f
    }
    pub fn solid(width: u32, height: u32, c: [u8; 4]) -> Self {
        let mut f = Self::default();
        f.resize_to(width, height);
        f.fill_solid(c);
        f
    }
    /// Resize reusing the existing allocation when capacity allows
    /// (1.0.52 scratch frames: the engine composes into the same
    /// buffer every tick instead of allocating + zeroing a fresh
    /// multi-MB frame at output fps). Contents are NOT preserved
    /// semantically; callers repaint fully (render_scene_in_into
    /// fills the background first).
    pub fn resize_to(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        let needed = (width * height * 4) as usize;
        if self.rgba.capacity() < needed {
            // Take a pooled buffer that fits, if one is waiting.
            let pooled = FRAME_POOL.try_with(|pool| {
                let mut pool = pool.borrow_mut();
                pool.iter()
                    .position(|b| b.capacity() >= needed)
                    .map(|i| pool.swap_remove(i))
            });
            if let Ok(Some(buf)) = pooled {
                self.rgba = buf;
            }
        }
        self.rgba.resize(needed, 0);
    }
    /// Fill every pixel with one colour via exponential memcpy
    /// (fill 1 px, copy 4->8->16... bytes) instead of a per-pixel
    /// loop over the whole canvas every frame.
    pub fn fill_solid(&mut self, c: [u8; 4]) {
        let n = self.rgba.len() / 4 * 4;
        if n == 0 {
            return;
        }
        self.rgba[..4].copy_from_slice(&c);
        let mut filled = 4;
        while filled < n {
            let take = filled.min(n - filled);
            self.rgba.copy_within(0..take, filled);
            filled += take;
        }
    }
    /// Empty frame at an output preset's canvas size for one orientation.
    pub fn for_output(preset: OutputPreset, orientation: Orientation) -> Self {
        let (w, h) = preset.canvas_size(orientation);
        Self::new(w, h)
    }
}

/// Detect uniform near-black borders (emulator/scrcpy frame, letterbox)
/// and return crop fractions (l,t,r,b) that remove them. Returns None
/// when the frame is all dark or no meaningful border exists, so the
/// caller never crops real content by mistake.
pub fn auto_trim_crop(frame: &Frame) -> Option<(f32, f32, f32, f32)> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w < 16 || h < 16 || frame.rgba.len() < w * h * 4 {
        return None;
    }
    let dark = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        frame.rgba[i] < 24 && frame.rgba[i + 1] < 24 && frame.rgba[i + 2] < 24
    };
    let row_dark =
        |y: usize| (0..w).step_by(4).filter(|&x| dark(x, y)).count() * 20 >= (w / 4) * 19;
    let col_dark =
        |x: usize| (0..h).step_by(4).filter(|&y| dark(x, y)).count() * 20 >= (h / 4) * 19;
    let mut top = 0;
    while top < h / 2 && row_dark(top) {
        top += 1;
    }
    let mut bottom = 0;
    while bottom < h / 2 && row_dark(h - 1 - bottom) {
        bottom += 1;
    }
    let mut left = 0;
    while left < w / 2 && col_dark(left) {
        left += 1;
    }
    let mut right = 0;
    while right < w / 2 && col_dark(w - 1 - right) {
        right += 1;
    }
    if top + bottom >= h - 8 || left + right >= w - 8 {
        return None;
    }
    if top == 0 && bottom == 0 && left == 0 && right == 0 {
        return None;
    }
    Some((
        left as f32 / w as f32,
        top as f32 / h as f32,
        right as f32 / w as f32,
        bottom as f32 / h as f32,
    ))
}

/// 1.0.54: image files decode on a side thread, never on the
/// compose thread. A multi-MP PNG/JPEG decode used to stall the
/// preview/output frame that first referenced it (visible hitch
/// on the 2-core laptop, worst when a slideshow advanced).
/// `get` now returns None (placeholder: source simply not drawn
/// yet) until the decode lands, then the image appears on a
/// later frame. Signature unchanged for main/engine callers.
/// At most 2 decodes run at once; further paths retry on the
/// next `get` (render calls it every frame), so adding many
/// image sources cannot spawn a decode storm.
pub struct ImageCache {
    /// Ready images; None = decode failed (cached, as before,
    /// until invalidate) so a bad path is not retried per frame.
    map: HashMap<String, Option<Arc<Frame>>>,
    /// In-flight decodes: path -> request generation. The
    /// generation lets invalidate() discard a stale result
    /// even if the same path is requested again right away.
    pending: HashMap<String, u64>,
    next_gen: u64,
    tx: std::sync::mpsc::Sender<(String, u64, Option<Arc<Frame>>)>,
    rx: std::sync::mpsc::Receiver<(String, u64, Option<Arc<Frame>>)>,
}
impl ImageCache {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            map: HashMap::new(),
            pending: HashMap::new(),
            next_gen: 0,
            tx,
            rx,
        }
    }
    /// Collect finished decodes. Only results whose generation
    /// is still the pending one are kept.
    fn drain(&mut self) {
        while let Ok((path, gen, loaded)) = self.rx.try_recv() {
            if self.pending.get(&path) == Some(&gen) {
                self.pending.remove(&path);
                self.map.insert(path, loaded);
            }
        }
    }
    pub fn get(&mut self, path: &str) -> Option<Arc<Frame>> {
        self.drain();
        if path.is_empty() {
            return None;
        }
        if let Some(v) = self.map.get(path) {
            return v.clone();
        }
        if self.pending.contains_key(path) || self.pending.len() >= 2 {
            return None; // decoding, or decode slots full: retry next frame
        }
        self.next_gen += 1;
        let gen = self.next_gen;
        let tx = self.tx.clone();
        let owned = path.to_owned();
        let spawned = std::thread::Builder::new()
            .name("adistudio-image-decode".into())
            .spawn(move || {
                let loaded = image::open(&owned).ok().map(|img| {
                    let img = img.to_rgba8();
                    Arc::new(Frame {
                        width: img.width(),
                        height: img.height(),
                        rgba: img.into_raw(),
                    })
                });
                let _ = tx.send((owned, gen, loaded));
            });
        match spawned {
            Ok(_) => {
                self.pending.insert(path.to_owned(), gen);
            }
            Err(_) => {
                // Cannot spawn: cache as failed instead of
                // retrying (and stalling) every frame.
                self.map.insert(path.to_owned(), None);
            }
        }
        None
    }
    pub fn invalidate(&mut self, path: &str) {
        self.map.remove(path);
        // Dropping the pending entry makes drain() discard the
        // in-flight result for this path (stale generation).
        self.pending.remove(path);
    }
}

static FONT: std::sync::OnceLock<Option<ab_glyph::FontVec>> = std::sync::OnceLock::new();
fn font() -> Option<&'static ab_glyph::FontVec> {
    FONT.get_or_init(|| {
        ab_glyph::FontVec::try_from_vec(include_bytes!("../assets/DejaVuSans-Bold.ttf").to_vec())
            .ok()
    })
    .as_ref()
}

/// Parsed .cube 3D LUT (LUT_3D_SIZE), trilinear sampled.
pub struct Lut {
    pub size: usize,
    pub data: Vec<[f32; 3]>,
}
impl Lut {
    pub fn parse(text: &str) -> Result<Lut, String> {
        let mut size = 0usize;
        let mut data = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
                size = rest
                    .trim()
                    .parse()
                    .map_err(|_| "bad LUT_3D_SIZE".to_string())?;
                continue;
            }
            if line.starts_with("TITLE") || line.starts_with("DOMAIN") || line.starts_with("LUT_1D")
            {
                continue;
            }
            let parts: Vec<f32> = line
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if parts.len() == 3 {
                data.push([parts[0], parts[1], parts[2]]);
            }
        }
        if size < 2 || data.len() != size * size * size {
            return Err(format!("LUT size {size} but {} entries", data.len()));
        }
        Ok(Lut { size, data })
    }
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let mut lo = [0usize; 3];
        let mut frac = [0f32; 3];
        for c in 0..3 {
            let x = rgb[c].clamp(0.0, 1.0) * (n - 1) as f32;
            lo[c] = (x.floor() as usize).min(n - 2);
            frac[c] = x - lo[c] as f32;
        }
        // .cube order: red varies fastest, then green, then blue
        let idx = |r: usize, g: usize, b: usize| self.data[(b * n + g) * n + r];
        let mut out = [0f32; 3];
        for c in 0..3 {
            let c000 = idx(lo[0], lo[1], lo[2])[c];
            let c100 = idx(lo[0] + 1, lo[1], lo[2])[c];
            let c010 = idx(lo[0], lo[1] + 1, lo[2])[c];
            let c110 = idx(lo[0] + 1, lo[1] + 1, lo[2])[c];
            let c001 = idx(lo[0], lo[1], lo[2] + 1)[c];
            let c101 = idx(lo[0] + 1, lo[1], lo[2] + 1)[c];
            let c011 = idx(lo[0], lo[1] + 1, lo[2] + 1)[c];
            let c111 = idx(lo[0] + 1, lo[1] + 1, lo[2] + 1)[c];
            let x00 = c000 + (c100 - c000) * frac[0];
            let x10 = c010 + (c110 - c010) * frac[0];
            let x01 = c001 + (c101 - c001) * frac[0];
            let x11 = c011 + (c111 - c011) * frac[0];
            let y0 = x00 + (x10 - x00) * frac[1];
            let y1 = x01 + (x11 - x01) * frac[1];
            out[c] = (y0 + (y1 - y0) * frac[2]).clamp(0.0, 1.0);
        }
        out
    }
}

/// 1.0.56: LUT files load+parse on a side thread, never on
/// the compose thread (a 33^3 .cube is ~36k lines; the first
/// filtered frame used to stall on read+parse). Returns None
/// until the parse lands -- the source draws un-LUTed for a
/// frame or two, then the grade appears. Failures cache as
/// done-None so a bad path is not retried per frame.
pub fn lut_for(path: &str) -> Option<Arc<Lut>> {
    use std::sync::Mutex;
    // Outer None = load in flight; Some(None) = failed;
    // Some(Some(lut)) = ready.
    static CACHE: std::sync::OnceLock<
        Mutex<HashMap<String, Option<Option<Arc<Lut>>>>>,
    > = std::sync::OnceLock::new();
    if path.is_empty() {
        return None;
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let mut map = cache.lock().unwrap();
        match map.get(path) {
            Some(Some(v)) => return v.clone(),
            Some(None) => return None,
            None => {
                map.insert(path.to_owned(), None);
            }
        }
    }
    let owned = path.to_owned();
    let spawned = std::thread::Builder::new()
        .name("adistudio-lut-load".into())
        .spawn(move || {
            let loaded = std::fs::read_to_string(&owned)
                .ok()
                .and_then(|t| Lut::parse(&t).ok())
                .map(Arc::new);
            if let Some(cache) = CACHE.get() {
                cache.lock().unwrap().insert(owned, Some(loaded));
            }
        });
    if spawned.is_err() {
        cache.lock().unwrap().insert(path.to_owned(), Some(None));
    }
    None
}

/// Chroma key alpha multiplier: 0 at the key color, 1 beyond
/// similarity+smoothness (distance in normalized RGB, scaled like OBS).
pub fn chroma_alpha(rgb: [f32; 3], src: &Source) -> f32 {
    if !src.chroma_enabled {
        return 1.0;
    }
    let key = [
        src.chroma_color[0] as f32 / 255.0,
        src.chroma_color[1] as f32 / 255.0,
        src.chroma_color[2] as f32 / 255.0,
    ];
    // weight green less for green-screen, use chroma-plane distance
    let d = ((rgb[0] - key[0]).powi(2) + (rgb[1] - key[1]).powi(2) + (rgb[2] - key[2]).powi(2))
        .sqrt()
        / 3.0f32.sqrt();
    let sim = src.chroma_similarity.clamp(0.0, 1.0);
    let smooth = src.chroma_smoothness.clamp(0.001, 1.0);
    ((d - sim) / smooth).clamp(0.0, 1.0)
}

fn apply_filters(px: &mut [f32; 4], src: &Source, lut: Option<&Lut>) {
    if src.brightness == 0.0
        && src.contrast == 1.0
        && src.saturation == 1.0
        && src.lut_path.is_empty()
        && src.beauty_brighten == 0.0
        && src.beauty_warmth == 0.0
        && src.beauty_smooth == 0.0
    {
        return;
    }
    for c in px.iter_mut().take(3) {
        *c = ((*c - 0.5) * src.contrast + 0.5 + src.brightness).clamp(0.0, 1.0);
    }
    if src.saturation != 1.0 {
        let lum = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
        for c in px.iter_mut().take(3) {
            *c = (lum + (*c - lum) * src.saturation).clamp(0.0, 1.0);
        }
    }
    // Face beauty approximation: brighten + warmth + softened contrast.
    if src.beauty_brighten > 0.0 || src.beauty_warmth > 0.0 || src.beauty_smooth > 0.0 {
        let b = src.beauty_brighten.clamp(0.0, 1.0) * 0.18;
        let w = src.beauty_warmth.clamp(0.0, 1.0);
        let soft = 1.0 - src.beauty_smooth.clamp(0.0, 1.0) * 0.25;
        px[0] = ((px[0] - 0.5) * soft + 0.5 + b + w * 0.06).clamp(0.0, 1.0);
        px[1] = ((px[1] - 0.5) * soft + 0.5 + b).clamp(0.0, 1.0);
        px[2] = ((px[2] - 0.5) * soft + 0.5 + b - w * 0.06).clamp(0.0, 1.0);
    }
    if !src.lut_path.is_empty() {
        if let Some(lut) = lut {
            let mapped = lut.sample([px[0], px[1], px[2]]);
            let k = src.lut_strength.clamp(0.0, 1.0);
            for c in 0..3 {
                px[c] = px[c] * (1.0 - k) + mapped[c] * k;
            }
        }
    }
}

/// Draw `img` into `dst` rect (in dst pixels), honoring crop/flip/opacity/filters.
fn blit(dst: &mut Frame, img: &Frame, rect: (f32, f32, f32, f32), src: &Source) {
    blit_cropped(
        dst,
        img,
        rect,
        src,
        (src.crop_l, src.crop_r, src.crop_t, src.crop_b),
    )
}

/// 1.0.54 bilinear sampling. One destination pixel's source
/// footprint on one axis: mix pixel `lo` with pixel `lo + 1`
/// at weight `w`/256 (w = 0 is an exact pixel-centre hit,
/// which is what makes 1:1 blits byte-identical; w is forced
/// to 0 at the far edge, so `lo + 1` is only read when it is
/// in bounds). `skip` marks destination pixels whose centre
/// falls outside the rect (filtered path only; the plain
/// path clamps to the edge pixel, exactly as the old nearest
/// code did). 8 bytes: the column map is re-read every row.
#[derive(Clone, Copy)]
struct AxisSample {
    lo: u32,
    w: u16,
    skip: bool,
}

// Column/row maps live in thread-local scratch (capacity kept
// across frames, no per-blit allocation). They are taken out
// on the calling thread and shared by reference with the
// scoped band threads -- the spawned threads must never touch
// the thread-locals themselves (they would see empty maps).
thread_local! {
    static BLIT_COLS: std::cell::RefCell<Vec<AxisSample>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static BLIT_ROWS: std::cell::RefCell<Vec<AxisSample>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn take_blit_scratch() -> (Vec<AxisSample>, Vec<AxisSample>) {
    (
        BLIT_COLS.with(|c| std::mem::take(&mut *c.borrow_mut())),
        BLIT_ROWS.with(|c| std::mem::take(&mut *c.borrow_mut())),
    )
}

fn return_blit_scratch(cols: Vec<AxisSample>, rows: Vec<AxisSample>) {
    BLIT_COLS.with(|c| *c.borrow_mut() = cols);
    BLIT_ROWS.with(|c| *c.borrow_mut() = rows);
}

/// Build the axis map for destination pixels `d_start..d_end`
/// of a rect at `d0` with length `dlen`, sampling the source
/// span `[s0, s1)` (crop already applied), optionally flipped.
/// Sample position is the destination pixel centre mapped into
/// source pixel-centre space, clamped to the crop span so edge
/// pixels replicate instead of bleeding outside the crop.
#[allow(clippy::too_many_arguments)]
fn build_axis(
    out: &mut Vec<AxisSample>,
    d_start: i32,
    d_end: i32,
    d0: f32,
    dlen: f32,
    s0: f32,
    s1: f32,
    flip: bool,
    skip_outside: bool,
) {
    out.clear();
    let hi_bound = (s1 - 1.0).max(s0);
    let max_idx = (s1.ceil() as usize).saturating_sub(1);
    for d in d_start..d_end {
        let mut u = (d as f32 + 0.5 - d0) / dlen;
        let skip = skip_outside && !(0.0..1.0).contains(&u);
        if flip {
            u = 1.0 - u;
        }
        let p = (s0 + u * (s1 - s0) - 0.5).clamp(s0, hi_bound);
        let lo_f = p.floor();
        let mut lo = lo_f as usize;
        let mut w = ((p - lo_f) * 256.0).round() as u32;
        if w >= 256 {
            lo += 1;
            w = 0;
        }
        if lo >= max_idx {
            w = 0;
        }
        out.push(AxisSample {
            lo: lo as u32,
            w: w as u16,
            skip,
        });
    }
}

/// Mix up to 4 samples with fixed-point weights summing to
/// 1<<shift. Equal alphas (the opaque capture case) mix RGB
/// directly; differing alphas mix premultiplied, so a
/// transparent neighbour's RGB cannot halo into the edge.
/// Result is straight (non-premultiplied) RGBA.
#[inline]
fn mix_samples<const N: usize>(px: [[u8; 4]; N], weights: [u32; N], shift: u32) -> [u8; 4] {
    let a0 = px[0][3];
    if px.iter().all(|p| p[3] == a0) {
        let half = 1u32 << (shift - 1);
        let mut out = [0u8; 4];
        for c in 0..3 {
            let mut acc = half;
            for i in 0..N {
                acc += weights[i] * px[i][c] as u32;
            }
            out[c] = (acc >> shift) as u8;
        }
        out[3] = a0;
        out
    } else {
        // Premultiplied: straight = sum(w*c*a) / sum(w*a);
        // the weight scale cancels. u64: w*c*a can reach
        // 65536*255*255, past u32 comfort.
        let mut wa = 0u64;
        let mut acc = [0u64; 3];
        for i in 0..N {
            let w = weights[i] as u64;
            let a = px[i][3] as u64;
            wa += w * a;
            for c in 0..3 {
                acc[c] += w * px[i][c] as u64 * a;
            }
        }
        if wa == 0 {
            return [0, 0, 0, 0];
        }
        let half = 1u64 << (shift - 1);
        [
            ((acc[0] + wa / 2) / wa) as u8,
            ((acc[1] + wa / 2) / wa) as u8,
            ((acc[2] + wa / 2) / wa) as u8,
            ((wa + half) >> shift) as u8,
        ]
    }
}

/// Bilinear sample at one destination pixel from the two
/// source row slices; `col` holds byte offsets inside a row,
/// `wy` is the vertical weight /256. The equal-alpha cases
/// (opaque capture above all) are explicit fixed-point mixes
/// with no per-channel loops; differing alphas fall back to
/// the premultiplied mix_samples.
#[inline]
fn bilinear_px(row0: &[[u8; 4]], row1: &[[u8; 4]], col: &AxisSample, wy: u32) -> [u8; 4] {
    let wx = col.w as u32;
    let lo = col.lo as usize;
    let p00 = &row0[lo];
    if wx == 0 && wy == 0 {
        return *p00;
    }
    if wy == 0 {
        return mix2(p00, &row0[lo + 1], wx);
    }
    let p01 = &row1[lo];
    if wx == 0 {
        return mix2(p00, p01, wy);
    }
    let p10 = &row0[lo + 1];
    let p11 = &row1[lo + 1];
    if p00[3] == p10[3] && p00[3] == p01[3] && p00[3] == p11[3] {
        let (iwx, iwy) = (256 - wx, 256 - wy);
        let (w00, w10, w01, w11) = (iwx * iwy, wx * iwy, iwx * wy, wx * wy);
        [
            ((w00 * p00[0] as u32 + w10 * p10[0] as u32 + w01 * p01[0] as u32
                + w11 * p11[0] as u32 + 32768) >> 16) as u8,
            ((w00 * p00[1] as u32 + w10 * p10[1] as u32 + w01 * p01[1] as u32
                + w11 * p11[1] as u32 + 32768) >> 16) as u8,
            ((w00 * p00[2] as u32 + w10 * p10[2] as u32 + w01 * p01[2] as u32
                + w11 * p11[2] as u32 + 32768) >> 16) as u8,
            p00[3],
        ]
    } else {
        mix_samples([*p00, *p10, *p01, *p11],
            [
                (256 - wx) * (256 - wy),
                wx * (256 - wy),
                (256 - wx) * wy,
                wx * wy,
            ],
            16,
        )
    }
}

#[inline]
fn mix2(a: &[u8; 4], b: &[u8; 4], w: u32) -> [u8; 4] {
    if a[3] == b[3] {
        let iw = 256 - w;
        [
            ((iw * a[0] as u32 + w * b[0] as u32 + 128) >> 8) as u8,
            ((iw * a[1] as u32 + w * b[1] as u32 + 128) >> 8) as u8,
            ((iw * a[2] as u32 + w * b[2] as u32 + 128) >> 8) as u8,
            a[3],
        ]
    } else {
        mix_samples([*a, *b], [256 - w, w], 8)
    }
}

/// How many threads a blit may use: same cap as the NV12/YUV
/// conversion (conversion_threads -- 2 on her 2c/4t laptop,
/// small blits never spawn). The filtered path costs roughly
/// twice the plain path per pixel, so its spawn threshold is
/// half the pixels.
fn blit_threads_for(available: usize, pixels: usize, rows: usize, filtered: bool) -> usize {
    let effective = if filtered {
        // 1.0.56: float filter/chroma/corner math costs well
        // over 2x the plain path per pixel; a 360x640 filtered
        // camera already earns the second thread on 2c/4t.
        pixels.saturating_mul(4)
    } else {
        pixels
    };
    conversion_threads(available, effective, rows / 2)
}

fn blit_threads(pixels: usize, rows: usize, filtered: bool) -> usize {
    blit_threads_for(
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        pixels,
        rows,
        filtered,
    )
}

/// Run `f(band_slice, band_y_start, band_y_end)` over the
/// destination rows `y_start..y_end`, split into at most
/// `threads` row bands. The calling thread runs the first
/// band itself; only the remaining bands spawn, so the total
/// thread count (including the caller) respects the cap.
/// Bands write disjoint rows, so the result is identical to
/// the serial run.
fn run_bands<F>(dst: &mut Frame, y_start: usize, y_end: usize, threads: usize, f: F)
where
    F: Fn(&mut [u8], usize, usize) + Sync,
{
    let stride = dst.width as usize * 4;
    if threads <= 1 || y_end - y_start < 2 {
        f(&mut dst.rgba[y_start * stride..y_end * stride], y_start, y_end);
        return;
    }
    let band_rows = (y_end - y_start).div_ceil(threads);
    let region = &mut dst.rgba[y_start * stride..y_end * stride];
    std::thread::scope(|scope| {
        let mut first: Option<(&mut [u8], usize, usize)> = None;
        for (k, chunk) in region.chunks_mut(band_rows * stride).enumerate() {
            let ys = y_start + k * band_rows;
            let ye = (ys + band_rows).min(y_end);
            if first.is_none() {
                first = Some((chunk, ys, ye));
            } else {
                let f = &f;
                scope.spawn(move || f(chunk, ys, ye));
            }
        }
        if let Some((chunk, ys, ye)) = first {
            f(chunk, ys, ye);
        }
    });
}

/// The two source rows a bilinear row sample mixes, as pixel
/// slices. The second row is clamped to the last row; it is
/// only read when the vertical weight is non-zero, which
/// build_axis guarantees implies lo + 1 is in bounds.
fn img_rows<'a>(img: &'a Frame, img_stride: usize, lo: u32) -> (&'a [[u8; 4]], &'a [[u8; 4]]) {
    let lo = lo as usize;
    let hi = (lo + 1).min(img.height as usize - 1);
    (
        img.rgba[lo * img_stride..(lo + 1) * img_stride]
            .as_chunks::<4>()
            .0,
        img.rgba[hi * img_stride..(hi + 1) * img_stride]
            .as_chunks::<4>()
            .0,
    )
}

/// Horizontally mix one source row into `tmp` (one RGBA per
/// destination column). Returns false as soon as a sampled
/// alpha is not opaque: the separable two-pass path is only
/// exact for opaque rows, alpha-varying rows take the direct
/// premultiplied mix4 instead.
fn horiz_mix_row(row_px: &[[u8; 4]], cols: &[AxisSample], tmp: &mut [u8]) -> bool {
    for (dst_px, col) in tmp.chunks_exact_mut(4).zip(cols) {
        let lo = col.lo as usize;
        let s = if col.w == 0 {
            row_px[lo]
        } else {
            mix2(&row_px[lo], &row_px[lo + 1], col.w as u32)
        };
        if s[3] != 255 {
            return false;
        }
        dst_px.copy_from_slice(&s);
    }
    true
}

/// Plain-path rows `ys..ye` of one band. `band` starts at
/// destination row `ys`; `rows` is indexed from `y_start`.
#[allow(clippy::too_many_arguments)]
fn blit_plain_band(
    band: &mut [u8],
    ys: usize,
    ye: usize,
    y_start: usize,
    x_start: usize,
    dst_stride: usize,
    img: &Frame,
    cols: &[AxisSample],
    rows: &[AxisSample],
    cols_contiguous: bool,
) {
    let img_stride = img.width as usize * 4;
    let span = cols.len() * 4;
    // Upscaling repeats the same sampled row; copy the
    // previous destination row with one memcpy instead of
    // re-sampling every pixel. Only valid when the previous
    // row was fully opaque (result independent of what was
    // underneath) and directly above in this band.
    let mut prev_key: Option<(u32, u16)> = None;
    let mut prev_opaque = false;
    // Separable opaque path: horizontally-mixed source rows
    // cached across destination rows (upscaling reuses each
    // source row pair for several output rows, and the
    // vertical pass is a constant-weight byte blend the
    // compiler vectorizes). tmp0 holds source row `tmp_row`,
    // tmp1 the next one. Allocated lazily per band.
    let mut tmp0: Vec<u8> = Vec::new();
    let mut tmp1: Vec<u8> = Vec::new();
    let mut tmp_row: Option<u32> = None;
    let mut tmp1_valid = false; // tmp1 really holds tmp_row + 1
    for yy in ys..ye {
        let row = &rows[yy - y_start];
        if row.skip {
            prev_key = None;
            continue;
        }
        let drow = (yy - ys) * dst_stride + x_start * 4;
        let key = (row.lo, row.w);
        if prev_key == Some(key) && prev_opaque && yy > ys {
            let src_off = drow - dst_stride;
            band.copy_within(src_off..src_off + span, drow);
            continue;
        }
        prev_key = Some(key);
        prev_opaque = true;
        if row.w == 0 && cols_contiguous {
            // Exact 1:1 alignment: whole-row memcpy when the
            // source span is opaque, per-pixel alpha blend
            // otherwise. This is the full-screen capture case.
            let srow = row.lo as usize * img_stride + cols[0].lo as usize * 4;
            let src_span = &img.rgba[srow..srow + span];
            if src_span.iter().skip(3).step_by(4).all(|&a| a == 255) {
                band[drow..drow + span].copy_from_slice(src_span);
            } else {
                for (i, s) in src_span.chunks_exact(4).enumerate() {
                    let di = drow + i * 4;
                    let a = s[3];
                    if a == 255 {
                        band[di..di + 4].copy_from_slice(s);
                    } else if a > 0 {
                        prev_opaque = false;
                        let af = a as u32;
                        for c in 0..3 {
                            band[di + c] = ((s[c] as u32 * af
                                + band[di + c] as u32 * (255 - af))
                                / 255) as u8;
                        }
                        band[di + 3] = 255;
                    } else {
                        prev_opaque = false;
                    }
                }
            }
            continue;
        }
        let (row0, row1) = img_rows(img, img_stride, row.lo);
        if tmp_row != Some(row.lo) || (row.w != 0 && !tmp1_valid) {
            if tmp0.len() != span {
                tmp0.resize(span, 0);
                tmp1.resize(span, 0);
            }
            if tmp_row == Some(row.lo) {
                // Same source row as last time, but tmp1 was
                // never mixed (previous wy was 0).
                tmp1_valid = horiz_mix_row(row1, cols, &mut tmp1);
                if !tmp1_valid {
                    tmp_row = None;
                }
            } else {
            // Step by one source row (either direction --
            // flip_v walks rows backwards): one cached row
            // is reused, only the other is re-mixed.
            let fwd = tmp1_valid && tmp_row == Some(row.lo.wrapping_sub(1));
            let back = tmp_row == Some(row.lo + 1);
            let (ok0, mut ok1) = if fwd {
                std::mem::swap(&mut tmp0, &mut tmp1);
                (true, false)
            } else if back {
                std::mem::swap(&mut tmp0, &mut tmp1);
                (horiz_mix_row(row0, cols, &mut tmp0), true)
            } else {
                (horiz_mix_row(row0, cols, &mut tmp0), false)
            };
            if ok0 && !ok1 && row.w != 0 {
                ok1 = horiz_mix_row(row1, cols, &mut tmp1);
            }
            let ok = ok0 && (row.w == 0 || ok1);
            tmp_row = if ok { Some(row.lo) } else { None };
            tmp1_valid = ok && ok1;
            }
        }
        if tmp_row == Some(row.lo) {
            // Opaque separable result; prev_opaque stays true.
            let dst_row = &mut band[drow..drow + span];
            if row.w == 0 {
                dst_row.copy_from_slice(&tmp0);
            } else {
                let (wy, iwy) = (row.w as u32, 256 - row.w as u32);
                for ((d, &a), &b) in dst_row.iter_mut().zip(&tmp0).zip(&tmp1) {
                    *d = ((a as u32 * iwy + b as u32 * wy + 128) >> 8) as u8;
                }
            }
            continue;
        }
        let dst_row = &mut band[drow..drow + span];
        for (dst_px, col) in dst_row.chunks_exact_mut(4).zip(cols) {
            let s = bilinear_px(row0, row1, col, row.w as u32);
            let a = s[3];
            if a == 255 {
                dst_px.copy_from_slice(&s);
            } else if a > 0 {
                prev_opaque = false;
                let af = a as u32;
                for c in 0..3 {
                    dst_px[c] =
                        ((s[c] as u32 * af + dst_px[c] as u32 * (255 - af)) / 255) as u8;
                }
                dst_px[3] = 255;
            } else {
                prev_opaque = false;
            }
        }
    }
}

/// Filtered-path rows `ys..ye` of one band: bilinear sample,
/// then the same filters/sharpen/corner/border/chroma/opacity
/// math as before, in the same order.
#[allow(clippy::too_many_arguments)]
fn blit_filtered_band(
    band: &mut [u8],
    ys: usize,
    ye: usize,
    y_start: usize,
    x_start: usize,
    dst_stride: usize,
    img: &Frame,
    cols: &[AxisSample],
    rows: &[AxisSample],
    rect: (f32, f32, f32, f32),
    src: &Source,
    lut: Option<&Lut>,
    opacity: f32,
) {
    let (dx, dy, dw, dh) = rect;
    let img_stride = img.width as usize * 4;
    for yy in ys..ye {
        let row = &rows[yy - y_start];
        if row.skip {
            continue;
        }
        let (row0, row1) = img_rows(img, img_stride, row.lo);
        let drow = (yy - ys) * dst_stride + x_start * 4;
        let dst_row = &mut band[drow..drow + cols.len() * 4];
        for (i, (dst_px, col)) in dst_row.chunks_exact_mut(4).zip(cols).enumerate() {
            if col.skip {
                continue;
            }
            let xx = x_start + i;
            let s = bilinear_px(row0, row1, col, row.w as u32);
            let mut px = [
                s[0] as f32 / 255.0,
                s[1] as f32 / 255.0,
                s[2] as f32 / 255.0,
                s[3] as f32 / 255.0,
            ];
            apply_filters(&mut px, src, lut);
            // Sharpen: unsharp against right neighbour sample.
            if src.sharpen > 0.0 {
                let sx = col.lo as usize;
                let nx = (sx + 1).min(img.width as usize - 1);
                let ni = nx;
                let k = src.sharpen.clamp(0.0, 2.0) * 0.5;
                for c in 0..3 {
                    let n = row0[ni][c] as f32 / 255.0;
                    px[c] = (px[c] + (px[c] - n) * k).clamp(0.0, 1.0);
                }
            }
            // Rounded corners: fade alpha outside corner radius.
            // 1.0.56: only pixels inside a corner square can be
            // cut; the interior (almost every pixel) skips the
            // distance math entirely, and no sqrt anywhere.
            let mut corner_a = 1.0f32;
            if src.rounded_corners > 0.0 {
                let r = src.rounded_corners.clamp(0.0, 0.5) * dw.min(dh);
                let lx = xx as f32 + 0.5 - dx;
                let ly = yy as f32 + 0.5 - dy;
                if (lx < r || lx > dw - r) && (ly < r || ly > dh - r) {
                    let cx = if lx < r { r } else { dw - r };
                    let cy = if ly < r { r } else { dh - r };
                    if (lx - cx).powi(2) + (ly - cy).powi(2) > r * r {
                        corner_a = 0.0;
                    }
                }
            }
            // Border: replace edge pixels with border color.
            if src.border_width > 0.0 {
                let bw = src.border_width;
                let lx = xx as f32 + 0.5 - dx;
                let ly = yy as f32 + 0.5 - dy;
                if lx < bw || ly < bw || lx > dw - bw || ly > dh - bw {
                    px = [
                        src.border_color[0] as f32 / 255.0,
                        src.border_color[1] as f32 / 255.0,
                        src.border_color[2] as f32 / 255.0,
                        1.0,
                    ];
                }
            }
            let a = px[3] * opacity * corner_a * chroma_alpha([px[0], px[1], px[2]], src);
            if a <= 0.0 {
                continue;
            }
            for c in 0..3 {
                let d = dst_px[c] as f32 / 255.0;
                dst_px[c] = ((px[c] * a + d * (1.0 - a)) * 255.0).round() as u8;
            }
            dst_px[3] = 255;
        }
    }
}

/// A small source whose every pixel is identical (colour
/// sources are 2x2, the alert banner too): bilinear of a
/// constant is the constant, so the whole rect is one fill
/// instead of a per-pixel sample over the full canvas.
fn uniform_color(img: &Frame) -> Option<[u8; 4]> {
    let pixels = img.width as u64 * img.height as u64;
    if pixels == 0 || pixels > 8192 || img.rgba.len() < (pixels * 4) as usize {
        return None;
    }
    let first: [u8; 4] = img.rgba[0..4].try_into().unwrap();
    if img
        .rgba
        .chunks_exact(4)
        .take(pixels as usize)
        .all(|p| p == first)
    {
        Some(first)
    } else {
        None
    }
}

/// Blit with an explicit crop (l, r, t, b) instead of the source's
/// own: the Adi AI stage zoom-crops her head frame this way
/// without cloning the whole Source (strings + children) per frame.
fn blit_cropped(
    dst: &mut Frame,
    img: &Frame,
    rect: (f32, f32, f32, f32),
    src: &Source,
    crop: (f32, f32, f32, f32),
) {
    blit_cropped_threads(dst, img, rect, src, crop, None)
}

/// `force_threads` exists for the serial-vs-parallel identity
/// test; production passes None (cap via blit_threads).
fn blit_cropped_threads(
    dst: &mut Frame,
    img: &Frame,
    rect: (f32, f32, f32, f32),
    src: &Source,
    crop: (f32, f32, f32, f32),
    force_threads: Option<usize>,
) {
    let (dx, dy, dw, dh) = rect;
    if dw < 1.0 || dh < 1.0 || img.width == 0 || img.height == 0 {
        return;
    }
    let crop_l = crop.0.clamp(0.0, 0.9);
    let crop_r = crop.1.clamp(0.0, 0.9);
    let crop_t = crop.2.clamp(0.0, 0.9);
    let crop_b = crop.3.clamp(0.0, 0.9);
    let sx0 = crop_l * img.width as f32;
    let sx1 = (1.0 - crop_r) * img.width as f32;
    let sy0 = crop_t * img.height as f32;
    let sy1 = (1.0 - crop_b) * img.height as f32;
    if sx1 - sx0 < 1.0 || sy1 - sy0 < 1.0 {
        return;
    }
    let x_start = dx.floor().max(0.0) as i32;
    let y_start = dy.floor().max(0.0) as i32;
    let x_end = ((dx + dw).ceil() as i32).min(dst.width as i32);
    let y_end = ((dy + dh).ceil() as i32).min(dst.height as i32);
    if x_end <= x_start || y_end <= y_start {
        return;
    }
    let opacity = src.opacity.clamp(0.0, 1.0);

    // Fast path (the common capture case): no filters/chroma/sharpen/
    // corners/border, full opacity.
    let plain = opacity >= 0.999
        && !src.chroma_enabled
        && src.sharpen <= 0.0
        && src.rounded_corners <= 0.0
        && src.border_width <= 0.0
        && src.brightness == 0.0
        && src.contrast == 1.0
        && src.saturation == 1.0
        && src.lut_path.is_empty()
        && src.beauty_brighten == 0.0
        && src.beauty_warmth == 0.0
        && src.beauty_smooth == 0.0;

    // Uniform small source (colour/banner): one fill. Only
    // when nothing varies per destination pixel (no rounded
    // corners / border); filters/chroma/opacity are constant
    // for a constant colour, sharpen is a no-op on it.
    if src.rounded_corners <= 0.0 && src.border_width <= 0.0 {
        if let Some(color) = uniform_color(img) {
            blit_uniform(
                dst,
                color,
                rect,
                (x_start, y_start, x_end, y_end),
                src,
                plain,
                opacity,
                force_threads,
            );
            return;
        }
    }

    let (mut cols, mut rows) = take_blit_scratch();
    build_axis(
        &mut cols, x_start, x_end, dx, dw, sx0, sx1, src.flip_h, !plain,
    );
    build_axis(
        &mut rows, y_start, y_end, dy, dh, sy0, sy1, src.flip_v, true,
    );
    let (xs, ys) = (x_start as usize, y_start as usize);
    let (xe, ye) = (x_end as usize, y_end as usize);
    let dst_stride = dst.width as usize * 4;
    let pixels = (xe - xs) * (ye - ys);
    let threads = force_threads.unwrap_or_else(|| blit_threads(pixels, ye - ys, !plain));
    if plain {
        // Exact 1:1 columns (no flip, centres aligned): rows
        // can memcpy. Detected once, used by every band.
        let cols_contiguous = !cols.is_empty()
            && cols.iter().all(|c| c.w == 0 && !c.skip)
            && cols.windows(2).all(|w| w[1].lo == w[0].lo + 1);
        run_bands(dst, ys, ye, threads, |band, bys, bye| {
            blit_plain_band(
                band, bys, bye, ys, xs, dst_stride, img, &cols, &rows, cols_contiguous,
            )
        });
    } else {
        // Resolve LUT once per source/frame, not hash+lock per
        // pixel; the Arc is shared read-only across bands.
        let lut = lut_for(&src.lut_path);
        run_bands(dst, ys, ye, threads, |band, bys, bye| {
            blit_filtered_band(
                band,
                bys,
                bye,
                ys,
                xs,
                dst_stride,
                img,
                &cols,
                &rows,
                rect,
                src,
                lut.as_deref(),
                opacity,
            )
        });
    }
    return_blit_scratch(cols, rows);
}

/// Fill the rect with one constant colour, honouring the same
/// clipping/skip rules as the sampled paths: plain draws the
/// full clipped column span on rows whose centre is inside
/// the rect; filtered also skips columns outside the rect.
#[allow(clippy::too_many_arguments)]
fn blit_uniform(
    dst: &mut Frame,
    color: [u8; 4],
    rect: (f32, f32, f32, f32),
    clip: (i32, i32, i32, i32),
    src: &Source,
    plain: bool,
    opacity: f32,
    force_threads: Option<usize>,
) {
    let (dx, dy, dw, dh) = rect;
    let (x_start, y_start, x_end, y_end) = clip;
    // Rows/cols whose centre is inside the rect: centre in
    // [d0, d0+dlen)  <=>  pixel in [d0-0.5, d0+dlen-0.5).
    let inside = |d0: f32, dlen: f32, lo: i32, hi: i32| {
        let a = ((d0 - 0.5).ceil() as i32).max(lo);
        let b = ((d0 + dlen - 0.5).ceil() as i32).min(hi);
        (a, b)
    };
    let (ya, yb) = inside(dy, dh, y_start, y_end);
    let (xa, xb) = if plain {
        (x_start, x_end)
    } else {
        inside(dx, dw, x_start, x_end)
    };
    if xa >= xb || ya >= yb {
        return;
    }
    // Effective colour: solid fill when fully opaque over the
    // destination, else a per-channel 256-entry blend table
    // (exact same rounding as the per-pixel formulas).
    enum Fill {
        Solid([u8; 4]),
        Table(Box<[[u8; 256]; 3]>),
    }
    let fill = if plain {
        let a = color[3];
        if a == 0 {
            return; // plain transparent leaves dst untouched
        } else if a == 255 {
            Fill::Solid(color)
        } else {
            let af = a as u32;
            let mut table = Box::new([[0u8; 256]; 3]);
            for c in 0..3 {
                for (d, out) in table[c].iter_mut().enumerate() {
                    *out = ((color[c] as u32 * af + d as u32 * (255 - af)) / 255) as u8;
                }
            }
            Fill::Table(table)
        }
    } else {
        let lut = lut_for(&src.lut_path);
        let mut px = [
            color[0] as f32 / 255.0,
            color[1] as f32 / 255.0,
            color[2] as f32 / 255.0,
            color[3] as f32 / 255.0,
        ];
        apply_filters(&mut px, src, lut.as_deref());
        let a = px[3] * opacity * chroma_alpha([px[0], px[1], px[2]], src);
        if a <= 0.0 {
            return;
        } else if a >= 1.0 {
            Fill::Solid([
                (px[0] * 255.0).round() as u8,
                (px[1] * 255.0).round() as u8,
                (px[2] * 255.0).round() as u8,
                255,
            ])
        } else {
            let mut table = Box::new([[0u8; 256]; 3]);
            for c in 0..3 {
                for (d, out) in table[c].iter_mut().enumerate() {
                    *out = (px[c] * a * 255.0 + d as f32 * (1.0 - a))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
            Fill::Table(table)
        }
    };
    let (xa, xb, ya, yb) = (xa as usize, xb as usize, ya as usize, yb as usize);
    let dst_stride = dst.width as usize * 4;
    let pixels = (xb - xa) * (yb - ya);
    // A solid fill is pure memcpy bandwidth (serial wins);
    // a table blend is per-pixel work and may split.
    let threads = match &fill {
        Fill::Solid(_) => 1,
        Fill::Table(_) => {
            force_threads.unwrap_or_else(|| blit_threads(pixels, yb - ya, !plain))
        }
    };
    run_bands(dst, ya, yb, threads, |band, bys, bye| {
        let span = (xb - xa) * 4;
        match &fill {
            Fill::Solid(c) => {
                let first = xa * 4..xa * 4 + span;
                for px in band[first.clone()].chunks_exact_mut(4) {
                    px.copy_from_slice(c);
                }
                for yy in bys + 1..bye {
                    let off = (yy - bys) * dst_stride + xa * 4;
                    band.copy_within(first.clone(), off);
                }
            }
            Fill::Table(table) => {
                for yy in bys..bye {
                    let off = (yy - bys) * dst_stride + xa * 4;
                    for px in band[off..off + span].chunks_exact_mut(4) {
                        px[0] = table[0][px[0] as usize];
                        px[1] = table[1][px[1] as usize];
                        px[2] = table[2][px[2] as usize];
                        px[3] = 255;
                    }
                }
            }
        }
    });
}

/// Bilinear-resize `frame` into `scratch` at `width`x`height`
/// (preview from the engine frame). Reuses the scratch
/// allocation; alpha is interpolated premultiplied and stored
/// straight, so transparent edges keep their colour. Pure
/// bilinear point sampling: at large reductions it aliases
/// like any bilinear scaler (no area averaging).
pub fn downscale_bilinear(frame: &Frame, width: u32, height: u32, scratch: &mut Frame) {
    downscale_bilinear_threads(frame, width, height, scratch, None)
}

fn downscale_bilinear_threads(
    frame: &Frame,
    width: u32,
    height: u32,
    scratch: &mut Frame,
    force_threads: Option<usize>,
) {
    scratch.resize_to(width, height);
    if width == 0 || height == 0 {
        return;
    }
    let needed = frame.width as usize * frame.height as usize * 4;
    if frame.width == 0 || frame.height == 0 || frame.rgba.len() < needed {
        scratch.rgba.fill(0);
        return;
    }
    if width == frame.width && height == frame.height {
        scratch.rgba.copy_from_slice(&frame.rgba[..needed]);
        return;
    }
    let (mut cols, mut rows) = take_blit_scratch();
    build_axis(
        &mut cols,
        0,
        width as i32,
        0.0,
        width as f32,
        0.0,
        frame.width as f32,
        false,
        false,
    );
    build_axis(
        &mut rows,
        0,
        height as i32,
        0.0,
        height as f32,
        0.0,
        frame.height as f32,
        false,
        false,
    );
    let img_stride = frame.width as usize * 4;
    let dst_stride = width as usize * 4;
    let pixels = width as usize * height as usize;
    let threads =
        force_threads.unwrap_or_else(|| blit_threads(pixels, height as usize, false));
    run_bands(scratch, 0, height as usize, threads, |band, bys, bye| {
        for yy in bys..bye {
            let row = &rows[yy];
            let (row0, row1) = img_rows(frame, img_stride, row.lo);
            let drow = (yy - bys) * dst_stride;
            let dst_row = &mut band[drow..drow + dst_stride];
            for (dst_px, col) in dst_row.chunks_exact_mut(4).zip(&cols) {
                dst_px.copy_from_slice(&bilinear_px(row0, row1, col, row.w as u32));
            }
        }
    });
    return_blit_scratch(cols, rows);
}

/// Alert Box overlay drawn into program output (gift/follow alerts).
pub fn draw_alert(dst: &mut Frame, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut src = crate::model::Source::new(0, SourceKind::Text, 0);
    src.text = text.to_owned();
    src.font_size = 44.0;
    src.text_color = [255, 209, 102];
    let (w, h) = (dst.width as f32, dst.height as f32);
    // translucent banner
    let banner = Frame::solid(2, 2, [10, 12, 20, 200]);
    let mut banner_src = crate::model::Source::new(0, SourceKind::Color, 0);
    banner_src.opacity = 0.78;
    blit(
        dst,
        &banner,
        (w * 0.18, h * 0.06, w * 0.64, h * 0.11),
        &banner_src,
    );
    draw_text(dst, &src, (w * 0.20, h * 0.075, w * 0.60, h * 0.08), h);
}

fn draw_text(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32), canvas_h: f32) {
    let Some(font) = font() else { return };
    use ab_glyph::{Font, Glyph, PxScale, ScaleFont};
    let (dx, dy, dw, dh) = rect;
    // font_size is authored against a 1280px-tall canvas reference
    let px = (src.font_size * canvas_h / 1280.0).clamp(8.0, 400.0);
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let lines: Vec<&str> = src.text.lines().collect();
    let line_h = scaled.height() * 1.15;
    let total_h = line_h * lines.len().max(1) as f32;
    let mut baseline = dy + (dh - total_h) / 2.0 + scaled.ascent();
    let opacity = src.opacity.clamp(0.0, 1.0);
    for line in lines {
        // measure
        let mut width = 0.0f32;
        let mut prev: Option<ab_glyph::GlyphId> = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                width += scaled.kern(p, gid);
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        let mut caret = dx + (dw - width) / 2.0;
        let mut prev: Option<ab_glyph::GlyphId> = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                caret += scaled.kern(p, gid);
            }
            let glyph: Glyph = gid.with_scale_and_position(scale, ab_glyph::point(caret, baseline));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let color = src.text_color;
                outlined.draw(|gx, gy, coverage| {
                    let x = bounds.min.x as i32 + gx as i32;
                    let y = bounds.min.y as i32 + gy as i32;
                    if x < 0 || y < 0 || x >= dst.width as i32 || y >= dst.height as i32 {
                        return;
                    }
                    let di = ((y as u32 * dst.width + x as u32) * 4) as usize;
                    let a = coverage * opacity;
                    for c in 0..3 {
                        let s = color[c] as f32 / 255.0;
                        let d = dst.rgba[di + c] as f32 / 255.0;
                        dst.rgba[di + c] = ((s * a + d * (1.0 - a)) * 255.0).round() as u8;
                    }
                    dst.rgba[di + 3] = 255;
                });
            }
            caret += scaled.h_advance(gid);
            prev = Some(gid);
        }
        baseline += line_h;
    }
}

/// Render a scene. `capture_frames` maps source id -> latest captured frame.
pub fn render_scene(
    scene: &Scene,
    width: u32,
    height: u32,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
) -> Frame {
    render_scene_in(
        scene,
        std::slice::from_ref(scene),
        width,
        height,
        capture_frames,
        images,
        chatbox_message_limit,
    )
}

/// Render a scene at an output preset's canvas size for one orientation.
/// Source rects are normalized, so the same scene composes identically at
/// 720p and 1080p; only the raster size changes. Dual output calls this
/// once per orientation with the same preset.
#[allow(dead_code)] // kept API; engine uses the _into scratch variant
pub fn render_scene_output(
    scene: &Scene,
    all_scenes: &[Scene],
    preset: OutputPreset,
    orientation: Orientation,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
) -> Frame {
    let mut dst = Frame::default();
    render_scene_output_into(
        scene,
        all_scenes,
        preset,
        orientation,
        capture_frames,
        images,
        chatbox_message_limit,
        &mut dst,
    );
    dst
}

/// 1.0.52: render into a caller-owned scratch frame (engine hot
/// path). Pixel-identical to render_scene_output; the buffer
/// allocation is reused across ticks.
#[allow(clippy::too_many_arguments)]
pub fn render_scene_output_into(
    scene: &Scene,
    all_scenes: &[Scene],
    preset: OutputPreset,
    orientation: Orientation,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
    dst: &mut Frame,
) {
    let (width, height) = preset.canvas_size(orientation);
    render_scene_in_into(
        scene,
        all_scenes,
        width,
        height,
        capture_frames,
        images,
        chatbox_message_limit,
        dst,
    )
}

/// Render with the full scene list available for nested-scene sources.
pub fn render_scene_in(
    scene: &Scene,
    all_scenes: &[Scene],
    width: u32,
    height: u32,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
) -> Frame {
    let mut dst = Frame::default();
    render_scene_in_into(
        scene,
        all_scenes,
        width,
        height,
        capture_frames,
        images,
        chatbox_message_limit,
        &mut dst,
    );
    dst
}

/// Scratch-buffer variant of render_scene_in (see above).
#[allow(clippy::too_many_arguments)]
pub fn render_scene_in_into(
    scene: &Scene,
    all_scenes: &[Scene],
    width: u32,
    height: u32,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
    dst: &mut Frame,
) {
    dst.resize_to(width, height);
    dst.fill_solid([8, 9, 14, 255]);
    render_sources(
        &scene.sources,
        all_scenes,
        dst,
        capture_frames,
        images,
        0,
        chatbox_message_limit,
    );
}

fn render_sources(
    sources: &[Source],
    all_scenes: &[Scene],
    dst: &mut Frame,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    depth: usize,
    chatbox_message_limit: u32,
) {
    if depth > 8 {
        return;
    }
    let (width, height) = (dst.width, dst.height);
    for src in sources {
        if !src.visible {
            continue;
        }
        let rect = (
            src.x * width as f32,
            src.y * height as f32,
            src.w * width as f32,
            src.h * height as f32,
        );
        match src.kind {
            SourceKind::Color => {
                let solid = Frame::solid(2, 2, [src.color[0], src.color[1], src.color[2], 255]);
                blit(dst, &solid, rect, src);
            }
            SourceKind::Text => draw_text(dst, src, rect, height as f32),
            SourceKind::Image => {
                if let Some(img) = images.get(&src.image_path) {
                    blit(dst, &img, rect, src);
                }
            }
            SourceKind::ImageSlideshow => {
                if let Some((path, next)) = slideshow_current_next(&src.image_path) {
                    if let Some(img) = images.get(&path) {
                        blit(dst, &img, rect, src);
                    }
                    // Warm the next slide through the same async
                    // cache so the 5s advance does not blank
                    // while it decodes.
                    if let Some(next) = next {
                        if next != path {
                            let _ = images.get(&next);
                        }
                    }
                }
            }
            SourceKind::DisplayCapture
            | SourceKind::WindowCapture
            | SourceKind::GameCapture
            | SourceKind::Camera
            | SourceKind::Media
            | SourceKind::MobileCast
            | SourceKind::IphoneUsb
            | SourceKind::Browser
            | SourceKind::Guest
            | SourceKind::PluginOverlay => {
                if let Some(img) = capture_frames.get(&src.id) {
                    if src.face_ar != crate::extras::FaceArStyle::Off
                        && !src.flip_h && !src.flip_v
                        && src.crop_l == 0.0 && src.crop_t == 0.0 && src.crop_r == 0.0 && src.crop_b == 0.0
                    {
                        // No full-frame clone: blit, then draw AR
                        // clipped to the face box (1.0.54).
                        blit(dst, img, rect, src);
                        if let Some(face) = crate::extras::face_ar_box(img, src.face_ar) {
                            crate::extras::draw_face_ar_rect(dst, rect, src.face_ar, face);
                        }
                    } else if src.face_ar != crate::extras::FaceArStyle::Off {
                        let mut framed = (**img).clone();
                        crate::extras::apply_face_ar(&mut framed, src.face_ar);
                        blit(dst, &framed, rect, src);
                    } else {
                        blit(dst, img, rect, src);
                    }
                }
            }
            SourceKind::Chatbox => draw_chatbox(dst, src, rect, chatbox_message_limit),
            SourceKind::AiCohost => draw_cohost(dst, src, rect, capture_frames.get(&src.id).map(|f| &**f)),
            SourceKind::Counter => draw_counter(dst, src, rect),
            SourceKind::Group => {
                // render children into a transparent temp at group size, then
                // blit with the group's own opacity/filters/chroma
                let gw = (rect.2.round() as u32).clamp(2, 3840);
                let gh = (rect.3.round() as u32).clamp(2, 3840);
                let mut temp = Frame::new(gw, gh);
                render_sources(
                    &src.children,
                    all_scenes,
                    &mut temp,
                    capture_frames,
                    images,
                    depth + 1,
                    chatbox_message_limit,
                );
                blit(dst, &temp, rect, src);
            }
            SourceKind::NestedScene => {
                if let Some(nested) = all_scenes.iter().find(|s| s.name == src.scene_ref) {
                    let gw = (rect.2.round() as u32).clamp(2, 3840);
                    let gh = (rect.3.round() as u32).clamp(2, 3840);
                    let mut temp = Frame::new(gw, gh);
                    render_sources(
                        &nested.sources,
                        all_scenes,
                        &mut temp,
                        capture_frames,
                        images,
                        depth + 1,
                        chatbox_message_limit,
                    );
                    blit(dst, &temp, rect, src);
                }
            }
        }
    }
}


// ---- Adi AI stage overlay helpers ----
// The head itself is ONLY Ximena's own ai-host-manusia.html frame
// (browser capture). There is no native/fallback head mesh: when
// no frame has arrived yet the stage shows its background plus a
// waiting status, never a different head.

fn put_px(dst: &mut Frame, x: i32, y: i32, c: [u8; 4]) {
    if x >= 0 && y >= 0 && x < dst.width as i32 && y < dst.height as i32 {
        let di = ((y as u32 * dst.width + x as u32) * 4) as usize;
        let a = c[3] as u32;
        if a >= 255 {
            dst.rgba[di..di + 3].copy_from_slice(&c[..3]);
        } else if a > 0 {
            for i in 0..3 {
                dst.rgba[di + i] =
                    ((c[i] as u32 * a + dst.rgba[di + i] as u32 * (255 - a)) / 255) as u8;
            }
        }
        dst.rgba[di + 3] = 255;
    }
}

fn fill_rect_px(dst: &mut Frame, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 4]) {
    // 1.0.41: row-slice fill instead of per-pixel put_px (clip +
    // bounds + branch per pixel). Pixel-identical to put_px:
    // alpha 255 copies RGB, alpha 0 leaves RGB, in between the
    // same (c*a + dst*(255-a)) / 255 integer blend, and the
    // destination alpha is always forced to 255.
    let (xa, xb) = (x0.max(0), x1.min(dst.width as i32));
    let (ya, yb) = (y0.max(0), y1.min(dst.height as i32));
    if xa >= xb || ya >= yb {
        return;
    }
    let (xa, xb, ya, yb) = (xa as usize, xb as usize, ya as usize, yb as usize);
    let stride = dst.width as usize * 4;
    let a = c[3] as u32;
    if a >= 255 {
        // Fill the first row, then memcpy it down (identical
        // rows by construction).
        let first = ya * stride + xa * 4..ya * stride + xb * 4;
        for px in dst.rgba[first.clone()].chunks_exact_mut(4) {
            px.copy_from_slice(&c);
        }
        for y in ya + 1..yb {
            dst.rgba.copy_within(first.clone(), y * stride + xa * 4);
        }
    } else if a == 0 {
        for y in ya..yb {
            let row = &mut dst.rgba[y * stride + xa * 4..y * stride + xb * 4];
            for px in row.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
    } else {
        // Constant-alpha blend: c*a and 255-a hoisted out of the
        // pixel loop; per-row slices, no per-pixel clipping.
        let inv = 255 - a;
        let ca = [c[0] as u32 * a, c[1] as u32 * a, c[2] as u32 * a];
        for y in ya..yb {
            let row = &mut dst.rgba[y * stride + xa * 4..y * stride + xb * 4];
            for px in row.chunks_exact_mut(4) {
                px[0] = ((ca[0] + px[0] as u32 * inv) / 255) as u8;
                px[1] = ((ca[1] + px[1] as u32 * inv) / 255) as u8;
                px[2] = ((ca[2] + px[2] as u32 * inv) / 255) as u8;
                px[3] = 255;
            }
        }
    }
}

fn fill_rounded_rect(dst: &mut Frame, rect: (f32, f32, f32, f32), r: f32, c: [u8; 4]) {
    let (dx, dy, dw, dh) = rect;
    let r = r.min(dw / 2.0).min(dh / 2.0);
    for yy in dy as i32..(dy + dh) as i32 {
        for xx in dx as i32..(dx + dw) as i32 {
            let lx = xx as f32 + 0.5 - dx;
            let ly = yy as f32 + 0.5 - dy;
            let cx = lx.clamp(r, dw - r);
            let cy = ly.clamp(r, dh - r);
            if (lx - cx).powi(2) + (ly - cy).powi(2) <= r * r {
                put_px(dst, xx, yy, c);
            }
        }
    }
}

fn fill_ellipse(dst: &mut Frame, cx: f32, cy: f32, rx: f32, ry: f32, c: [u8; 4]) {
    if rx < 0.5 || ry < 0.5 {
        return;
    }
    for yy in (cy - ry) as i32..=(cy + ry) as i32 {
        for xx in (cx - rx) as i32..=(cx + rx) as i32 {
            let q = ((xx as f32 + 0.5 - cx) / rx).powi(2)
                + ((yy as f32 + 0.5 - cy) / ry).powi(2);
            if q <= 1.0 {
                put_px(dst, xx, yy, c);
            }
        }
    }
}

fn draw_line(dst: &mut Frame, a: (f32, f32), b: (f32, f32), c: [u8; 4], thick: i32) {
    let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as i32).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (a.0 + (b.0 - a.0) * t) as i32;
        let y = (a.1 + (b.1 - a.1) * t) as i32;
        for oy in 0..thick.max(1) {
            for ox in 0..thick.max(1) {
                put_px(dst, x + ox, y + oy, c);
            }
        }
    }
}

/// Scanline triangle fill (fast enough for ~2k small mesh tris).
fn fill_tri(dst: &mut Frame, mut p: [(f32, f32); 3], c: [u8; 4]) {
    p.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let (x0, y0) = p[0];
    let (x1, y1) = p[1];
    let (x2, y2) = p[2];
    if y2 - y0 < 0.5 {
        return;
    }
    let edge = |ya: f32, yb: f32, xa: f32, xb: f32, y: f32| -> f32 {
        if (yb - ya).abs() < 0.001 {
            xa
        } else {
            xa + (xb - xa) * (y - ya) / (yb - ya)
        }
    };
    for yy in y0.ceil() as i32..=(y2.floor() as i32) {
        let y = yy as f32 + 0.5;
        if y < y0 || y > y2 {
            continue;
        }
        let xa = edge(y0, y2, x0, x2, y);
        let xb = if y < y1 {
            edge(y0, y1, x0, x1, y)
        } else {
            edge(y1, y2, x1, x2, y)
        };
        let (lo, hi) = if xa < xb { (xa, xb) } else { (xb, xa) };
        for xx in lo.ceil() as i32..=(hi.floor() as i32) {
            put_px(dst, xx, yy, c);
        }
    }
}

fn text_width_px(px: f32, text: &str) -> f32 {
    let Some(font) = font() else { return 0.0 };
    use ab_glyph::{Font, PxScale, ScaleFont};
    let scaled = font.as_scaled(PxScale::from(px));
    let mut width = 0.0f32;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            width += scaled.kern(p, gid);
        }
        width += scaled.h_advance(gid);
        prev = Some(gid);
    }
    width
}

/// Left-aligned bold text at an exact pixel size; returns width.
fn draw_text_px(
    dst: &mut Frame,
    text: &str,
    x: f32,
    baseline: f32,
    px: f32,
    color: [u8; 3],
    opacity: f32,
) -> f32 {
    let Some(font) = font() else { return 0.0 };
    use ab_glyph::{Font, Glyph, PxScale, ScaleFont};
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let mut caret = x;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            caret += scaled.kern(p, gid);
        }
        let glyph: Glyph =
            gid.with_scale_and_position(scale, ab_glyph::point(caret, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let gx = bounds.min.x as i32 + gx as i32;
                let gy = bounds.min.y as i32 + gy as i32;
                let a = (coverage * opacity * 255.0) as u8;
                put_px(dst, gx, gy, [color[0], color[1], color[2], a]);
            });
        }
        caret += scaled.h_advance(gid);
        prev = Some(gid);
    }
    caret - x
}

fn draw_text_center_px(
    dst: &mut Frame,
    text: &str,
    cx: f32,
    baseline: f32,
    px: f32,
    color: [u8; 3],
    opacity: f32,
) {
    let w = text_width_px(px, text);
    // Soft shadow first, like burned-in LIVE captions.
    draw_text_px(dst, text, cx - w / 2.0 + 2.0, baseline + 2.0, px, [0, 0, 0], opacity * 0.55);
    draw_text_px(dst, text, cx - w / 2.0, baseline, px, color, opacity);
}

fn wrap_px(text: &str, px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let trial = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if text_width_px(px, &trial) > max_w && !cur.is_empty() {
            lines.push(cur);
            cur = word.to_string();
            if lines.len() >= max_lines {
                break;
            }
        } else {
            cur = trial;
        }
    }
    if lines.len() < max_lines && !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn draw_rose(dst: &mut Frame, cx: f32, cy: f32, r: f32) {
    // Stem + leaf.
    draw_line(dst, (cx, cy + r * 0.4), (cx - r * 0.15, cy + r * 1.25), [52, 199, 123, 255], 3);
    fill_ellipse(dst, cx + r * 0.42, cy + r * 0.95, r * 0.42, r * 0.20, [52, 199, 123, 255]);
    // Petals: concentric offset circles, deep red to bright.
    for (k, col) in [
        (1.0f32, [190, 24, 55, 255]),
        (0.74, [225, 29, 72, 255]),
        (0.50, [244, 63, 94, 255]),
        (0.30, [251, 113, 133, 255]),
    ] {
        fill_ellipse(dst, cx, cy, r * k, r * 0.88 * k, col);
    }
    fill_ellipse(dst, cx, cy, r * 0.14, r * 0.12, [255, 205, 210, 255]);
}

/// Small code-drawn donut (gift prompt icon).
fn draw_donut(dst: &mut Frame, cx: f32, cy: f32, r: f32) {
    fill_ellipse(dst, cx, cy, r, r * 0.92, [222, 164, 96, 255]); // dough
    fill_ellipse(dst, cx, cy - r * 0.08, r * 0.88, r * 0.78, [244, 114, 182, 255]); // frosting
    fill_ellipse(dst, cx, cy, r * 0.34, r * 0.30, [8, 9, 14, 255]); // hole
    // Sprinkles.
    let cols = [[255, 255, 255, 255], [96, 220, 255, 255], [255, 230, 90, 255]];
    for i in 0..14 {
        let a = i as f32 * 2.39996; // golden angle scatter
        let rr = r * (0.48 + 0.34 * ((i * 37 % 10) as f32 / 10.0));
        let x = cx + rr * a.cos();
        let y = cy - r * 0.08 + rr * 0.82 * a.sin();
        draw_line(dst, (x, y), (x + r * 0.16, y + r * 0.05), cols[i % 3], 2);
    }
}

fn avatar_color(user: &str) -> [u8; 3] {
    const PALETTE: &[[u8; 3]] = &[
        [167, 139, 250],
        [96, 165, 250],
        [52, 211, 153],
        [251, 191, 36],
        [244, 114, 182],
        [45, 212, 191],
    ];
    let h = user.bytes().fold(0usize, |a, b| a.wrapping_add(b as usize * 31));
    PALETTE[h % PALETTE.len()]
}

fn draw_avatar(dst: &mut Frame, cx: f32, cy: f32, r: f32, user: &str) {
    let col = avatar_color(user);
    fill_ellipse(dst, cx, cy, r, r, [col[0], col[1], col[2], 255]);
    let initial = user
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();
    draw_text_center_px(dst, &initial, cx, cy + r * 0.38, r * 1.05, [20, 20, 28], 1.0);
}

/// Proper filled heart (implicit curve), gift-menu icon.
fn draw_heart_icon(dst: &mut Frame, cx: f32, cy: f32, r: f32) {
    for yy in (cy - r) as i32..=(cy + r) as i32 {
        for xx in (cx - r) as i32..=(cx + r) as i32 {
            let x = (xx as f32 + 0.5 - cx) / r * 1.25;
            let y = -(yy as f32 + 0.5 - cy) / r * 1.25 + 0.18;
            let q = x * x + y * y - 1.0;
            if q * q * q - x * x * y * y * y <= 0.0 {
                put_px(dst, xx, yy, [244, 114, 182, 255]);
            }
        }
    }
}

/// Lightning bolt polygon, gift-menu icon.
fn draw_bolt_icon(dst: &mut Frame, cx: f32, cy: f32, r: f32) {
    let p = [
        (cx + r * 0.35, cy - r),
        (cx - r * 0.55, cy + r * 0.18),
        (cx - r * 0.05, cy + r * 0.18),
        (cx - r * 0.35, cy + r),
        (cx + r * 0.55, cy - r * 0.18),
        (cx + r * 0.05, cy - r * 0.18),
    ];
    fill_tri(dst, [p[0], p[1], p[2]], [170, 110, 255, 255]);
    fill_tri(dst, [p[2], p[3], p[4]], [170, 110, 255, 255]);
    fill_tri(dst, [p[2], p[4], p[5]], [170, 110, 255, 255]);
    fill_tri(dst, [p[0], p[2], p[5]], [196, 150, 255, 255]);
}

/// Gold crown, gift-menu icon.
fn draw_crown_icon(dst: &mut Frame, cx: f32, cy: f32, r: f32) {
    let w = r * 1.7;
    let x0 = cx - w / 2.0;
    let base_y = cy + r * 0.62;
    for i in 0..3 {
        let tx = x0 + w * i as f32 / 3.0;
        let peak = if i == 1 { r * 1.25 } else { r * 0.95 };
        fill_tri(dst, [(tx, base_y), (tx + w / 6.0, base_y - peak), (tx + w / 3.0, base_y)],
                 [255, 196, 64, 255]);
        fill_ellipse(dst, tx + w / 6.0, base_y - peak, r * 0.14, r * 0.14, [255, 230, 140, 255]);
    }
    fill_rounded_rect(dst, (x0, base_y - r * 0.18, w, r * 0.34), r * 0.10, [240, 170, 40, 255]);
}

/// Viewer profile-photo cache: URL -> decoded frame (None = failed,
/// fall back to initial). Downloads run on a side thread, capped,
/// https avatar CDN only; compositor never blocks on network.
fn avatar_photo(url: &str) -> Option<Arc<Frame>> {
    use std::sync::Mutex as M;
    static CACHE: M<Option<HashMap<String, Option<Arc<Frame>>>>> = M::new(None);
    if url.is_empty() || !url.starts_with("https://") {
        return None;
    }
    {
        let mut g = CACHE.lock().unwrap();
        let map = g.get_or_insert_with(HashMap::new);
        if let Some(v) = map.get(url) {
            return v.clone();
        }
        if map.len() > 200 {
            map.clear();
        }
        map.insert(url.to_string(), None); // in-flight / fallback
    }
    let u = url.to_string();
    std::thread::spawn(move || {
        let parsed = u.strip_prefix("https://").and_then(|rest| {
            let (host, path) = rest.split_once('/')?;
            Some((host.to_string(), format!("/{path}")))
        });
        let frame = parsed.and_then(|(host, path)| {
            let resp = crate::platform::https_request(
                "GET", &host, &path,
                &[("User-Agent".into(), "Mozilla/5.0".into())], None,
            ).ok()?;
            if resp.status != 200 || resp.body.len() > 2_000_000 {
                return None;
            }
            let img = image::load_from_memory(&resp.body).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            if w == 0 || h == 0 || w > 1024 || h > 1024 {
                return None;
            }
            Some(Arc::new(Frame { width: w, height: h, rgba: img.into_raw() }))
        });
        if let Some(f) = frame {
            let mut g = CACHE.lock().unwrap();
            if let Some(map) = g.as_mut() {
                map.insert(u, Some(f));
            }
        }
    });
    None
}

/// Circular avatar: real profile photo when available, else the
/// coloured initial. `alpha` fades the whole avatar.
fn draw_avatar_photo(dst: &mut Frame, cx: f32, cy: f32, r: f32, user: &str, url: &str, alpha: f32) {
    if let Some(img) = avatar_photo(url) {
        let (iw, ih) = (img.width as f32, img.height as f32);
        let side = iw.min(ih);
        let ox = (iw - side) / 2.0;
        let oy = (ih - side) / 2.0;
        for yy in (cy - r) as i32..=(cy + r) as i32 {
            for xx in (cx - r) as i32..=(cx + r) as i32 {
                let q = ((xx as f32 + 0.5 - cx) / r).powi(2) + ((yy as f32 + 0.5 - cy) / r).powi(2);
                if q > 1.0 { continue; }
                let sx = (ox + (xx as f32 + 0.5 - (cx - r)) / (2.0 * r) * side) as i32;
                let sy = (oy + (yy as f32 + 0.5 - (cy - r)) / (2.0 * r) * side) as i32;
                if sx < 0 || sy < 0 || sx >= img.width as i32 || sy >= img.height as i32 { continue; }
                let si = ((sy as u32 * img.width + sx as u32) * 4) as usize;
                put_px(dst, xx, yy, [img.rgba[si], img.rgba[si + 1], img.rgba[si + 2], (255.0 * alpha) as u8]);
            }
        }
        return;
    }
    let col = avatar_color(user);
    fill_ellipse(dst, cx, cy, r, r, [col[0], col[1], col[2], (255.0 * alpha) as u8]);
    let initial = user.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_ascii_uppercase().to_string();
    draw_text_center_px(dst, &initial, cx, cy + r * 0.38, r * 1.05, [20, 20, 28], alpha);
}

/// Full-screen AI host display: black portrait stage, question/gift
/// card on top, giant wireframe head, karaoke caption, recent chat
/// bottom-left, real gift prompts on the right while the comment
/// reader is connected.
fn draw_cohost_head(
    dst: &mut Frame,
    src: &Source,
    rect: (f32, f32, f32, f32),
    frame: Option<&Frame>,
    hud: &crate::cohost::HudState,
) {
    let (dx, dy, dw, dh) = rect;
    if dw < 80.0 || dh < 80.0 {
        return;
    }
    if hud.persona == "guru" {
        // Pak Guru AI is her COMPLETE classroom scene, not a head:
        // show the whole frame exactly as her file renders it.
        // No Micin accessories over it (no gift menu, HUD rings,
        // collar, title, waveform, narration strip) — her scene
        // already has the board, name and reactions built in.
        let opacity = src.opacity.clamp(0.0, 1.0);
        fill_rect_px(dst, dx as i32, dy as i32, (dx + dw) as i32, (dy + dh) as i32,
                     [3, 3, 5, (255.0 * opacity) as u8]);
        if let Some(img) = frame {
            blit(dst, img, rect, src);
        } else {
            // No frame yet: honest waiting status only, never a
            // substitute scene/head.
            let wait_px = (dh * 0.021).clamp(14.0, 28.0);
            draw_text_center_px(dst, "Menunggu Pak Guru AI\u{2026}",
                                dx + dw / 2.0, dy + dh * 0.45, wait_px * 0.88,
                                [226, 232, 240], opacity);
            if !hud.head_status.is_empty() {
                let sub_px = (dh * 0.0155).clamp(11.0, 20.0);
                for (i, line) in wrap_px(&hud.head_status, sub_px, dw * 0.80, 3).iter().enumerate() {
                    draw_text_center_px(dst, line, dx + dw / 2.0,
                                        dy + dh * 0.45 + wait_px * (1.5 + i as f32 * 1.3),
                                        sub_px, [156, 164, 178], opacity);
                }
            }
        }
        return;
    }
    let opacity = src.opacity.clamp(0.0, 1.0);
    let t_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f32)
        .unwrap_or(0.0);
    let effect = if hud.gift_active() { hud.gift_effect.as_str() } else { "" };
    // Donut gift = dance sway: the whole head stage rocks gently.
    let sway = if effect == "donut" || effect == "crown" {
        (t_ms / 280.0).sin() * dw * 0.012
    } else {
        0.0
    };
    // Stage background first: her head frame now sits in a sub-rect
    // (left-of-centre like the reference), so the rest of the stage
    // must be painted, not left as whatever was underneath.
    fill_rect_px(dst, dx as i32, dy as i32, (dx + dw) as i32, (dy + dh) as i32,
                 [3, 3, 5, (255.0 * opacity) as u8]);
    if let Some(img) = frame {
        // Reference proportions (measured on the Micin example,
        // 1.0.32 side-by-side audit): head centre x ~37.5% of width,
        // head half-width ~27%, crown ~20.5% of height, chin ~57%.
        // Her page/file is untouched; only the captured frame is
        // cropped (x 16.6%..88.6%, y 22.4%..94.4%) and placed in a
        // 0.828-scale sub-rect so the gift menu on the right has its
        // own column instead of overlapping the head.
        // 1.0.52: explicit crop, no per-frame Source clone.
        let zoom_crop = (
            src.crop_l + 0.166 * (1.0 - src.crop_l - src.crop_r),
            src.crop_r + 0.114 * (1.0 - src.crop_l - src.crop_r),
            src.crop_t + 0.224 * (1.0 - src.crop_t - src.crop_b),
            src.crop_b + 0.056 * (1.0 - src.crop_t - src.crop_b),
        );
        blit_cropped(dst, img, (dx - dw * 0.030 + sway, dy + dh * 0.060, dw * 0.900, dh * 0.900), src, zoom_crop);
        // Fade the sub-rect right/bottom edges into the stage
        // background so no vertical seam shows where her page ends.
        let edge_x = dx + dw * 0.870 + sway;
        let fade_w = dw * 0.13;
        for i in 0..fade_w as i32 {
            let f = i as f32 / fade_w;
            let x = (edge_x - fade_w + i as f32) as i32;
            fill_rect_px(dst, x, dy as i32, x + 1, (dy + dh) as i32,
                         [3, 3, 5, (f * f * 255.0 * opacity) as u8]);
        }
        let edge_y = dy + dh * 0.960;
        let fade_h = dh * 0.05;
        for i in 0..fade_h as i32 {
            let f = i as f32 / fade_h;
            let y = (edge_y - fade_h + i as f32) as i32;
            fill_rect_px(dst, dx as i32, y, (dx + dw) as i32, y + 1,
                         [3, 3, 5, (f * f * 255.0 * opacity) as u8]);
        }
    } else {
        // No browser frame yet: stage background + honest waiting
        // status only. NEVER a substitute head (Ximena, 1.0.28:
        // "kenapa ada fallback kocak").
        fill_rect_px(dst, dx as i32, dy as i32, (dx + dw) as i32, (dy + dh) as i32,
                     [4, 5, 8, (255.0 * opacity) as u8]);
        // Soft radial-ish glow where her head will appear.
        for i in (0..8).rev() {
            let f = i as f32 / 8.0;
            fill_ellipse(dst, dx + dw * 0.380, dy + dh * 0.392,
                         dw * 0.30 * (0.35 + 0.65 * f), dh * 0.20 * (0.35 + 0.65 * f),
                         [26, 18, 38, ((1.0 - f) * 26.0 * opacity) as u8]);
        }
        let wait_px = (dh * 0.021).clamp(14.0, 28.0);
        draw_text_center_px(dst, "Menunggu kepala Adi AI\u{2026}",
                            dx + dw * 0.380, dy + dh * 0.392, wait_px * 0.88,
                            [226, 232, 240], opacity);
        if !hud.head_status.is_empty() {
            let sub_px = (dh * 0.0155).clamp(11.0, 20.0);
            for (i, line) in wrap_px(&hud.head_status, sub_px, dw * 0.80, 3).iter().enumerate() {
                draw_text_center_px(dst, line, dx + dw / 2.0,
                                    dy + dh * 0.392 + wait_px * (1.5 + i as f32 * 1.3),
                                    sub_px, [156, 164, 178], opacity);
            }
        }
    }
    // ---- gift effects over the head ----
    // Effect geometry follows the head actually on stage. Her page
    // frame is zoom-cropped above (crop x .166, y .224, size .72),
    // so her head metrics (centre x .494, centre y .490, half-width
    // .235, eyes .472, crown .318, mouth .578 in the raw frame)
    // map through (v - crop_start) / 0.72.
    // Mapped through the 0.828 sub-rect above: centre x .375,
    // half-width .270, crown .205, eyes .382, mouth .504.
    let (hx, hy, hr, eye_y, eye_dx, head_top, mouth_y) =
        (dx + dw * 0.380 + sway, dy + dh * 0.392, dw * 0.293,
         dy + dh * 0.370, dw * 0.104, dy + dh * 0.178, dy + dh * 0.503);
    match effect {
        "rose" => {
            // Neon pink pulse rings.
            for ring in 0..3 {
                let ph = ((t_ms / 900.0) + ring as f32 / 3.0) % 1.0;
                let rr = hr * (0.75 + ph * 0.85);
                let a = ((1.0 - ph) * 190.0) as u8;
                let steps = 64;
                let mut prev = None;
                for i in 0..=steps {
                    let ang = i as f32 / steps as f32 * std::f32::consts::TAU;
                    let pt = (hx + rr * ang.cos(), hy + rr * 1.28 * ang.sin());
                    if let Some(pr) = prev { draw_line(dst, pr, pt, [255, 64, 160, a], 3); }
                    prev = Some(pt);
                }
            }
        }
        "heart" => {
            // Cyber-blue glasses + headset, drawn as clean continuous
            // lines (no dotted blobs, no solid blocks).
            let cy = eye_y;
            let lens_rx = eye_dx * 0.78;
            let lens_ry = eye_dx * 0.46;
            for sgn in [-1.0f32, 1.0] {
                let ex = hx + sgn * eye_dx;
                // Lens outline.
                let mut prev = (ex + lens_rx, cy);
                for i in 1..=48 {
                    let a = i as f32 / 48.0 * std::f32::consts::TAU;
                    let pt = (ex + lens_rx * a.cos(), cy + lens_ry * a.sin());
                    draw_line(dst, prev, pt, [64, 200, 255, 255], 3);
                    prev = pt;
                }
                // Temple arm from lens to ear.
                draw_line(dst, (ex + sgn * lens_rx, cy - lens_ry * 0.3),
                          (hx + sgn * hr * 0.98, cy - dh * 0.012), [64, 200, 255, 255], 3);
                // Ear cup: slim rounded cup with inner cushion + accent.
                let cup_w = dw * 0.040;
                let cup_h = dh * 0.066;
                let cup_x = hx + sgn * hr * 0.94 - cup_w / 2.0;
                let cup_y = cy - cup_h * 0.42;
                fill_rounded_rect(dst, (cup_x, cup_y, cup_w, cup_h), cup_w * 0.42, [18, 52, 92, 255]);
                fill_rounded_rect(dst, (cup_x + cup_w * 0.22, cup_y + cup_h * 0.14, cup_w * 0.56, cup_h * 0.72),
                                  cup_w * 0.28, [10, 30, 58, 255]);
                fill_ellipse(dst, cup_x + cup_w / 2.0, cup_y + cup_h / 2.0, cup_w * 0.13, cup_w * 0.13, [255, 170, 60, 255]);
            }
            // Bridge.
            draw_line(dst, (hx - eye_dx + lens_rx, cy - lens_ry * 0.25),
                      (hx + eye_dx - lens_rx, cy - lens_ry * 0.25), [64, 200, 255, 255], 3);
            // Headband: one smooth arc hugging the crown.
            let mut prev: Option<(f32, f32)> = None;
            for i in 0..=40 {
                let a = std::f32::consts::PI * (0.10 + 0.80 * i as f32 / 40.0);
                let pt = (hx + hr * 0.98 * a.cos(), head_top + dh * 0.125 - dh * 0.135 * a.sin());
                if let Some(pr) = prev { draw_line(dst, pr, pt, [64, 200, 255, 255], 3); }
                prev = Some(pt);
            }
            // Mic boom to the mouth corner.
            draw_line(dst, (hx + hr * 1.0, cy + dh * 0.028), (hx + dw * 0.062, mouth_y), [64, 200, 255, 255], 3);
            fill_ellipse(dst, hx + dw * 0.058, mouth_y, dw * 0.011, dw * 0.011, [255, 170, 60, 255]);
        }
        "donut" => {
            // Solar flare rays.
            for i in 0..16 {
                let a = i as f32 / 16.0 * std::f32::consts::TAU + t_ms / 2400.0;
                let r1 = hr * 1.02;
                let r2 = hr * (1.30 + 0.16 * ((t_ms / 300.0) + i as f32).sin().abs());
                draw_line(dst, (hx + r1 * a.cos(), hy + r1 * 1.25 * a.sin()),
                          (hx + r2 * a.cos(), hy + r2 * 1.25 * a.sin()), [255, 176, 32, 210], 3);
            }
        }
        "plasma" | "crown" => {
            // Void-plasma lightning bolts around the head.
            for bolt in 0..5 {
                let seed = (bolt as f32) * 2.39996 + (t_ms / 700.0).floor() * 1.7;
                let mut x = hx + hr * 1.15 * seed.cos();
                let mut y = hy - dh * 0.24 + (bolt as f32) * dh * 0.09;
                for seg in 0..6 {
                    let nx = x + ((seg * 37 + bolt * 13) % 40) as f32 - 20.0;
                    let ny = y + dh * 0.045;
                    draw_line(dst, (x, y), (nx, ny), [170, 110, 255, 235], 3);
                    draw_line(dst, (x, y), (nx, ny), [235, 220, 255, 255], 1);
                    x = nx; y = ny;
                }
            }
            if effect == "crown" {
                // Gold crown sitting on the head.
                let cw = hr * 1.2;
                let cx0 = hx - cw / 2.0;
                let cy0 = head_top - dh * 0.07;
                let ch = dh * 0.075;
                for i in 0..5 {
                    let x0 = cx0 + cw * i as f32 / 5.0;
                    let peak = if i % 2 == 0 { ch } else { ch * 0.55 };
                    fill_tri(dst, [(x0, cy0 + ch), (x0 + cw / 10.0, cy0 + ch - peak), (x0 + cw / 5.0, cy0 + ch)],
                             [255, 196, 64, 255]);
                    fill_ellipse(dst, x0 + cw / 10.0, cy0 + ch - peak, dw * 0.012, dw * 0.012, [255, 230, 140, 255]);
                }
                fill_rounded_rect(dst, (cx0, cy0 + ch * 0.82, cw, ch * 0.30), ch * 0.12, [240, 170, 40, 255]);
            }
        }
        _ => {}
    }
    // ---- HUD rings + collar, like the reference example ----
    // Two elliptical arcs circling above the crown with orange tick
    // marks and dots; her head itself is untouched.
    if hud.enabled {
        // Reference rings are thin broken arcs hugging the crown
        // (right tip ~82% width, top ~19% height), not full ellipses
        // crossing the face. Only the upper/side arcs are drawn.
        for (ring, (rx, ry, cy_off, col)) in [
            (hr * 1.62, dh * 0.034, dh * 0.018, [64, 200, 255, 215]),
            (hr * 1.78, dh * 0.044, dh * 0.006, [64, 160, 255, 140]),
        ].iter().enumerate() {
            let cy = head_top + cy_off;
            let mut prev: Option<(f32, f32)> = None;
            for i in 0..=96 {
                let a = i as f32 / 96.0 * std::f32::consts::TAU;
                let pt = (hx + rx * a.cos(), cy + ry * a.sin());
                // Broken arcs: skip the front-bottom sweep and two
                // short gaps at the upper sides, like the example.
                let gap = a.sin() > 0.18
                    || (a.sin() < -0.72 && a.cos().abs() > 0.62 && a.cos().abs() < 0.80);
                if let Some(pr) = prev {
                    if !gap {
                        draw_line(dst, pr, pt, *col, 2 - ring as i32);
                    }
                }
                prev = Some(pt);
                if i % 8 == 0 && a.sin() < -0.25 {
                    // Short orange tick marks standing on the ring.
                    let tx = hx + rx * a.cos();
                    let ty = cy + ry * a.sin();
                    draw_line(dst, (tx, ty), (tx, ty - dh * 0.013), [255, 150, 60, 230], 2);
                }
            }
        }
        for (fx, fy) in [(-1.05f32, 0.035f32), (1.35, 0.045), (-0.45, -0.015)] {
            fill_ellipse(dst, hx + hr * fx, head_top + dh * fy, dw * 0.005, dw * 0.005, [255, 170, 60, 255]);
        }
        // Collar base under the chin: wide trapezoid plate like the
        // example (x ~5%..68%, y ~55.5%..61.7%), cyan outline,
        // centre panel with three orange dots.
        let collar_y = dy + dh * 0.575;
        let collar_h = dh * 0.062;
        let top_w = dw * 0.56;
        let bot_w = dw * 0.66;
        let cx = hx;
        for row in 0..(collar_h as i32).max(1) {
            let f = row as f32 / collar_h;
            let w = top_w + (bot_w - top_w) * f;
            fill_rect_px(dst, (cx - w / 2.0) as i32, (collar_y + row as f32) as i32,
                         (cx + w / 2.0) as i32, (collar_y + row as f32 + 1.0) as i32,
                         [10, 26, 48, 235]);
        }
        draw_line(dst, (cx - top_w / 2.0, collar_y), (cx + top_w / 2.0, collar_y), [64, 200, 255, 255], 3);
        draw_line(dst, (cx - bot_w / 2.0, collar_y + collar_h), (cx + bot_w / 2.0, collar_y + collar_h), [64, 200, 255, 255], 3);
        draw_line(dst, (cx - top_w / 2.0, collar_y), (cx - bot_w / 2.0, collar_y + collar_h), [64, 200, 255, 255], 3);
        draw_line(dst, (cx + top_w / 2.0, collar_y), (cx + bot_w / 2.0, collar_y + collar_h), [64, 200, 255, 255], 3);
        let panel_w = dw * 0.20;
        fill_rounded_rect(dst, (cx - panel_w / 2.0, collar_y + collar_h * 0.16, panel_w, collar_h * 0.68),
                          collar_h * 0.10, [8, 18, 36, 255]);
        draw_line(dst, (cx - panel_w / 2.0, collar_y + collar_h * 0.16),
                  (cx + panel_w / 2.0, collar_y + collar_h * 0.16), [255, 150, 60, 255], 2);
        draw_line(dst, (cx - panel_w / 2.0, collar_y + collar_h * 0.84),
                  (cx + panel_w / 2.0, collar_y + collar_h * 0.84), [255, 150, 60, 255], 2);
        draw_line(dst, (cx - panel_w / 2.0, collar_y + collar_h * 0.16),
                  (cx - panel_w / 2.0, collar_y + collar_h * 0.84), [255, 150, 60, 255], 2);
        draw_line(dst, (cx + panel_w / 2.0, collar_y + collar_h * 0.16),
                  (cx + panel_w / 2.0, collar_y + collar_h * 0.84), [255, 150, 60, 255], 2);
        // Slanted divider lines on the collar wings, like the example.
        for sgn in [-1.0f32, 1.0] {
            draw_line(dst, (cx + sgn * dw * 0.16, collar_y + collar_h * 0.08),
                      (cx + sgn * dw * 0.20, collar_y + collar_h * 0.92), [255, 150, 60, 170], 2);
            draw_line(dst, (cx + sgn * dw * 0.26, collar_y + collar_h * 0.08),
                      (cx + sgn * dw * 0.30, collar_y + collar_h * 0.92), [64, 160, 255, 140], 2);
        }
        for i in -1..=1 {
            let r = if i == 0 { dw * 0.016 } else { dw * 0.012 };
            fill_ellipse(dst, cx + i as f32 * dw * 0.042, collar_y + collar_h * 0.52,
                         r, r, [255, 140, 40, 255]);
        }
    }
    // ---- gift goal bar (real coins only), centred like the reference ----
    if hud.gift_goal_target > 0 {
        // Reference: label baseline ~11.5% height, bar x 11.5%..78.5%,
        // centred over the head column (centre ~45%), not glued to
        // the very top of the frame.
        let bw = dw * 0.67;
        let bx = dx + dw * 0.115;
        let by = dy + dh * 0.082;
        let label = format!("Gift goal {}/{}", hud.gift_goal_current, hud.gift_goal_target);
        draw_text_center_px(dst, &label, dx + dw * 0.45, by + dh * 0.017, (dh * 0.0165).clamp(11.0, 22.0), [226, 232, 240], opacity);
        let bar_y = by + dh * 0.024;
        let bar_h = dh * 0.019;
        fill_rounded_rect(dst, (bx, bar_y, bw, bar_h), bar_h * 0.18, [235, 242, 245, 255]);
        let frac = (hud.gift_goal_current as f32 / hud.gift_goal_target as f32).clamp(0.0, 1.0);
        if frac > 0.0 {
            fill_rounded_rect(dst, (bx, bar_y, (bw * frac).max(bar_h), bar_h), bar_h * 0.18, [64, 220, 230, 255]);
            // Diagonal stripes on the filled part, like the example.
            let fill_w = (bw * frac).max(bar_h);
            let mut sx = bx;
            while sx < bx + fill_w - bar_h * 0.7 {
                draw_line(dst, (sx, bar_y + bar_h - 2.0), (sx + bar_h * 0.7, bar_y + 2.0), [180, 245, 250, 160], 3);
                sx += bar_h * 0.85;
            }
        }
        let pct = format!("{}%", (frac * 100.0).round() as i32);
        draw_text_center_px(dst, &pct, dx + dw * 0.45, bar_y + bar_h * 0.80, bar_h * 0.72, [20, 60, 70], opacity);
    }
    // ---- gift menu (right panel): every row is a real effect ----
    // Shown whenever the stage is up (offline preview included) so
    // the composition matches the reference; effects fire on real
    // gifts once LIVE.
    if hud.enabled {
        // Line breaks exactly like the example menu.
        let rows: [(&str, &str, &str); 5] = [
            ("rose", "NEON PINK & PULSE", ""),
            ("heart", "CYBER BLUE +", "KACAMATA & HEADSET"),
            ("donut", "SOLAR FLARE + JOGET", ""),
            ("plasma", "VOID PLASMA +", "PETIR"),
            ("crown", "MAHKOTA 3D +", "SEMUA!"),
        ];
        // Reference menu column: icons x ~65.5%, text right edge
        // ~97.5%, row centres 36.5%..59% of height, generous spacing.
        let panel_w = dw * 0.32;
        let row_h = dh * 0.054;
        let panel_y = dy + dh * 0.340;
        let px = (dh * 0.0146).clamp(10.0, 19.0);
        for (i, (kind, line1, line2)) in rows.iter().enumerate() {
            let row_y = panel_y + i as f32 * row_h;
            let cy = row_y + row_h / 2.0;
            let active = effect == *kind;
            // Active row: orange text only, no highlight box
            // (rows float like the example).
            let ix = dx + dw * 0.685;
            match *kind {
                "rose" => draw_rose(dst, ix, cy - dh * 0.004, dw * 0.024),
                "heart" => draw_heart_icon(dst, ix, cy, dw * 0.024),
                "donut" => draw_donut(dst, ix, cy, dw * 0.025),
                "plasma" => draw_bolt_icon(dst, ix, cy, dw * 0.024),
                _ => draw_crown_icon(dst, ix, cy, dw * 0.024),
            }
            // Right-aligned to the stage edge like the example menu.
            // Each line right-aligned on its own; single-line rows
            // sit centred on the icon, two-line rows straddle it.
            let col = if active { [255, 214, 130] } else { [238, 241, 246] };
            let mut px1 = px;
            while text_width_px(px1, line1) > panel_w - dw * 0.045 && px1 > 8.0 { px1 -= 0.5; }
            let mut px2 = px;
            while text_width_px(px2, line2) > panel_w - dw * 0.045 && px2 > 8.0 { px2 -= 0.5; }
            let right = dx + dw * 0.955;
            if line2.is_empty() {
                let tx = right - text_width_px(px1, line1);
                draw_text_px(dst, line1, tx + 1.0, cy + px1 * 0.36, px1, [0, 0, 0], opacity * 0.65);
                draw_text_px(dst, line1, tx, cy + px1 * 0.36, px1, col, opacity);
            } else {
                let tx = right - text_width_px(px1, line1);
                draw_text_px(dst, line1, tx + 1.0, cy - px * 0.18, px1, [0, 0, 0], opacity * 0.65);
                draw_text_px(dst, line1, tx, cy - px * 0.18, px1, col, opacity);
                let tx2 = right - text_width_px(px2, line2);
                draw_text_px(dst, line2, tx2 + 1.0, cy + px * 1.02, px2, [0, 0, 0], opacity * 0.65);
                draw_text_px(dst, line2, tx2, cy + px * 1.02, px2, col, opacity);
            }
        }
    }
    // ---- host name + speaking waveform under the head ----
    {
        // Reference: collar bottom ~61.7%, title baseline ~69%,
        // SPEAKING ~72.5%, waveform ~75%, narration strip ~78-84%.
        let title_px = (dh * 0.043).clamp(22.0, 56.0);
        let ty = dy + dh * 0.715;
        draw_text_center_px(dst, &hud.name.to_uppercase(), dx + dw / 2.0, ty, title_px, [245, 247, 250], opacity);
        let speaking = hud.speaking();
        let wy = ty + dh * 0.035;
        // Status label follows the bot, exactly like the example:
        // SPEAKING (orange) while talking, LISTENING (calm cyan)
        // while waiting for comments. Rules + waveform follow.
        let label = if speaking { "S P E A K I N G" } else { "L I S T E N I N G" };
        let accent: [u8; 3] = if speaking { [255, 140, 60] } else { [94, 200, 220] };
        let label_col: [u8; 3] = if speaking { [255, 150, 70] } else { [140, 220, 235] };
        let label_px = (dh * 0.0140).clamp(10.0, 18.0);
        let lw = text_width_px(label_px, label);
        let rule_y = wy - label_px * 0.32;
        draw_line(dst, (dx + dw * 0.17, rule_y), (dx + dw / 2.0 - lw / 2.0 - dw * 0.025, rule_y), [accent[0], accent[1], accent[2], 200], 2);
        draw_line(dst, (dx + dw / 2.0 + lw / 2.0 + dw * 0.025, rule_y), (dx + dw * 0.83, rule_y), [accent[0], accent[1], accent[2], 200], 2);
        draw_text_center_px(dst, label, dx + dw / 2.0, wy, label_px, label_col, opacity);
        // Waveform like the example: thick filled bars, tall in the
        // middle, tapering at the edges, wide (~74% of frame).
        let lvl = if speaking { hud.level().max(0.45) } else { 0.08 };
        let bars = 56;
        let wave_w = dw * 0.74;
        let wave_y = wy + dh * 0.026;
        let speed = if speaking { 85.0 } else { 420.0 };
        let bar_w = wave_w / bars as f32;
        for i in 0..bars {
            let x = dx + (dw - wave_w) / 2.0 + i as f32 * bar_w;
            let env = (1.0 - ((i as f32 / bars as f32) - 0.5).abs() * 1.7).max(0.0).powf(1.4);
            let h = dh * 0.003 + lvl * env * dh * 0.052
                * (0.30 + 0.70 * ((i as f32 * 1.63 + t_ms / speed).sin().abs()));
            let a = if speaking { 255 } else { 130 };
            fill_rect_px(dst, (x + bar_w * 0.18) as i32, (wave_y - h / 2.0) as i32,
                         (x + bar_w * 0.82) as i32, (wave_y + h / 2.0) as i32,
                         [accent[0], accent[1], accent[2], a]);
        }
    }
    // ---- narration box: comment read aloud, then the answer ----
    let speaking = hud.speaking();
    let progress = hud.speak_progress();
    let reading = speaking && !hud.read_text.is_empty() && progress < hud.read_frac;
    let (box_label, box_text, box_avatar) = if reading {
        (hud.question_user.clone(), hud.read_text.clone(), hud.question_avatar.clone())
    } else if speaking || progress < 1.0 {
        (hud.name.clone(), hud.caption.clone(), String::new())
    } else {
        // Idle: NO narration strip (Ximena 00:36, circled the idle
        // text). Like the example, the strip exists only while a
        // viewer comment is read aloud / the answer is spoken.
        (String::new(), String::new(), String::new())
    };
    if !box_text.is_empty() {
        // Reference strip sits at ~78%..84% of height (above the
        // TikTok comment area), full width, centred small text with
        // orange accent lines — not glued to the very bottom with a
        // big empty gap above it.
        let bw = dw;
        let bx = dx;
        let text_px = (dh * 0.0168).clamp(12.0, 22.0);
        let display = if reading && !box_label.is_empty() {
            format!("{box_label}: {box_text}")
        } else {
            box_text.clone()
        };
        let inset = if reading { dh * 0.055 } else { bw * 0.04 };
        let lines = wrap_px(&display, text_px, bw - inset * 2.0, 2);
        let bh = dh * 0.058;
        let by = dy + dh * 0.812;
        fill_rect_px(dst, bx as i32, by as i32, (bx + bw) as i32, (by + bh) as i32,
                     [7, 9, 14, 238]);
        draw_line(dst, (bx, by), (bx + bw, by), [255, 140, 60, 255], 2);
        draw_line(dst, (bx, by + bh), (bx + bw, by + bh), [255, 140, 60, 255], 2);
        if reading {
            // Viewer's real profile photo (initial only as fallback).
            draw_avatar_photo(dst, bx + dh * 0.028, by + bh / 2.0, bh * 0.30, &box_label, &box_avatar, opacity);
        }
        let cx = bx + inset + (bw - inset * 2.0) / 2.0;
        let first_y = by + bh / 2.0 - (lines.len() as f32 - 1.0) * text_px * 0.62 + text_px * 0.36;
        for (i, line) in lines.iter().enumerate() {
            draw_text_center_px(dst, line, cx, first_y + i as f32 * text_px * 1.24, text_px, [246, 248, 251], opacity);
        }
    }
    // No watermark/badge on the streamed stage.
}

/// AI Co-host display dispatch: full-screen wireframe head host
/// (default) or the small corner ring overlay.
fn draw_cohost(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32), frame: Option<&Frame>) {
    // 1.0.52: one hud() snapshot per compose (it clones ~20
    // strings); previously dispatch + head/ring each cloned one.
    let hud = crate::cohost::hud();
    if hud.style == "ring" {
        draw_cohost_ring(dst, src, rect, &hud);
    } else {
        draw_cohost_head(dst, src, rect, frame, &hud);
    }
}

/// AI Co-host HUD (ring style): code-drawn flat hologram ring face,
/// mouth/level follows speech, caption + viewer, honest AI badge,
/// gift burst.
fn draw_cohost_ring(
    dst: &mut Frame,
    src: &Source,
    rect: (f32, f32, f32, f32),
    hud: &crate::cohost::HudState,
) {
    let (dx, dy, dw, dh) = rect;
    if dw < 40.0 || dh < 40.0 { return; }
    let put = |dst: &mut Frame, x: i32, y: i32, c: [u8; 4]| {
        if x >= 0 && y >= 0 && x < dst.width as i32 && y < dst.height as i32 {
            let di = ((y as u32 * dst.width + x as u32) * 4) as usize;
            let a = c[3] as u32;
            for i in 0..3 {
                dst.rgba[di + i] = ((c[i] as u32 * a + dst.rgba[di + i] as u32 * (255 - a)) / 255) as u8;
            }
            dst.rgba[di + 3] = 255;
        }
    };
    // panel
    for yy in dy as i32..(dy + dh) as i32 {
        for xx in dx as i32..(dx + dw) as i32 {
            put(dst, xx, yy, [6, 18, 28, 205]);
        }
    }
    let cx = dx + dw / 2.0;
    // Gentle idle bob so the face feels alive, never frozen/sad.
    let t_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f32)
        .unwrap_or(0.0);
    let bob = (t_ms / 900.0).sin() * (dh * 0.008).clamp(1.0, 5.0);
    let cy = dy + dh * 0.36 + bob;
    let r = dw.min(dh) * 0.26;
    let level = hud.level();
    let speaking = level > 0.02;
    // Blink briefly every ~4 s while idle.
    let blinking = !speaking && (t_ms % 4200.0) < 140.0;
    let gift = hud.gift_active();
    // rings (gift = gold burst ring)
    for ring in 0..3 {
        let rr = r * (1.0 + ring as f32 * 0.16) + if gift { 6.0 } else { 0.0 };
        let col = if gift && ring == 1 { [255, 196, 64, 255] } else { [64, 200, 235, 220 - ring * 55] };
        let steps = 90;
        for i in 0..steps {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            for t in 0..2 {
                put(dst, (cx + (rr + t as f32) * a.cos()) as i32, (cy + (rr + t as f32) * a.sin() * 0.92) as i32, col);
            }
        }
    }
    // eyes: round friendly dots (not flat dashes), blink while idle
    for sgn in [-1.0f32, 1.0] {
        let ex = cx + sgn * r * 0.38;
        let ey = cy - r * 0.18;
        let er = (r * 0.075).clamp(2.0, 7.0);
        if blinking {
            for xx in (-er as i32)..=(er as i32) {
                put(dst, (ex + xx as f32) as i32, ey as i32, [140, 230, 255, 255]);
                put(dst, (ex + xx as f32) as i32, ey as i32 + 1, [140, 230, 255, 255]);
            }
        } else {
            for yy in (-er as i32)..=(er as i32) {
                for xx in (-er as i32)..=(er as i32) {
                    if (xx * xx + yy * yy) as f32 <= er * er {
                        put(dst, (ex + xx as f32) as i32, (ey + yy as f32) as i32, [140, 230, 255, 255]);
                    }
                }
            }
        }
    }
    // mouth: friendly smile arc while idle; open ellipse that follows
    // speech level while talking.
    if speaking {
        let mw = r * 0.30;
        let mh = (2.0 + level * r * 0.22).clamp(2.0, r * 0.30);
        let my = cy + r * 0.36;
        for yy in (-mh as i32)..=(mh as i32) {
            for xx in (-mw as i32)..=(mw as i32) {
                let q = (xx as f32 / mw).powi(2) + (yy as f32 / mh).powi(2);
                if q <= 1.0 {
                    put(dst, (cx + xx as f32) as i32, (my + yy as f32) as i32, [64, 200, 235, 255]);
                }
            }
        }
    } else {
        // Smile: lower arc, corners lifted.
        let mw = r * 0.34;
        let my = cy + r * 0.26;
        let steps = 48;
        for i in 0..=steps {
            let a = std::f32::consts::PI * (0.15 + 0.70 * i as f32 / steps as f32);
            let px = cx + mw * a.cos();
            let py = my + r * 0.20 * a.sin();
            for t in 0..3 {
                put(dst, px as i32, py as i32 + t, [64, 200, 235, 255]);
            }
        }
    }
    // name + AI badge + caption
    let name = if hud.name.is_empty() { "Adi AI".to_string() } else { hud.name.clone() };
    let mut title = Source::new(0, SourceKind::Text, 0);
    title.text = name.clone();
    title.font_size = (dh * 0.09).clamp(14.0, 30.0);
    title.text_color = [140, 230, 255];
    title.opacity = src.opacity;
    draw_text(dst, &title, (dx, dy + dh * 0.64, dw, dh * 0.12), dst.height as f32);
    if !hud.caption.is_empty() {
        let mut cap = Source::new(0, SourceKind::Text, 0);
        let full = if hud.viewer.is_empty() {
            hud.caption.clone()
        } else {
            format!("@{}: {}", hud.viewer, hud.caption)
        };
        // Wrap to short lines so caption stays inside the HUD.
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in full.split_whitespace() {
            if cur.chars().count() + word.chars().count() > 26 && !cur.is_empty() {
                lines.push(cur);
                cur = String::new();
                if lines.len() >= 3 { break; }
            }
            if !cur.is_empty() { cur.push(' '); }
            cur.push_str(word);
        }
        if lines.len() < 3 && !cur.is_empty() { lines.push(cur); }
        cap.text = lines.join("\n");
        cap.font_size = (dh * 0.062).clamp(11.0, 18.0);
        cap.text_color = [235, 245, 250];
        cap.opacity = src.opacity;
        draw_text(dst, &cap, (dx + dw * 0.05, dy + dh * 0.76, dw * 0.9, dh * 0.22), dst.height as f32);
    }
}

/// Current slideshow image: PNG/JPEG files in a folder, sorted by name,
/// advancing every 5 seconds. None when the folder has no images.
pub fn slideshow_current(folder: &str) -> Option<String> {
    slideshow_current_next(folder).map(|(cur, _)| cur)
}

/// Current + next slideshow image (next is prefetched through
/// ImageCache by the renderer).
fn slideshow_current_next(folder: &str) -> Option<(String, Option<String>)> {
    if folder.is_empty() {
        return None;
    }
    // 1.0.56: folder listing (read_dir+sort) runs on a side
    // thread, never on the compose thread. Render calls this
    // at preview+output fps; a slow disk / network folder used
    // to hitch the frame every cache expiry. Stale listing is
    // served while a refresh is in flight; the very first call
    // returns None until the first listing lands.
    use std::sync::Mutex;
    struct Listing {
        folder: String,
        at: std::time::Instant,
        files: Vec<String>,
        refreshing: bool,
    }
    static CACHE: std::sync::OnceLock<Mutex<Option<Listing>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let (files, spawn_refresh) = {
        let mut guard = cache.lock().unwrap();
        match &mut *guard {
            Some(l) if l.folder == folder => {
                let stale = l.at.elapsed() >= std::time::Duration::from_secs(5);
                let spawn = stale && !l.refreshing;
                if spawn {
                    l.refreshing = true;
                }
                (l.files.clone(), spawn)
            }
            _ => {
                *guard = Some(Listing {
                    folder: folder.to_owned(),
                    at: std::time::Instant::now()
                        - std::time::Duration::from_secs(60),
                    files: Vec::new(),
                    refreshing: true,
                });
                (Vec::new(), true)
            }
        }
    };
    if spawn_refresh {
        let owned = folder.to_owned();
        let spawned = std::thread::Builder::new()
            .name("adistudio-slideshow-list".into())
            .spawn(move || {
                let mut files: Vec<String> = std::fs::read_dir(&owned)
                    .map(|rd| {
                        rd.filter_map(|e| e.ok())
                            .map(|e| e.path())
                            .filter(|p| {
                                p.extension()
                                    .and_then(|x| x.to_str())
                                    .map(|x| {
                                        matches!(
                                            x.to_ascii_lowercase().as_str(),
                                            "png" | "jpg" | "jpeg"
                                        )
                                    })
                                    .unwrap_or(false)
                            })
                            .map(|p| p.display().to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                files.sort();
                if let Some(cache) = CACHE.get() {
                    let mut guard = cache.lock().unwrap();
                    if let Some(l) = &mut *guard {
                        if l.folder == owned {
                            l.files = files;
                            l.at = std::time::Instant::now();
                            l.refreshing = false;
                        }
                    }
                }
            });
        if spawned.is_err() {
            if let Some(l) = &mut *cache.lock().unwrap() {
                l.refreshing = false;
                l.at = std::time::Instant::now();
            }
        }
    }
    if files.is_empty() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let idx = ((secs / 5) as usize) % files.len();
    let next = if files.len() > 1 {
        Some(files[(idx + 1) % files.len()].clone())
    } else {
        None
    };
    Some((files[idx].clone(), next))
}

/// Cross-fade two frames (transition). t in 0..1.
#[allow(dead_code)] // kept API; engine uses the _into scratch variant
pub fn blend(a: &Frame, b: &Frame, t: f32) -> Frame {
    let mut out = Frame::default();
    blend_into(a, b, t, &mut out);
    out
}

/// 1.0.52 scratch-buffer blend: identical math, reused allocation.
pub fn blend_into(a: &Frame, b: &Frame, t: f32, out: &mut Frame) {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    let t = t.clamp(0.0, 1.0);
    out.resize_to(a.width, a.height);
    // Integer weights (256 steps) instead of float per byte; the
    // result differs from the float version by at most 1 LSB,
    // invisible mid-transition and only while transitioning.
    let wb = (t * 256.0).round() as u32;
    let wa = 256 - wb;
    for ((o, &av), &bv) in out.rgba.iter_mut().zip(&a.rgba).zip(&b.rgba) {
        *o = ((av as u32 * wa + bv as u32 * wb + 128) >> 8) as u8;
    }
}

/// Scene transition frame. t in 0..1: 0 = old scene, 1 = new scene.
#[allow(dead_code)] // kept API; engine uses the _into scratch variant
pub fn transition_frame(kind: crate::model::TransitionKind, a: &Frame, b: &Frame, t: f32) -> Frame {
    let mut out = Frame::default();
    transition_frame_into(kind, a, b, t, &mut out);
    out
}

/// Scratch-buffer transition (engine hot path). Cut copies b;
/// FadeToColor blends against a constant instead of allocating a
/// full black frame; Swipe/Slide copy whole row spans.
pub fn transition_frame_into(
    kind: crate::model::TransitionKind,
    a: &Frame,
    b: &Frame,
    t: f32,
    out: &mut Frame,
) {
    use crate::model::TransitionKind as K;
    let t = t.clamp(0.0, 1.0);
    out.resize_to(a.width, a.height);
    match kind {
        K::Cut => out.rgba.copy_from_slice(&b.rgba),
        K::Fade => blend_into(a, b, t, out),
        K::FadeToColor => {
            // Same curve as blending a<->black<->b, no black frame.
            let (src, k) = if t < 0.5 { (a, 1.0 - t * 2.0) } else { (b, (t - 0.5) * 2.0) };
            let w = (k * 256.0).round() as u32;
            for (o, &sv) in out.rgba.iter_mut().zip(&src.rgba) {
                *o = ((sv as u32 * w + 128) >> 8) as u8;
            }
            // Alpha channel: black frame alpha was 255 and both
            // scenes are opaque, so alpha stays 255.
            for px in out.rgba.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        K::Swipe => {
            out.rgba.copy_from_slice(&a.rgba);
            let cut = ((a.width as f32 * t) as usize).min(a.width as usize);
            let stride = a.width as usize * 4;
            for y in 0..a.height as usize {
                let row = y * stride;
                out.rgba[row..row + cut * 4].copy_from_slice(&b.rgba[row..row + cut * 4]);
            }
        }
        K::Slide => {
            // New scene slides in from the right over the old one.
            out.rgba.copy_from_slice(&a.rgba);
            let shift = ((1.0 - t) * a.width as f32) as i64;
            let stride = a.width as usize * 4;
            if shift < a.width as i64 {
                let dst_x = shift.max(0) as usize;
                let src_x = (-shift).max(0) as usize;
                let span = (a.width as usize - dst_x).min(a.width as usize - src_x);
                for y in 0..a.height as usize {
                    let row = y * stride;
                    out.rgba[row + dst_x * 4..row + (dst_x + span) * 4]
                        .copy_from_slice(&b.rgba[row + src_x * 4..row + (src_x + span) * 4]);
                }
            }
        }
    }
}

/// 1.0.52: how many threads a colour conversion may use. The
/// target laptop is 2 cores / 4 threads already running the
/// browser stage, UI, audio and encoder; spawning 3 extra
/// conversion threads every frame oversubscribes it and turns
/// into frame-time spikes. Cap at 2 there, scale up only on
/// genuinely wider machines. Pure, unit-tested.
pub(crate) fn conversion_threads(available: usize, pixels: usize, row_pairs: usize) -> usize {
    if pixels < 540 * 960 || row_pairs < 64 {
        return 1;
    }
    match available {
        0 | 1 => 1,
        2..=4 => 2,
        5..=7 => 3,
        _ => 4,
    }
}

fn conversion_threads_now(w: usize, h: usize) -> usize {
    conversion_threads(
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        w * h,
        h / 2,
    )
}

/// RGBA -> YUV420 planar (BT.601 limited range), for H.264 encoders.
pub fn rgba_to_yuv420(frame: &Frame) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (mut y, mut u, mut v) = (Vec::new(), Vec::new(), Vec::new());
    rgba_to_yuv420_into(frame, &mut y, &mut u, &mut v);
    (y, u, v)
}

/// Integer BT.601 limited-range conversion into reused buffers.
/// 1.0.38: the old float-per-pixel version + 3 fresh allocations
/// per frame was a measurable slice of the encode path on a
/// low-spec laptop (encode+YUV measured ~11 ms/frame at
/// 720x1280 on the server; her laptop is slower).
pub fn rgba_to_yuv420_into(frame: &Frame, y: &mut Vec<u8>, u: &mut Vec<u8>, v: &mut Vec<u8>) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    y.resize(w * h, 0);
    u.resize((w / 2) * (h / 2), 0);
    v.resize((w / 2) * (h / 2), 0);
    // 1.0.39: split row-pair bands across cores. YUV was ~2.9 ms
    // of the ~6-8 ms encode path at 720x1280 single-threaded;
    // bands are independent (thread cap: conversion_threads).
    let pairs = h / 2;
    let threads = conversion_threads_now(w, h);
    if threads <= 1 {
        yuv420_band(&frame.rgba, y, u, v, w);
        return;
    }
    let band = pairs.div_ceil(threads);
    // Band iterators zipped directly: no Vec collects per frame.
    std::thread::scope(|scope| {
        for (((px, yb), ub), vb) in frame
            .rgba
            .chunks(band * 2 * w * 4)
            .zip(y.chunks_mut(band * 2 * w))
            .zip(u.chunks_mut(band * (w / 2)))
            .zip(v.chunks_mut(band * (w / 2)))
        {
            scope.spawn(move || yuv420_band(px, yb, ub, vb, w));
        }
    });
}

fn yuv420_band(px: &[u8], y: &mut [u8], u: &mut [u8], v: &mut [u8], w: usize) {
    // Single pass over row pairs: Y for both rows + one chroma
    // sample per 2x2 block, chunk iterators (no bounds checks).
    let row_bytes = w * 4;
    for (pair, rows) in px.chunks_exact(row_bytes * 2).enumerate() {
        let (top, bot) = rows.split_at(row_bytes);
        let y_base = pair * 2 * w;
        let c_base = pair * (w / 2);
        for (col, (t, b)) in top
            .chunks_exact(8)
            .zip(bot.chunks_exact(8))
            .enumerate()
        {
            let (r0, g0, b0) = (t[0] as i32, t[1] as i32, t[2] as i32);
            let (r1, g1, b1) = (t[4] as i32, t[5] as i32, t[6] as i32);
            let (r2, g2, b2) = (b[0] as i32, b[1] as i32, b[2] as i32);
            let (r3, g3, b3) = (b[4] as i32, b[5] as i32, b[6] as i32);
            y[y_base + col * 2] =
                (16 + ((66 * r0 + 129 * g0 + 25 * b0 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + col * 2 + 1] =
                (16 + ((66 * r1 + 129 * g1 + 25 * b1 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + w + col * 2] =
                (16 + ((66 * r2 + 129 * g2 + 25 * b2 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + w + col * 2 + 1] =
                (16 + ((66 * r3 + 129 * g3 + 25 * b3 + 128) >> 8)).clamp(16, 235) as u8;
            let r = r0 + r1 + r2 + r3;
            let g = g0 + g1 + g2 + g3;
            let b = b0 + b1 + b2 + b3;
            u[c_base + col] =
                (128 + ((-38 * r - 74 * g + 112 * b + 512) >> 10)).clamp(16, 240) as u8;
            v[c_base + col] =
                (128 + ((112 * r - 94 * g - 18 * b + 512) >> 10)).clamp(16, 240) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beauty_only_filter_changes_pixel() {
        // Regression: beauty sliders alone were skipped by early-return.
        let mut src = crate::model::Source::new(1, SourceKind::Camera, 1);
        src.beauty_brighten = 1.0;
        let mut px = [0.5, 0.5, 0.5, 1.0];
        apply_filters(&mut px, &src, None);
        assert!(px[0] > 0.6, "beauty brighten had no effect: {px:?}");
    }
    use crate::model::{Profile, SourceKind};

    #[test]
    fn renders_color_and_text() {
        let p = Profile::default();
        let mut cache = ImageCache::new();
        let f = render_scene(&p.scenes[0], 640, 360, &HashMap::new(), &mut cache, 30);
        assert_eq!(f.rgba.len(), 640 * 360 * 4);
        // background color source covers canvas
        assert_eq!(&f.rgba[0..3], &[11, 14, 20]);
    }

    #[test]
    fn renders_at_output_preset_sizes() {
        use crate::model::{Orientation, OutputPreset};
        let p = Profile::default();
        let mut cache = ImageCache::new();
        for (preset, orient, want) in [
            (OutputPreset::P720_30, Orientation::Landscape, (1280, 720)),
            (OutputPreset::P720_30, Orientation::Portrait, (720, 1280)),
            (OutputPreset::P1080_60, Orientation::Landscape, (1920, 1080)),
            (OutputPreset::P1080_60, Orientation::Portrait, (1080, 1920)),
        ] {
            let f = render_scene_output(
                &p.scenes[0],
                &p.scenes,
                preset,
                orient,
                &HashMap::new(),
                &mut cache,
                30,
            );
            assert_eq!((f.width, f.height), want, "{preset:?} {orient:?}");
            assert_eq!(f.rgba.len(), (want.0 * want.1 * 4) as usize);
            assert_eq!(&f.rgba[0..3], &[11, 14, 20], "background at {want:?}");
        }
    }

    #[test]
    fn cohost_head_no_frame_waits_without_fallback_head() {
        crate::cohost::set_hud(crate::cohost::HudState {
            enabled: true,
            name: "Adi AI".into(),
            caption: "Halo Rina host lagi jalanin LIVE-nya".into(),
            viewer: "Rina".into(),
            question_user: "Rina".into(),
            question_text: "halo bang, lagi main apa?".into(),
            color: "orange".into(),
            style: "head".into(),
            speaking_until: Some(
                std::time::Instant::now() + std::time::Duration::from_secs(5),
            ),
            speak_started: Some(std::time::Instant::now()),
            speak_dur: std::time::Duration::from_secs(5),
            reader_live: true,
            ..Default::default()
        });
        let mut scene = crate::model::Scene {
            name: "host".into(),
            sources: vec![],
        };
        let mut src = crate::model::Source::new(1, SourceKind::AiCohost, 1);
        src.x = 0.0;
        src.y = 0.0;
        src.w = 1.0;
        src.h = 1.0;
        scene.sources.push(src);
        let mut cache = ImageCache::new();
        let f = render_scene(&scene, 720, 1280, &HashMap::new(), &mut cache, 6);
        // No browser frame = waiting stage, NEVER a fallback head:
        // dark corners, waiting/title text present, and no big
        // orange mesh blob in the middle.
        assert!(f.rgba[0] < 20 && f.rgba[1] < 20 && f.rgba[2] < 20);
        let mut orange = 0usize;
        let mut bright = 0usize;
        for px in f.rgba.chunks_exact(4) {
            if px[0] > 150 && px[1] > 50 && px[1] < 190 && px[2] < 140 {
                orange += 1;
            }
            if px[0] > 200 && px[1] > 200 && px[2] > 200 {
                bright += 1;
            }
        }
        assert!(orange < 20_000, "fallback head pixels must be gone: {orange}");
        assert!(bright > 500, "waiting/title text pixels: {bright}");
    }

    #[test]
    fn yuv420_sizes_and_range() {
        let f = Frame::solid(64, 48, [255, 0, 0, 255]);
        let (y, u, v) = rgba_to_yuv420(&f);
        assert_eq!(y.len(), 64 * 48);
        assert_eq!(u.len(), 32 * 24);
        assert_eq!(v.len(), 32 * 24);
        assert!(y.iter().all(|&p| (16..=235).contains(&p)));
    }

    #[test]
    fn blend_endpoints() {
        let a = Frame::solid(4, 4, [0, 0, 0, 255]);
        let b = Frame::solid(4, 4, [200, 100, 50, 255]);
        assert_eq!(blend(&a, &b, 0.0).rgba[0], 0);
        assert_eq!(blend(&a, &b, 1.0).rgba[0], 200);
        assert_eq!(blend(&a, &b, 0.5).rgba[0], 100);
    }

    #[test]
    fn capture_source_blits_frame() {
        let mut p = Profile::default();
        p.scenes[0]
            .sources
            .retain(|s| s.kind == SourceKind::DisplayCapture);
        let id = p.scenes[0].sources[0].id;
        let mut frames = HashMap::new();
        frames.insert(id, Arc::new(Frame::solid(32, 32, [0, 200, 0, 255])));
        let mut cache = ImageCache::new();
        let f = render_scene(&p.scenes[0], 320, 240, &frames, &mut cache, 30);
        let center = ((120 * 320 + 160) * 4) as usize;
        assert_eq!(f.rgba[center + 1], 200);
    }

    #[test]
    fn chroma_key_and_lut_pixels() {
        let mut p = Profile::default();
        let mut src = p.new_source(SourceKind::Camera);
        src.chroma_enabled = true;
        src.chroma_color = [0, 255, 0];
        src.chroma_similarity = 0.2;
        src.chroma_smoothness = 0.1;
        assert_eq!(chroma_alpha([0.0, 1.0, 0.0], &src), 0.0);
        assert_eq!(chroma_alpha([1.0, 0.0, 0.0], &src), 1.0);
        // green frame over red background keys out completely
        let mut scene = crate::model::Scene {
            name: "t".into(),
            sources: vec![],
        };
        let mut bg = p.new_source(SourceKind::Color);
        bg.color = [200, 0, 0];
        scene.sources.push(bg);
        src.x = 0.0;
        src.y = 0.0;
        src.w = 1.0;
        src.h = 1.0;
        let id = src.id;
        scene.sources.push(src);
        let mut frames = HashMap::new();
        frames.insert(id, Arc::new(Frame::solid(16, 16, [0, 255, 0, 255])));
        let mut cache = ImageCache::new();
        let f = render_scene(&scene, 64, 64, &frames, &mut cache, 30);
        assert_eq!(
            &f.rgba[0..3],
            &[200, 0, 0],
            "chroma green must reveal background"
        );
        // identity LUT size 2 + invert-ish LUT
        let lut =
            Lut::parse("LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n")
                .unwrap();
        let out = lut.sample([0.25, 0.5, 0.75]);
        assert!(
            (out[0] - 0.25).abs() < 0.01
                && (out[1] - 0.5).abs() < 0.01
                && (out[2] - 0.75).abs() < 0.01,
            "{out:?}"
        );
    }

    #[test]
    fn group_and_nested_scene_render() {
        let mut p = Profile::default();
        let mut inner = crate::model::Scene {
            name: "Inner".into(),
            sources: vec![],
        };
        let mut c = p.new_source(SourceKind::Color);
        c.color = [0, 0, 220];
        inner.sources.push(c);
        let mut main = crate::model::Scene {
            name: "Main".into(),
            sources: vec![],
        };
        let mut bg = p.new_source(SourceKind::Color);
        bg.color = [10, 10, 10];
        main.sources.push(bg);
        // group with a red child covering left half of group
        let mut group = p.new_source(SourceKind::Group);
        group.x = 0.0;
        group.y = 0.0;
        group.w = 0.5;
        group.h = 1.0;
        let mut child = p.new_source(SourceKind::Color);
        child.color = [220, 0, 0];
        group.children.push(child);
        main.sources.push(group);
        // nested scene on right half
        let mut nested = p.new_source(SourceKind::NestedScene);
        nested.scene_ref = "Inner".into();
        nested.x = 0.5;
        nested.y = 0.0;
        nested.w = 0.5;
        nested.h = 1.0;
        main.sources.push(nested);
        let scenes = vec![main.clone(), inner];
        let mut cache = ImageCache::new();
        let f = render_scene_in(&main, &scenes, 100, 100, &HashMap::new(), &mut cache, 30);
        let left = ((50 * 100 + 25) * 4) as usize;
        let right = ((50 * 100 + 75) * 4) as usize;
        assert_eq!(&f.rgba[left..left + 3], &[220, 0, 0], "group child");
        assert_eq!(&f.rgba[right..right + 3], &[0, 0, 220], "nested scene");
    }
}

/// Chatbox rows that actually fit: the profile limit
/// (`Profile::chatbox_message_limit`, UI range 1..=200) is the
/// maximum, but rows also need a readable height (~26 px on a
/// 720p canvas, scaled with canvas height so preview and
/// output agree). Without the fit cap, the default limit of
/// 30 in a typical chatbox rect squeezed rows to ~10 px with
/// overlapping 18 px-minimum text and 30 text draws/frame.
/// Returns (rows, start_index_into_chat); a pinned message
/// occupies one row, and the newest chat is always included
/// (the old fixed-6 code dropped it when a pin was present).
fn chatbox_layout(
    limit: u32,
    rect_h: f32,
    canvas_h: f32,
    pinned: bool,
    chat_len: usize,
) -> (usize, usize) {
    let min_row_h = (canvas_h.max(1.0) * 26.0 / 720.0).max(1.0);
    let fit = ((rect_h / min_row_h).floor() as usize).max(1);
    let rows = (limit.clamp(1, 200) as usize).min(fit).max(1);
    let chat_rows = rows.saturating_sub(pinned as usize);
    let start = chat_len.saturating_sub(chat_rows);
    (rows, start)
}

/// Chatbox overlay source: latest real Live Feed chat with CSS preset.
fn draw_chatbox(
    dst: &mut Frame,
    src: &Source,
    rect: (f32, f32, f32, f32),
    chatbox_message_limit: u32,
) {
    let snap = crate::extras::live_snapshot();
    let (bg, name_c, text_c, accent) = src.css_preset.colors();
    let (dx, dy, dw, dh) = rect;
    let (rows, start) = chatbox_layout(
        chatbox_message_limit,
        dh,
        dst.height as f32,
        snap.pinned.is_some(),
        snap.chat.len(),
    );
    let row_h = dh / rows as f32;
    let mut lines: Vec<(String, String, bool)> = Vec::new();
    if let Some((u, t)) = &snap.pinned {
        lines.push((format!("PIN {u}"), t.clone(), true));
    }
    for (u, t) in snap.chat.iter().skip(start) {
        lines.push((u.clone(), t.clone(), false));
    }
    for (i, (user, text, pinned)) in lines.iter().take(rows).enumerate() {
        let y = dy + i as f32 * row_h;
        let card = Frame::solid(2, 2, bg);
        let mut card_src = crate::model::Source::new(0, SourceKind::Color, 0);
        card_src.opacity = src.opacity;
        blit(dst, &card, (dx, y + 2.0, dw, row_h - 4.0), &card_src);
        let bar = Frame::solid(2, 2, if *pinned { [250, 204, 21, 255] } else { accent });
        blit(dst, &bar, (dx, y + 2.0, 5.0, row_h - 4.0), &card_src);
        let mut ts = crate::model::Source::new(0, SourceKind::Text, 0);
        ts.text = format!("{user}: {text}");
        ts.font_size = (row_h * 0.62).clamp(18.0, 72.0);
        ts.text_color = [text_c[0], text_c[1], text_c[2]];
        let _ = name_c;
        draw_text(
            dst,
            &ts,
            (dx + 12.0, y, dw - 16.0, row_h),
            dst.height as f32,
        );
    }
    if lines.is_empty() {
        let mut ts = crate::model::Source::new(0, SourceKind::Text, 0);
        ts.text = "Chatbox: waiting for LIVE chat".into();
        ts.font_size = 34.0;
        ts.text_color = [148, 163, 184];
        draw_text(dst, &ts, rect, dst.height as f32);
    }
}

/// Counter & Timer source (WINSTRIKE / countdown / stopwatch style).
fn draw_counter(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32)) {
    let snap = crate::extras::live_snapshot();
    let label = if !src.counter_label.is_empty() {
        src.counter_label.clone()
    } else if !snap.counter_label.is_empty() {
        snap.counter_label.clone()
    } else {
        "WINSTRIKE".into()
    };
    let timer = snap
        .timer_started
        .map(|t| {
            let secs = t.elapsed().as_secs();
            format!(
                "{:02}:{:02}:{:02}",
                secs / 3600,
                (secs / 60) % 60,
                secs % 60
            )
        })
        .unwrap_or_else(|| "00:00:00".into());
    let mut ts = crate::model::Source::new(0, SourceKind::Text, 0);
    ts.text = format!("{label} {}\n{timer}", snap.counter_value);
    ts.font_size = src.font_size.max(40.0);
    ts.text_color = src.text_color;
    draw_text(dst, &ts, rect, dst.height as f32);
}

/// RGBA -> NV12 (Y plane + interleaved UV) for Media Foundation
/// hardware encoders.
pub fn rgba_to_nv12(frame: &Frame) -> Vec<u8> {
    let mut out = Vec::new();
    rgba_to_nv12_into(frame, &mut out);
    out
}

/// 1.0.39: NV12 straight into a reused buffer. The old path
/// allocated Y/U/V planes plus the NV12 buffer every frame on
/// the hardware-encoder path (AMD AMF via Media Foundation on
/// her Ryzen laptop is exactly the path that must stay cheap).
pub fn rgba_to_nv12_into(frame: &Frame, out: &mut Vec<u8>) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    out.resize(w * h + w * h / 2, 0);
    let (y, uv) = out.split_at_mut(w * h);
    // 1.0.41: same row-pair band split as rgba_to_yuv420_into
    // (NV12 was the last serial conversion on the hardware
    // encoder path). Bands are independent row pairs, so the
    // output is byte-identical to the serial nv12_band --
    // including odd sizes, where the last row/column and the
    // spare UV bytes stay untouched exactly as before.
    let pairs = h / 2;
    let threads = conversion_threads_now(w, h);
    if threads <= 1 {
        nv12_band(&frame.rgba, y, uv, w);
        return;
    }
    let band = pairs.div_ceil(threads);
    std::thread::scope(|scope| {
        for ((px, yb), uvb) in frame
            .rgba
            .chunks(band * 2 * w * 4)
            .zip(y.chunks_mut(band * 2 * w))
            .zip(uv.chunks_mut(band * w))
        {
            scope.spawn(move || nv12_band(px, yb, uvb, w));
        }
    });
}

fn nv12_band(px: &[u8], y: &mut [u8], uv: &mut [u8], w: usize) {
    let row_bytes = w * 4;
    for (pair, rows) in px.chunks_exact(row_bytes * 2).enumerate() {
        let (top, bot) = rows.split_at(row_bytes);
        let y_base = pair * 2 * w;
        let c_base = pair * w;
        for (col, (t, b)) in top.chunks_exact(8).zip(bot.chunks_exact(8)).enumerate() {
            let (r0, g0, b0) = (t[0] as i32, t[1] as i32, t[2] as i32);
            let (r1, g1, b1) = (t[4] as i32, t[5] as i32, t[6] as i32);
            let (r2, g2, b2) = (b[0] as i32, b[1] as i32, b[2] as i32);
            let (r3, g3, b3) = (b[4] as i32, b[5] as i32, b[6] as i32);
            y[y_base + col * 2] =
                (16 + ((66 * r0 + 129 * g0 + 25 * b0 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + col * 2 + 1] =
                (16 + ((66 * r1 + 129 * g1 + 25 * b1 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + w + col * 2] =
                (16 + ((66 * r2 + 129 * g2 + 25 * b2 + 128) >> 8)).clamp(16, 235) as u8;
            y[y_base + w + col * 2 + 1] =
                (16 + ((66 * r3 + 129 * g3 + 25 * b3 + 128) >> 8)).clamp(16, 235) as u8;
            let r = r0 + r1 + r2 + r3;
            let g = g0 + g1 + g2 + g3;
            let b = b0 + b1 + b2 + b3;
            uv[c_base + col * 2] =
                (128 + ((-38 * r - 74 * g + 112 * b + 512) >> 10)).clamp(16, 240) as u8;
            uv[c_base + col * 2 + 1] =
                (128 + ((112 * r - 94 * g - 18 * b + 512) >> 10)).clamp(16, 240) as u8;
        }
    }
}

#[cfg(test)]
mod auto_trim_tests {
    use super::*;
    #[test]
    fn trims_letterbox_and_sidebar() {
        let mut f = Frame::solid(200, 100, [0, 0, 0, 255]);
        for y in 20..80 {
            for x in 30..170 {
                let i = (y * 200 + x) * 4;
                f.rgba[i] = 200;
                f.rgba[i + 1] = 100;
                f.rgba[i + 2] = 50;
            }
        }
        let (l, t, r, b) = auto_trim_crop(&f).expect("border detected");
        assert!((l - 0.15).abs() < 0.02 && (t - 0.20).abs() < 0.02);
        assert!((r - 0.15).abs() < 0.02 && (b - 0.20).abs() < 0.02);
    }
    #[test]
    fn no_trim_for_full_or_black_frame() {
        assert!(auto_trim_crop(&Frame::solid(64, 64, [200, 10, 10, 255])).is_none());
        assert!(auto_trim_crop(&Frame::solid(64, 64, [0, 0, 0, 255])).is_none());
    }
}

#[cfg(test)]
mod chatbox_tests {
    use super::*;

    #[test]
    fn limit_controls_rows_when_box_is_tall() {
        // Full-height 720p chatbox fits 27 readable rows;
        // a limit of 6 (the old hardcoded value) shows 6,
        // a limit of 3 shows the latest 3.
        assert_eq!(chatbox_layout(6, 720.0, 720.0, false, 100), (6, 94));
        assert_eq!(chatbox_layout(3, 720.0, 720.0, false, 100), (3, 97));
        // Default profile limit 30 is capped by fit, not squeezed.
        assert_eq!(chatbox_layout(30, 720.0, 720.0, false, 100), (27, 73));
    }

    #[test]
    fn small_box_caps_rows_and_preview_matches_output() {
        // 288 px box on 720p output: 11 rows fit.
        assert_eq!(chatbox_layout(30, 288.0, 720.0, false, 100).0, 11);
        // Same relative box in a 360p preview: same row count.
        assert_eq!(chatbox_layout(30, 144.0, 360.0, false, 100).0, 11);
        // Tiny box still shows at least one row.
        assert_eq!(chatbox_layout(30, 10.0, 720.0, false, 100), (1, 99));
    }

    #[test]
    fn pinned_occupies_a_row_and_newest_is_kept() {
        // Limit 6 with a pin: pin + latest 5 chat, newest included.
        assert_eq!(chatbox_layout(6, 720.0, 720.0, true, 100), (6, 95));
        // Fewer messages than rows: start at the beginning.
        assert_eq!(chatbox_layout(30, 720.0, 720.0, true, 2), (27, 0));
        assert_eq!(chatbox_layout(30, 720.0, 720.0, false, 0), (27, 0));
    }

    #[test]
    fn limit_is_clamped_to_ui_range() {
        assert_eq!(chatbox_layout(0, 720.0, 720.0, false, 100).0, 1);
        // 200 in a huge box: fit cap still applies.
        assert_eq!(chatbox_layout(200, 720.0, 720.0, false, 100).0, 27);
    }

    #[test]
    fn yuv_integer_matches_float_reference() {
        // 1.0.38 integer YUV must stay within 2 of the old float
        // BT.601 limited-range values for representative colours.
        for c in [[0u8,0,0,255],[255,255,255,255],[255,0,0,255],[0,255,0,255],[0,0,255,255],[128,64,32,255],[12,200,90,255]] {
            let f = Frame::solid(4, 4, c);
            let (y, u, v) = rgba_to_yuv420(&f);
            let (r, g, b) = (c[0] as f32, c[1] as f32, c[2] as f32);
            let ey = (16.0 + (65.481*r + 128.553*g + 24.966*b)/255.0).clamp(16.0,235.0);
            let eu = (128.0 + (-37.797*r - 74.203*g + 112.0*b)/255.0).clamp(16.0,240.0);
            let ev = (128.0 + (112.0*r - 93.786*g - 18.214*b)/255.0).clamp(16.0,240.0);
            assert!((y[0] as f32 - ey).abs() <= 2.0, "{c:?} y {} vs {ey}", y[0]);
            assert!((u[0] as f32 - eu).abs() <= 2.0, "{c:?} u {} vs {eu}", u[0]);
            assert!((v[0] as f32 - ev).abs() <= 2.0, "{c:?} v {} vs {ev}", v[0]);
        }
    }

    #[test]
    fn nv12_into_matches_planar_and_reuses() {
        let mut f = Frame::new(64, 48);
        for (i, px) in f.rgba.chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[(i % 251) as u8, (i % 173) as u8, (i % 97) as u8, 255]);
        }
        let (y, u, v) = rgba_to_yuv420(&f);
        let mut out = vec![0u8; 8];
        rgba_to_nv12_into(&f, &mut out);
        assert_eq!(out.len(), 64 * 48 * 3 / 2);
        assert_eq!(&out[..y.len()], &y[..]);
        for i in 0..u.len() {
            assert_eq!(out[y.len() + i * 2], u[i]);
            assert_eq!(out[y.len() + i * 2 + 1], v[i]);
        }
    }

    #[test]
    #[ignore]
    fn bench_perf_1038() {
        // Synthetic stage frame with detail (gradient+noise-ish).
        let mk = |w: u32, h: u32| {
            let mut f = Frame::new(w, h);
            for y in 0..h { for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                f.rgba[i] = ((x * 255 / w) ^ (y & 31)) as u8;
                f.rgba[i+1] = ((y * 255 / h) ^ (x & 31)) as u8;
                f.rgba[i+2] = ((x + y) & 255) as u8;
                f.rgba[i+3] = 255;
            }}
            f
        };
        for (w, h) in [(720u32,1280u32),(540,960),(480,853)] {
            let img = mk(w,h);
            // JPEG encode q80 then decode bench (screencast path)
            let mut jpg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 80)
                .encode_image(&image::RgbaImage::from_raw(w,h,img.rgba.clone()).unwrap()).unwrap();
            let t = std::time::Instant::now();
            for _ in 0..30 { let d = image::load_from_memory(&jpg).unwrap(); std::hint::black_box(d.to_rgba8()); }
            let dec = t.elapsed().as_secs_f64()*1000.0/30.0;
            // compose blit into 720x1280 output
            let src = crate::model::Source::new(1, crate::model::SourceKind::AiCohost, 1);
            let t = std::time::Instant::now();
            for _ in 0..30 {
                let mut dst = Frame::solid(720,1280,[3,3,5,255]);
                blit(&mut dst, &img, (0.0,0.0,720.0,1280.0), &src);
                std::hint::black_box(&dst.rgba);
            }
            let comp = t.elapsed().as_secs_f64()*1000.0/30.0;
            println!("BENCH {w}x{h} jpg={}KB decode={dec:.2}ms compose720x1280={comp:.2}ms", jpg.len()/1024);
        }
        // encode bench
        let frame = mk(720,1280);
        let mut enc = crate::encode::Encoders::new(720,1280,30,2500,128).unwrap();
        let t = std::time::Instant::now();
        for i in 0..60 { std::hint::black_box(enc.encode_video(&frame, i*33, i==0).unwrap()); }
        println!("BENCH encode720x1280 static={:.2}ms/frame", t.elapsed().as_secs_f64()*1000.0/60.0);
        let mut frame2 = mk(720,1280);
        let t = std::time::Instant::now();
        for i in 0..60 {
            for j in (0..frame2.rgba.len()).step_by(4096) { frame2.rgba[j] = frame2.rgba[j].wrapping_add(37); }
            std::hint::black_box(enc.encode_video(&frame2, 2000+i*33, false).unwrap());
        }
        println!("BENCH encode720x1280 moving={:.2}ms/frame", t.elapsed().as_secs_f64()*1000.0/60.0);
        let (mut y, mut u, mut v) = (Vec::new(), Vec::new(), Vec::new());
        let t = std::time::Instant::now();
        for _ in 0..60 { rgba_to_yuv420_into(&frame2, &mut y, &mut u, &mut v); std::hint::black_box(&y); }
        println!("BENCH yuv420 integer into={:.2}ms/frame", t.elapsed().as_secs_f64()*1000.0/60.0);
        let mut nv12 = Vec::new();
        let t = std::time::Instant::now();
        for _ in 0..60 { rgba_to_nv12_into(&frame2, &mut nv12); std::hint::black_box(&nv12); }
        println!("BENCH nv12 into reused={:.2}ms/frame", t.elapsed().as_secs_f64()*1000.0/60.0);
        let t = std::time::Instant::now();
        for _ in 0..60 { std::hint::black_box(frame2.clone()); }
        println!("BENCH frame clone 720x1280={:.2}ms/frame", t.elapsed().as_secs_f64()*1000.0/60.0);
    }
}

#[cfg(test)]
mod perf_1041_tests {
    use super::*;

    /// Pre-1.0.41 fill_rect_px, verbatim (per-pixel put_px).
    fn fill_rect_px_reference(dst: &mut Frame, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 4]) {
        for y in y0.max(0)..y1.min(dst.height as i32) {
            for x in x0.max(0)..x1.min(dst.width as i32) {
                put_px(dst, x, y, c);
            }
        }
    }

    fn patterned(w: u32, h: u32) -> Frame {
        let mut f = Frame::new(w, h);
        for (i, px) in f.rgba.chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[
                (i % 251) as u8,
                ((i * 7) % 241) as u8,
                ((i * 13) % 239) as u8,
                (i % 256) as u8,
            ]);
        }
        f
    }

    #[test]
    fn fill_rect_px_row_slice_pixel_identical() {
        // Every alpha class (0, blend, 254, 255) x clipping
        // shapes (inside, negative origin, overflow, empty,
        // inverted, single pixel/row/column, full frame).
        let rects = [
            (2, 3, 30, 20),
            (-10, -5, 17, 9),
            (40, 25, 500, 500),
            (-500, -500, 500, 500),
            (5, 5, 5, 20),
            (5, 5, 20, 5),
            (20, 20, 5, 5),
            (7, 7, 8, 8),
            (0, 11, 64, 12),
            (13, 0, 14, 48),
            (0, 0, 64, 48),
            (-1, -1, 0, 0),
            (64, 48, 100, 100),
        ];
        for alpha in [0u8, 1, 63, 128, 200, 254, 255] {
            for (x0, y0, x1, y1) in rects {
                let c = [201, 37, 99, alpha];
                let mut got = patterned(64, 48);
                let mut want = patterned(64, 48);
                fill_rect_px(&mut got, x0, y0, x1, y1, c);
                fill_rect_px_reference(&mut want, x0, y0, x1, y1, c);
                assert_eq!(
                    got.rgba, want.rgba,
                    "alpha={alpha} rect=({x0},{y0},{x1},{y1})"
                );
            }
        }
    }

    #[test]
    fn nv12_parallel_band_byte_identical_to_serial() {
        // Sizes above the parallel threshold (720x1280 is the
        // real output), odd width/height, and a small serial
        // size. Sentinel pre-fill catches any byte the parallel
        // path touches (or misses) that serial does not.
        for (w, h) in [(720u32, 1280u32), (721, 1279), (540, 960), (64, 48)] {
            let f = patterned(w, h);
            let (wu, hu) = (w as usize, h as usize);
            let len = wu * hu + wu * hu / 2;
            let mut got = vec![0xABu8; len];
            rgba_to_nv12_into(&f, &mut got);
            let mut want = vec![0xABu8; len];
            let (y, uv) = want.split_at_mut(wu * hu);
            nv12_band(&f.rgba, y, uv, wu);
            assert_eq!(got, want, "nv12 {w}x{h} differs from serial");
        }
    }

    #[test]
    fn conversion_threads_capped_on_2c4t() {
        // Her laptop: 4 logical threads already shared with
        // browser/UI/audio/encoder -> at most 2 for conversion.
        assert_eq!(conversion_threads(4, 720 * 1280, 640), 2);
        assert_eq!(conversion_threads(2, 720 * 1280, 640), 2);
        assert_eq!(conversion_threads(1, 720 * 1280, 640), 1);
        assert_eq!(conversion_threads(8, 720 * 1280, 640), 4);
        // Small frames never spawn.
        assert_eq!(conversion_threads(8, 320 * 240, 120), 1);
        assert_eq!(conversion_threads(8, 720 * 1280, 32), 1);
    }

    #[test]
    fn fill_solid_and_scratch_render_pixel_identical() {
        for (w, h) in [(1u32, 1u32), (3, 2), (64, 48), (721, 127)] {
            let f = Frame::solid(w, h, [9, 80, 200, 255]);
            assert!(f.rgba.chunks_exact(4).all(|px| px == [9, 80, 200, 255]));
        }
        // Scratch render reuses capacity and matches fresh render,
        // including after a size change down and back up.
        let p = crate::model::Profile::default();
        let mut cache = ImageCache::new();
        let want = render_scene(&p.scenes[0], 320, 240, &HashMap::new(), &mut cache, 30);
        let mut scratch = Frame::default();
        render_scene_in_into(
            &p.scenes[0],
            std::slice::from_ref(&p.scenes[0]),
            320,
            240,
            &HashMap::new(),
            &mut cache,
            30,
            &mut scratch,
        );
        assert_eq!(scratch.rgba, want.rgba);
        let cap = scratch.rgba.capacity();
        render_scene_in_into(
            &p.scenes[0],
            std::slice::from_ref(&p.scenes[0]),
            160,
            120,
            &HashMap::new(),
            &mut cache,
            30,
            &mut scratch,
        );
        assert_eq!(scratch.rgba.len(), 160 * 120 * 4);
        render_scene_in_into(
            &p.scenes[0],
            std::slice::from_ref(&p.scenes[0]),
            320,
            240,
            &HashMap::new(),
            &mut cache,
            30,
            &mut scratch,
        );
        assert_eq!(scratch.rgba, want.rgba);
        assert_eq!(scratch.rgba.capacity(), cap, "buffer must be reused");
    }

    #[test]
    fn frame_pool_reuses_dropped_buffer() {
        let ptr = {
            let f = Frame::solid(720, 1280, [1, 2, 3, 255]);
            f.rgba.as_ptr()
        }; // dropped -> pooled
        let mut g = Frame::default();
        g.resize_to(720, 1280);
        assert_eq!(g.rgba.as_ptr(), ptr, "pooled buffer must be reused");
        g.fill_solid([7, 7, 7, 255]);
        assert!(g.rgba.chunks_exact(4).all(|px| px == [7, 7, 7, 255]));
        // Frame::new still zeroes even on a pooled buffer.
        drop(g);
        let z = Frame::new(720, 1280);
        assert!(z.rgba.iter().all(|&b| b == 0));
    }

    #[test]
    fn transition_into_matches_kinds_and_reuses() {
        use crate::model::TransitionKind as K;
        let mut a = patterned(64, 48);
        for px in a.rgba.chunks_exact_mut(4) {
            px[3] = 255; // composed scenes are opaque
        }
        let b = Frame::solid(64, 48, [200, 30, 90, 255]);
        let mut out = Frame::default();
        for kind in [K::Cut, K::Fade, K::FadeToColor, K::Swipe, K::Slide] {
            for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                transition_frame_into(kind, &a, &b, t, &mut out);
                assert_eq!((out.width, out.height), (64, 48));
                assert!(out.rgba.chunks_exact(4).all(|px| px[3] == 255), "{kind:?} t={t}");
                if t == 1.0 && kind != K::FadeToColor {
                    assert_eq!(out.rgba, b.rgba, "{kind:?} at t=1 must be b");
                }
                if t == 0.0 && kind != K::Cut && kind != K::FadeToColor {
                    assert_eq!(out.rgba, a.rgba, "{kind:?} at t=0 must be a");
                }
            }
        }
        // Fade midpoint is the average within 1 LSB.
        transition_frame_into(K::Fade, &a, &b, 0.5, &mut out);
        for i in 0..out.rgba.len() {
            let avg = (a.rgba[i] as i32 + b.rgba[i] as i32) / 2;
            assert!((out.rgba[i] as i32 - avg).abs() <= 1);
        }
    }
}

#[cfg(test)]
mod blit_1054_tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Frame {
        let mut f = Frame::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                f.rgba[i] = ((x * 255 / w.max(1)) ^ (y & 31)) as u8;
                f.rgba[i + 1] = ((y * 255 / h.max(1)) ^ (x & 31)) as u8;
                f.rgba[i + 2] = ((x + y) & 255) as u8;
                f.rgba[i + 3] = 255;
            }
        }
        f
    }

    fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * f.width + x) * 4) as usize;
        f.rgba[i..i + 4].try_into().unwrap()
    }

    fn plain_src() -> Source {
        crate::model::Source::new(1, SourceKind::Camera, 1)
    }

    #[test]
    fn bilinear_midpoint_and_centre_average() {
        // 2x1 black|white -> 3 wide: edges pure, centre is the
        // exact midpoint (nearest would give black or white).
        let mut img = Frame::new(2, 1);
        img.rgba.copy_from_slice(&[0, 0, 0, 255, 255, 255, 255, 255]);
        let mut dst = Frame::solid(3, 1, [9, 9, 9, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 3.0, 1.0), &plain_src());
        assert_eq!(px(&dst, 0, 0)[0], 0);
        assert_eq!(px(&dst, 1, 0)[0], 128);
        assert_eq!(px(&dst, 2, 0)[0], 255);
        // 2x2 -> 3x3 centre averages all four corners.
        let mut img = Frame::new(2, 2);
        img.rgba.copy_from_slice(&[
            0, 0, 0, 255, //
            255, 0, 0, 255, //
            0, 255, 0, 255, //
            255, 255, 255, 255,
        ]);
        let mut dst = Frame::solid(3, 3, [9, 9, 9, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 3.0, 3.0), &plain_src());
        assert_eq!(px(&dst, 1, 1), [128, 128, 64, 255]);
        assert_eq!(px(&dst, 0, 0), [0, 0, 0, 255]);
        assert_eq!(px(&dst, 2, 2), [255, 255, 255, 255]);
    }

    #[test]
    fn bilinear_alpha_is_premultiplied_no_halo() {
        // Transparent red next to opaque blue: the midpoint
        // must be half-transparent blue, not purple. Over a
        // black canvas that is (0,0,~128).
        let mut img = Frame::new(2, 1);
        img.rgba.copy_from_slice(&[255, 0, 0, 0, 0, 0, 255, 255]);
        let mut dst = Frame::solid(3, 1, [0, 0, 0, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 3.0, 1.0), &plain_src());
        let mid = px(&dst, 1, 0);
        assert!(mid[0] < 10, "red halo leaked: {mid:?}");
        assert!((120..=136).contains(&mid[2]), "mid blue: {mid:?}");
        // Fully transparent source leaves dst (incl. alpha) alone.
        let img = Frame::solid(4, 4, [255, 0, 0, 0]);
        let mut dst = Frame::solid(8, 8, [7, 8, 9, 0]);
        blit(&mut dst, &img, (0.0, 0.0, 8.0, 8.0), &plain_src());
        assert!(dst.rgba.chunks_exact(4).all(|p| p == [7, 8, 9, 0]));
    }

    #[test]
    fn blit_1to1_identical_and_flip_exact() {
        // Opaque 1:1 is a byte copy; alpha 1:1 composites
        // exactly like the old nearest path.
        let mut img = gradient(64, 48);
        for (i, p) in img.rgba.chunks_exact_mut(4).enumerate() {
            p[3] = [255, 128, 0, 64][i % 4];
        }
        let base = gradient(64, 48);
        let mut dst = base.clone();
        blit(&mut dst, &img, (0.0, 0.0, 64.0, 48.0), &plain_src());
        for i in 0..64 * 48 {
            let s = &img.rgba[i * 4..i * 4 + 4];
            let d = &base.rgba[i * 4..i * 4 + 4];
            let got = &dst.rgba[i * 4..i * 4 + 4];
            let a = s[3] as u32;
            if a == 255 {
                assert_eq!(got, s, "opaque px {i}");
            } else if a > 0 {
                for c in 0..3 {
                    assert_eq!(
                        got[c],
                        ((s[c] as u32 * a + d[c] as u32 * (255 - a)) / 255) as u8,
                        "blend px {i} ch {c}"
                    );
                }
                assert_eq!(got[3], 255);
            } else {
                assert_eq!(got, d, "transparent px {i} must leave dst");
            }
        }
        // Opaque identity at an offset, and exact mirror flip.
        let img = gradient(32, 16);
        let mut dst = Frame::solid(64, 32, [1, 2, 3, 255]);
        blit(&mut dst, &img, (10.0, 5.0, 32.0, 16.0), &plain_src());
        for y in 0..16 {
            for x in 0..32 {
                assert_eq!(px(&dst, 10 + x, 5 + y), px(&img, x, y));
            }
        }
        let mut flipped = plain_src();
        flipped.flip_h = true;
        flipped.flip_v = true;
        let mut dst = Frame::solid(32, 16, [1, 2, 3, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 32.0, 16.0), &flipped);
        for y in 0..16 {
            for x in 0..32 {
                assert_eq!(px(&dst, x, y), px(&img, 31 - x, 15 - y));
            }
        }
        // Scaled flip is the mirror of scaled non-flip.
        let img = gradient(17, 9);
        let mut a = Frame::solid(40, 24, [0, 0, 0, 255]);
        let mut b = a.clone();
        blit(&mut a, &img, (0.0, 0.0, 40.0, 24.0), &plain_src());
        let mut fh = plain_src();
        fh.flip_h = true;
        blit(&mut b, &img, (0.0, 0.0, 40.0, 24.0), &fh);
        for y in 0..24 {
            for x in 0..40 {
                assert_eq!(px(&b, x, y), px(&a, 39 - x, y), "mirror {x},{y}");
            }
        }
        // Scaled flip_v is the vertical mirror (exercises the
        // separable row cache walking source rows backwards).
        let mut fv = plain_src();
        fv.flip_v = true;
        let mut c = Frame::solid(40, 24, [0, 0, 0, 255]);
        blit(&mut c, &img, (0.0, 0.0, 40.0, 24.0), &fv);
        for y in 0..24 {
            for x in 0..40 {
                assert_eq!(px(&c, x, y), px(&a, x, 23 - y), "vmirror {x},{y}");
            }
        }
    }

    #[test]
    fn bilinear_crop_does_not_bleed() {
        // Left half red, right half green; cropping the left
        // half away must not tint the first column.
        let mut img = Frame::new(4, 1);
        img.rgba.copy_from_slice(&[
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255,
        ]);
        let mut src = plain_src();
        src.crop_l = 0.5;
        let mut dst = Frame::solid(8, 1, [0, 0, 0, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 8.0, 1.0), &src);
        assert!(dst.rgba.chunks_exact(4).all(|p| p == [0, 255, 0, 255]));
    }

    #[test]
    fn filtered_bilinear_opacity_border_rounded_chroma() {
        // Opacity 0.5 over black: midpoint grey 128 -> ~64.
        let mut img = Frame::new(2, 1);
        img.rgba.copy_from_slice(&[0, 0, 0, 255, 255, 255, 255, 255]);
        let mut src = plain_src();
        src.opacity = 0.5;
        let mut dst = Frame::solid(3, 1, [0, 0, 0, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 3.0, 1.0), &src);
        assert_eq!(px(&dst, 1, 0)[0], 64);
        assert_eq!(px(&dst, 2, 0)[0], 128);
        // Border replaces edge pixels, interior stays sampled.
        let img = Frame::solid(8, 8, [10, 20, 30, 255]);
        let mut src = plain_src();
        src.border_width = 2.0;
        src.border_color = [255, 0, 0];
        let mut dst = Frame::solid(16, 16, [0, 0, 0, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 16.0, 16.0), &src);
        assert_eq!(px(&dst, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&dst, 8, 8), [10, 20, 30, 255]);
        // Rounded corners leave the corner untouched.
        let mut src = plain_src();
        src.rounded_corners = 0.5;
        let mut dst = Frame::solid(16, 16, [1, 2, 3, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 16.0, 16.0), &src);
        assert_eq!(px(&dst, 0, 0), [1, 2, 3, 255]);
        assert_eq!(px(&dst, 8, 8), [10, 20, 30, 255]);
        // Chroma: pure green keyed out, subject colour kept.
        let mut img = Frame::new(2, 1);
        img.rgba.copy_from_slice(&[0, 255, 0, 255, 200, 30, 30, 255]);
        let mut src = plain_src();
        src.chroma_enabled = true;
        src.chroma_color = [0, 255, 0];
        src.chroma_similarity = 0.1;
        src.chroma_smoothness = 0.1;
        let mut dst = Frame::solid(2, 1, [5, 5, 5, 255]);
        blit(&mut dst, &img, (0.0, 0.0, 2.0, 1.0), &src);
        assert_eq!(px(&dst, 0, 0), [5, 5, 5, 255]);
        assert_eq!(px(&dst, 1, 0), [200, 30, 30, 255]);
    }

    #[test]
    fn downscale_bilinear_values_identity_and_reuse() {
        // 4x1 ramp 0,60,120,180 -> 2 wide samples at source
        // centres 0.5 and 2.5: 30 and 150.
        let mut img = Frame::new(4, 1);
        for x in 0..4 {
            let i = x * 4;
            img.rgba[i] = (x * 60) as u8;
            img.rgba[i + 3] = 255;
        }
        let mut scratch = Frame::default();
        downscale_bilinear(&img, 2, 1, &mut scratch);
        assert_eq!((scratch.width, scratch.height), (2, 1));
        assert_eq!(px(&scratch, 0, 0)[0], 30);
        assert_eq!(px(&scratch, 1, 0)[0], 150);
        // Identity size is a copy; scratch capacity is reused.
        let img = gradient(64, 48);
        downscale_bilinear(&img, 64, 48, &mut scratch);
        assert_eq!(scratch.rgba, img.rgba);
        let cap = scratch.rgba.capacity();
        downscale_bilinear(&img, 32, 24, &mut scratch);
        assert_eq!((scratch.width, scratch.height), (32, 24));
        downscale_bilinear(&img, 64, 48, &mut scratch);
        assert_eq!(scratch.rgba.capacity(), cap);
        // Empty source -> transparent scratch, no panic.
        downscale_bilinear(&Frame::default(), 8, 8, &mut scratch);
        assert!(scratch.rgba.iter().all(|&b| b == 0));
        downscale_bilinear(&img, 0, 0, &mut scratch);
        assert_eq!((scratch.width, scratch.height), (0, 0));
    }

    #[test]
    fn parallel_bands_identical_to_serial() {
        // Patterned alpha + fractional offset rect, plain and
        // filtered, forced 1 vs 4 bands (production cap is
        // lower; band logic must be exact at any split).
        let mut img = gradient(300, 200);
        for (i, p) in img.rgba.chunks_exact_mut(4).enumerate() {
            p[3] = [255, 200, 0, 90][i % 4];
        }
        let rect = (10.3, 5.7, 280.0, 180.0);
        for filtered in [false, true] {
            let mut src = plain_src();
            if filtered {
                src.opacity = 0.85;
                src.brightness = 0.03;
                src.rounded_corners = 0.1;
                src.border_width = 2.0;
            }
            let mut serial = gradient(320, 220);
            let mut parallel = serial.clone();
            blit_cropped_threads(
                &mut serial,
                &img,
                rect,
                &src,
                (0.05, 0.02, 0.03, 0.04),
                Some(1),
            );
            blit_cropped_threads(
                &mut parallel,
                &img,
                rect,
                &src,
                (0.05, 0.02, 0.03, 0.04),
                Some(4),
            );
            assert_eq!(serial.rgba, parallel.rgba, "filtered={filtered}");
        }
        // Downscale bands identical too.
        let img = gradient(640, 480);
        let (mut a, mut b) = (Frame::default(), Frame::default());
        downscale_bilinear_threads(&img, 317, 211, &mut a, Some(1));
        downscale_bilinear_threads(&img, 317, 211, &mut b, Some(4));
        assert_eq!(a.rgba, b.rgba);
    }

    #[test]
    fn blit_threads_capped_on_2c4t() {
        // Her laptop: 4 logical threads -> at most 2 for a
        // full-canvas blit; small blits never spawn.
        assert_eq!(blit_threads_for(4, 720 * 1280, 1280, false), 2);
        assert_eq!(blit_threads_for(2, 720 * 1280, 1280, false), 2);
        assert_eq!(blit_threads_for(1, 720 * 1280, 1280, false), 1);
        assert_eq!(blit_threads_for(8, 720 * 1280, 1280, false), 4);
        assert_eq!(blit_threads_for(4, 320 * 240, 240, false), 1);
        assert_eq!(blit_threads_for(4, 720 * 1280, 32, false), 1);
        // Filtered float math costs ~4x per pixel: a quarter
        // of the pixel count already earns the second thread.
        assert_eq!(blit_threads_for(4, 360 * 640, 640, true), 2);
        assert_eq!(blit_threads_for(4, 540 * 960, 960, true), 2);
    }

    #[test]
    fn image_cache_async_loads_without_blocking() {
        let dir = std::env::temp_dir().join(format!(
            "adistudio-imgcache-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bg.png");
        let img = image::RgbaImage::from_pixel(24, 16, image::Rgba([12, 34, 56, 255]));
        img.save(&path).unwrap();
        let path_s = path.display().to_string();
        let mut cache = ImageCache::new();
        // First get only queues the decode: placeholder None,
        // deterministically, however fast the disk is.
        assert!(cache.get(&path_s).is_none());
        assert!(cache.pending.contains_key(&path_s));
        // Poll like the render loop does until it appears.
        let mut loaded = None;
        for _ in 0..500 {
            if let Some(f) = cache.get(&path_s) {
                loaded = Some(f);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let f = loaded.expect("image must appear after async decode");
        assert_eq!((f.width, f.height), (24, 16));
        assert_eq!(&f.rgba[0..4], &[12, 34, 56, 255]);
        // Cached afterwards; invalidate forces a fresh decode.
        assert!(cache.get(&path_s).is_some());
        cache.invalidate(&path_s);
        assert!(cache.get(&path_s).is_none());
        let mut reloaded = false;
        for _ in 0..500 {
            if cache.get(&path_s).is_some() {
                reloaded = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(reloaded);
        // Missing file: None now, failure cached (no per-frame
        // respawn), until invalidate.
        let missing = dir.join("nope.png").display().to_string();
        assert!(cache.get(&missing).is_none());
        for _ in 0..500 {
            let _ = cache.get(&missing);
            if !cache.pending.contains_key(&missing) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(cache.get(&missing).is_none());
        assert!(!cache.pending.contains_key(&missing));
        assert!(matches!(cache.map.get(&missing), Some(None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn bench_blit_1054() {
        let src = crate::model::Source::new(1, SourceKind::Camera, 1);
        let mut filt = src.clone();
        filt.opacity = 0.9;
        filt.brightness = 0.05;
        let cases: Vec<(&str, Frame, (f32, f32, f32, f32), &Source)> = vec![
            ("plain upscale 540x960->720x1280", gradient(540, 960), (0.0, 0.0, 720.0, 1280.0), &src),
            ("plain 1:1 720x1280", gradient(720, 1280), (0.0, 0.0, 720.0, 1280.0), &src),
            ("plain down 1080x1920->720x1280", gradient(1080, 1920), (0.0, 0.0, 720.0, 1280.0), &src),
            ("filtered upscale 540x960->720x1280", gradient(540, 960), (0.0, 0.0, 720.0, 1280.0), &filt),
            ("plain solid 2x2->720x1280", Frame::solid(2, 2, [11, 14, 20, 255]), (0.0, 0.0, 720.0, 1280.0), &src),
        ];
        for (name, img, rect, s) in &cases {
            let mut dst = Frame::solid(720, 1280, [3, 3, 5, 255]);
            blit(&mut dst, img, *rect, s); // warm
            let t = std::time::Instant::now();
            let n = 60;
            for _ in 0..n {
                blit(&mut dst, img, *rect, s);
                std::hint::black_box(&dst.rgba);
            }
            println!("BENCH1054 {name} = {:.3}ms/frame", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
        }
        let img = gradient(720, 1280);
        let mut scratch = Frame::default();
        downscale_bilinear(&img, 360, 640, &mut scratch);
        let t = std::time::Instant::now();
        for _ in 0..60 {
            downscale_bilinear(&img, 360, 640, &mut scratch);
            std::hint::black_box(&scratch.rgba);
        }
        println!("BENCH1054 downscale_bilinear 720x1280->360x640 = {:.3}ms/frame", t.elapsed().as_secs_f64() * 1000.0 / 60.0);
    }
}
