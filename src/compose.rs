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

impl Frame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0; (width * height * 4) as usize],
        }
    }
    pub fn solid(width: u32, height: u32, c: [u8; 4]) -> Self {
        let mut f = Self::new(width, height);
        for px in f.rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&c);
        }
        f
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

pub struct ImageCache {
    map: HashMap<String, Option<Arc<Frame>>>,
}
impl ImageCache {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }
    pub fn get(&mut self, path: &str) -> Option<Arc<Frame>> {
        if path.is_empty() {
            return None;
        }
        if let Some(v) = self.map.get(path) {
            return v.clone();
        }
        let loaded = image::open(path).ok().map(|img| {
            let img = img.to_rgba8();
            Arc::new(Frame {
                width: img.width(),
                height: img.height(),
                rgba: img.into_raw(),
            })
        });
        self.map.insert(path.to_owned(), loaded.clone());
        loaded
    }
    pub fn invalidate(&mut self, path: &str) {
        self.map.remove(path);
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

pub fn lut_for(path: &str) -> Option<Arc<Lut>> {
    use std::sync::Mutex;
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, Option<Arc<Lut>>>>> =
        std::sync::OnceLock::new();
    if path.is_empty() {
        return None;
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().unwrap();
    if let Some(v) = map.get(path) {
        return v.clone();
    }
    let loaded = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| Lut::parse(&t).ok())
        .map(Arc::new);
    map.insert(path.to_owned(), loaded.clone());
    loaded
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
    let (dx, dy, dw, dh) = rect;
    if dw < 1.0 || dh < 1.0 || img.width == 0 || img.height == 0 {
        return;
    }
    let crop_l = src.crop_l.clamp(0.0, 0.9);
    let crop_r = src.crop_r.clamp(0.0, 0.9);
    let crop_t = src.crop_t.clamp(0.0, 0.9);
    let crop_b = src.crop_b.clamp(0.0, 0.9);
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
    let opacity = src.opacity.clamp(0.0, 1.0);

    // Fast path (the common capture case): no filters/chroma/sharpen/
    // corners/border, full opacity. Integer nearest mapping + direct
    // byte copy instead of float math per pixel. Alpha is blended
    // only when the source pixel is not opaque.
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
    if plain {
        let cols: Vec<usize> = (x_start..x_end)
            .map(|xx| {
                let mut u = (xx as f32 + 0.5 - dx) / dw;
                if src.flip_h { u = 1.0 - u; }
                let sx = (sx0 + u.clamp(0.0, 0.999_999) * (sx1 - sx0)) as u32;
                sx.min(img.width - 1) as usize
            })
            .collect();
        for yy in y_start..y_end {
            let mut v = (yy as f32 + 0.5 - dy) / dh;
            if !(0.0..1.0).contains(&v) { continue; }
            if src.flip_v { v = 1.0 - v; }
            let sy = ((sy0 + v * (sy1 - sy0)) as u32).min(img.height - 1) as usize;
            let srow = sy * img.width as usize * 4;
            let drow = yy as usize * dst.width as usize * 4;
            for (i, &sx) in cols.iter().enumerate() {
                let si = srow + sx * 4;
                let di = drow + (x_start as usize + i) * 4;
                let a = img.rgba[si + 3];
                if a == 255 {
                    dst.rgba[di..di + 4].copy_from_slice(&img.rgba[si..si + 4]);
                } else if a > 0 {
                    let af = a as u32;
                    for c in 0..3 {
                        dst.rgba[di + c] = ((img.rgba[si + c] as u32 * af
                            + dst.rgba[di + c] as u32 * (255 - af)) / 255) as u8;
                    }
                    dst.rgba[di + 3] = 255;
                }
            }
        }
        return;
    }
    // Resolve LUT once per source/frame, not hash+lock per pixel.
    let lut = lut_for(&src.lut_path);
    for yy in y_start..y_end {
        let v = (yy as f32 + 0.5 - dy) / dh;
        if !(0.0..1.0).contains(&v) {
            continue;
        }
        let v = if src.flip_v { 1.0 - v } else { v };
        let sy = (sy0 + v * (sy1 - sy0)) as u32;
        let sy = sy.min(img.height - 1);
        for xx in x_start..x_end {
            let u = (xx as f32 + 0.5 - dx) / dw;
            if !(0.0..1.0).contains(&u) {
                continue;
            }
            let u = if src.flip_h { 1.0 - u } else { u };
            let sx = (sx0 + u * (sx1 - sx0)) as u32;
            let sx = sx.min(img.width - 1);
            let si = ((sy * img.width + sx) * 4) as usize;
            let di = ((yy as u32 * dst.width + xx as u32) * 4) as usize;
            let mut px = [
                img.rgba[si] as f32 / 255.0,
                img.rgba[si + 1] as f32 / 255.0,
                img.rgba[si + 2] as f32 / 255.0,
                img.rgba[si + 3] as f32 / 255.0,
            ];
            apply_filters(&mut px, src, lut.as_deref());
            // Sharpen: unsharp against right neighbour sample.
            if src.sharpen > 0.0 {
                let nx = (sx + 1).min(img.width - 1);
                let ni = ((sy * img.width + nx) * 4) as usize;
                let k = src.sharpen.clamp(0.0, 2.0) * 0.5;
                for c in 0..3 {
                    let n = img.rgba[ni + c] as f32 / 255.0;
                    px[c] = (px[c] + (px[c] - n) * k).clamp(0.0, 1.0);
                }
            }
            // Rounded corners: fade alpha outside corner radius.
            let mut corner_a = 1.0f32;
            if src.rounded_corners > 0.0 {
                let r = src.rounded_corners.clamp(0.0, 0.5) * dw.min(dh);
                let lx = xx as f32 + 0.5 - dx;
                let ly = yy as f32 + 0.5 - dy;
                let cx = if lx < r {
                    r
                } else if lx > dw - r {
                    dw - r
                } else {
                    lx
                };
                let cy = if ly < r {
                    r
                } else if ly > dh - r {
                    dh - r
                } else {
                    ly
                };
                let dist = ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt();
                if dist > r {
                    corner_a = 0.0;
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
                let d = dst.rgba[di + c] as f32 / 255.0;
                dst.rgba[di + c] = ((px[c] * a + d * (1.0 - a)) * 255.0).round() as u8;
            }
            dst.rgba[di + 3] = 255;
        }
    }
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
pub fn render_scene_output(
    scene: &Scene,
    all_scenes: &[Scene],
    preset: OutputPreset,
    orientation: Orientation,
    capture_frames: &HashMap<u64, Arc<Frame>>,
    images: &mut ImageCache,
    chatbox_message_limit: u32,
) -> Frame {
    let (width, height) = preset.canvas_size(orientation);
    render_scene_in(
        scene,
        all_scenes,
        width,
        height,
        capture_frames,
        images,
        chatbox_message_limit,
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
    let mut dst = Frame::solid(width, height, [8, 9, 14, 255]);
    render_sources(
        &scene.sources,
        all_scenes,
        &mut dst,
        capture_frames,
        images,
        0,
        chatbox_message_limit,
    );
    dst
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
                if let Some(path) = slideshow_current(&src.image_path) {
                    if let Some(img) = images.get(&path) {
                        blit(dst, &img, rect, src);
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
                    if src.face_ar != crate::extras::FaceArStyle::Off {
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


// ---- AI Co-host full-screen wireframe head (clean-room) ----
// Procedural low-poly face mesh drawn by our own CPU rasterizer:
// shaded triangles + wireframe lines, realistic-ish eyes with gaze
// and blink, lip-sync mouth from speech level, gentle head sway.
// No model/asset from any reference product is used.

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
    for y in y0.max(0)..y1.min(dst.height as i32) {
        for x in x0.max(0)..x1.min(dst.width as i32) {
            put_px(dst, x, y, c);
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

fn shade(base: [u8; 3], k: f32, alpha: u8) -> [u8; 4] {
    [
        (base[0] as f32 * k).clamp(0.0, 255.0) as u8,
        (base[1] as f32 * k).clamp(0.0, 255.0) as u8,
        (base[2] as f32 * k).clamp(0.0, 255.0) as u8,
        alpha,
    ]
}
fn lighten(base: [u8; 3], amt: f32, alpha: u8) -> [u8; 4] {
    let mix = |c: u8| (c as f32 + (255.0 - c as f32) * amt).clamp(0.0, 255.0) as u8;
    [mix(base[0]), mix(base[1]), mix(base[2]), alpha]
}

/// Head half-width profile over v (-1 crown .. 1 chin): wide
/// forehead/cheeks, narrower jaw, rounded chin. Our own control
/// points, smoothstep-interpolated.
fn head_profile(v: f32) -> f32 {
    const PTS: &[(f32, f32)] = &[
        (-1.0, 0.06),
        (-0.97, 0.34),
        (-0.94, 0.52),
        (-0.82, 0.76),
        (-0.55, 0.94),
        (-0.15, 1.0),
        (0.25, 0.95),
        (0.55, 0.84),
        (0.82, 0.60),
        (0.93, 0.40),
        (0.985, 0.20),
        (1.0, 0.06),
    ];
    for w in PTS.windows(2) {
        let (v0, f0) = w[0];
        let (v1, f1) = w[1];
        if v >= v0 && v <= v1 {
            let t = (v - v0) / (v1 - v0);
            let s = t * t * (3.0 - 2.0 * t);
            return f0 + (f1 - f0) * s;
        }
    }
    0.16
}

/// Face surface depth: ellipsoid + nose/brow/lip bumps.
fn face_z(u: f32, v: f32) -> f32 {
    let ell = (1.0 - u * u * 0.94 - ((v + 0.04) / 1.08).powi(2) * 0.52).max(0.0).sqrt();
    let bump = |cu: f32, cv: f32, su: f32, sv: f32, amp: f32| {
        amp * (-(((u - cu) / su).powi(2) + ((v - cv) / sv).powi(2))).exp()
    };
    ell + bump(0.0, 0.16, 0.15, 0.30, 0.34) // nose bridge+tip
        + bump(0.0, -0.30, 0.55, 0.16, 0.06) // brow
        + bump(-0.45, 0.12, 0.28, 0.30, 0.08) // cheeks
        + bump(0.45, 0.12, 0.28, 0.30, 0.08)
        + bump(0.0, 0.52, 0.30, 0.13, 0.10) // lips
        + bump(0.0, 0.86, 0.34, 0.18, 0.08) // chin
}

// ---- Adi AI human head (1.0.23) -------------------------------------
// Real human head mesh: Face Cap model by bannaflak
// (bannaflak.com/face-cap), as shipped in the three.js examples
// (MIT; model owner confirmed MIT redistribution). Stripped to
// positions/normals/indices + jawOpen/eyeBlink/mouthSmile morphs in
// assets/facecap-head.bin (363 KB, embedded). Rendered natively in
// Rust: z-buffered shaded triangles + thin wireframe overlay, mouth
// follows the TTS voice level, natural blink, gentle sway. No
// browser/WebGL needed, so it stays light on a low-end laptop.
struct HeadMesh {
    pos: Vec<[f32; 3]>,
    nor: Vec<[f32; 3]>,
    idx: Vec<u32>,
    morphs: Vec<Vec<[f32; 3]>>,
    edges: Vec<(u32, u32)>,
}

fn decode_b64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut nbits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    out
}

fn head_meshes() -> &'static Vec<HeadMesh> {
    static MESHES: std::sync::OnceLock<Vec<HeadMesh>> = std::sync::OnceLock::new();
    MESHES.get_or_init(|| {
        let data_owned = decode_b64(include_str!("../assets/facecap-head.b64"));
        let data: &[u8] = &data_owned;
        let mut meshes = Vec::new();
        if data.len() < 8 || &data[..8] != b"ADIHEAD1" {
            return meshes;
        }
        let mut off = 8usize;
        let rd_u32 = |data: &[u8], off: &mut usize| -> u32 {
            let v = u32::from_le_bytes(data[*off..*off + 4].try_into().unwrap_or([0; 4]));
            *off += 4;
            v
        };
        let rd_vec3 = |data: &[u8], off: &mut usize, n: usize| -> Vec<[f32; 3]> {
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let mut p = [0f32; 3];
                for c in &mut p {
                    *c = f32::from_le_bytes(data[*off..*off + 4].try_into().unwrap_or([0; 4]));
                    *off += 4;
                }
                v.push(p);
            }
            v
        };
        for _ in 0..4 {
            if off + 12 > data.len() {
                break;
            }
            let nv = rd_u32(data, &mut off) as usize;
            let ni = rd_u32(data, &mut off) as usize;
            let nm = rd_u32(data, &mut off) as usize;
            let pos = rd_vec3(data, &mut off, nv);
            let nor = rd_vec3(data, &mut off, nv);
            let mut idx = Vec::with_capacity(ni);
            for _ in 0..ni {
                idx.push(rd_u32(data, &mut off));
            }
            let mut morphs = Vec::new();
            for _ in 0..nm {
                morphs.push(rd_vec3(data, &mut off, nv));
            }
            let mut edges: Vec<(u32, u32)> = Vec::new();
            for tri in idx.chunks_exact(3) {
                for e in 0..3 {
                    let (a, b) = (tri[e], tri[(e + 1) % 3]);
                    edges.push(if a < b { (a, b) } else { (b, a) });
                }
            }
            edges.sort_unstable();
            edges.dedup();
            meshes.push(HeadMesh { pos, nor, idx, morphs, edges });
        }
        meshes
    })
}

fn draw_wireframe_head(
    dst: &mut Frame,
    cx: f32,
    cy: f32,
    hw: f32,
    hh: f32,
    base: [u8; 3],
    level: f32,
    t_ms: f32,
    opacity: f32,
) {
    let meshes = head_meshes();
    if meshes.is_empty() {
        return;
    }
    // Soft halo behind the head.
    let halo_rx = hw * 1.5;
    let halo_ry = hh * 0.8;
    let x0 = (cx - halo_rx).max(0.0) as i32;
    let x1 = (cx + halo_rx).min(dst.width as f32 - 1.0) as i32;
    let y0 = (cy - halo_ry).max(0.0) as i32;
    let y1 = (cy + halo_ry).min(dst.height as f32 - 1.0) as i32;
    for y in (y0..=y1).step_by(2) {
        for x in (x0..=x1).step_by(2) {
            let dx = (x as f32 - cx) / halo_rx;
            let dy = (y as f32 - cy) / halo_ry;
            let d = (dx * dx + dy * dy).sqrt();
            if d < 1.0 {
                let a = (1.0 - d).powf(2.2) * 0.30 * opacity;
                blend_pixel(dst, x, y, base, a);
            }
        }
    }
    // Animation: gentle sway, blink every ~4 s, mouth from voice.
    let yaw = (t_ms / 2800.0).sin() * 0.16;
    let pitch = (t_ms / 3600.0).cos() * 0.05;
    let bob = (t_ms / 1300.0).sin() * hh * 0.008;
    let blink_phase = (t_ms % 4200.0) / 4200.0;
    let blink = if blink_phase > 0.955 {
        ((blink_phase - 0.955) / 0.045 * std::f32::consts::PI).sin()
    } else {
        0.0
    };
    let jaw = (level * 1.15).clamp(0.0, 1.0) * 0.38;
    let smile = 0.12 + (t_ms / 2700.0).sin().max(0.0) * 0.22;
    let funnel = jaw * (t_ms / 190.0).sin().max(0.0) * 0.45;
    let brow = (t_ms / 1250.0).sin().max(0.0) * jaw * 0.6;
    // Model bounds (face mesh): x 712..10474, y 1480..13569,
    // z 2196..14187. Center + scale to fit hw/hh.
    let center = [-5593.0f32, -8191.0, -7524.0];
    let scale = (hh * 1.02) / 11991.0;
    let (sy, cyw) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let light = normalize3([-0.35, 0.45, 0.82]);
    let mut zbuf = vec![f32::NEG_INFINITY; (dst.width * dst.height) as usize];
    // Mesh order: face, eyeL, eyeR, teeth. Eyes/teeth brighter.
    let shades = [1.0f32, 0.55, 0.55, 1.25];
    for (mi, mesh) in meshes.iter().enumerate().take(1) { // face only; eye/teeth node offsets not baked
        let weights: &[f32] = if mi == 0 {
            &[jaw, blink, blink, smile, smile, funnel, brow, 0.0, 0.0]
        } else {
            &[]
        };
        let mut screen: Vec<[f32; 3]> = Vec::with_capacity(mesh.pos.len());
        let mut norms: Vec<[f32; 3]> = Vec::with_capacity(mesh.pos.len());
        for (i, p) in mesh.pos.iter().enumerate() {
            let mut v = *p;
            for (w, morph) in weights.iter().zip(mesh.morphs.iter()) {
                if *w != 0.0 {
                    v[0] += morph[i][0] * w;
                    v[1] += morph[i][1] * w;
                    v[2] += morph[i][2] * w;
                }
            }
            // Model node grp_scale rotates +90deg about X:
            // raw (x,y,z) -> (x,-z,y) puts the face toward viewer.
            let v = [-v[0], -v[2], -v[1]]; // face toward viewer
            let mut q = [v[0] - center[0], v[1] - center[1], v[2] - center[2]];
            // yaw around Y, pitch around X
            q = [q[0] * cyw + q[2] * sy, q[1], -q[0] * sy + q[2] * cyw];
            q = [q[0], q[1] * cp - q[2] * sp, q[1] * sp + q[2] * cp];
            let persp = 1.0 + q[2] / 26000.0;
            screen.push([
                cx + q[0] * scale * persp,
                cy + bob - q[1] * scale * persp,
                q[2],
            ]);
            let n0 = mesh.nor[i];
            let n = [-n0[0], -n0[2], -n0[1]];
            let mut nn = [n[0] * cyw + n[2] * sy, n[1], -n[0] * sy + n[2] * cyw];
            nn = [nn[0], nn[1] * cp - nn[2] * sp, nn[1] * sp + nn[2] * cp];
            norms.push(normalize3(nn));
        }
        let shade_mul = shades.get(mi).copied().unwrap_or(1.0);
        for tri in mesh.idx.chunks_exact(3) {
            let (a, b, c) = (
                screen[tri[0] as usize],
                screen[tri[1] as usize],
                screen[tri[2] as usize],
            );
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area <= 0.0 {
                continue; // backface (model winding faces viewer)
            }
            let na = norms[tri[0] as usize];
            let nb = norms[tri[1] as usize];
            let nc = norms[tri[2] as usize];
            let n = normalize3([
                na[0] + nb[0] + nc[0],
                na[1] + nb[1] + nc[1],
                na[2] + nb[2] + nc[2],
            ]);
            let diffuse =
                (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).clamp(0.0, 1.0);
            let rim = (1.0 - n[2].clamp(0.0, 1.0)).powi(2);
            let k = (0.22 + 0.72 * diffuse + 0.55 * rim) * shade_mul;
            let tri_col = [
                (base[0] as f32 * k + 26.0 * rim).clamp(0.0, 255.0) as u8,
                (base[1] as f32 * k + 12.0 * rim).clamp(0.0, 255.0) as u8,
                (base[2] as f32 * k + 6.0 * rim).clamp(0.0, 255.0) as u8,
            ];
            let minx = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i32;
            let maxx = a[0].max(b[0]).max(c[0]).ceil().min(dst.width as f32 - 1.0) as i32;
            let miny = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i32;
            let maxy = a[1].max(b[1]).max(c[1]).ceil().min(dst.height as f32 - 1.0) as i32;
            for y in miny..=maxy {
                for x in minx..=maxx {
                    let px = x as f32 + 0.5;
                    let py = y as f32 + 0.5;
                    let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) / area;
                    let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                    let zi = (y as u32 * dst.width + x as u32) as usize;
                    if z <= zbuf[zi] {
                        continue;
                    }
                    zbuf[zi] = z;
                    blend_pixel(dst, x, y, tri_col, opacity);
                }
            }
        }
        // Thin wireframe overlay on the face mesh only.
        if mi == 0 {
            for &(ia, ib) in &mesh.edges {
                draw_line_faint(
                    dst,
                    screen[ia as usize],
                    screen[ib as usize],
                    base,
                    0.16 * opacity,
                    &zbuf,
                );
            }
        }
    }
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn blend_pixel(dst: &mut Frame, x: i32, y: i32, col: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= dst.width as i32 || y >= dst.height as i32 {
        return;
    }
    let i = ((y as u32 * dst.width + x as u32) * 4) as usize;
    let a = alpha.clamp(0.0, 1.0);
    if a >= 0.999 {
        dst.rgba[i] = col[0];
        dst.rgba[i + 1] = col[1];
        dst.rgba[i + 2] = col[2];
        dst.rgba[i + 3] = 255;
        return;
    }
    for c in 0..3 {
        dst.rgba[i + c] =
            (dst.rgba[i + c] as f32 * (1.0 - a) + col[c] as f32 * a).round() as u8;
    }
    dst.rgba[i + 3] = 255;
}

fn draw_line_faint(
    dst: &mut Frame,
    p: [f32; 3],
    q: [f32; 3],
    base: [u8; 3],
    alpha: f32,
    zbuf: &[f32],
) {
    let steps = ((q[0] - p[0]).abs().max((q[1] - p[1]).abs())).ceil() as i32;
    if steps <= 0 || steps > 400 {
        return;
    }
    let bright = [
        (base[0] as f32 * 1.5 + 60.0).min(255.0) as u8,
        (base[1] as f32 * 1.5 + 40.0).min(255.0) as u8,
        (base[2] as f32 * 1.5 + 20.0).min(255.0) as u8,
    ];
    for s in 0..=steps {
        let f = s as f32 / steps as f32;
        let x = (p[0] + (q[0] - p[0]) * f).round() as i32;
        let y = (p[1] + (q[1] - p[1]) * f).round() as i32;
        if x < 0 || y < 0 || x >= dst.width as i32 || y >= dst.height as i32 {
            continue;
        }
        let z = p[2] + (q[2] - p[2]) * f;
        let zi = (y as u32 * dst.width + x as u32) as usize;
        if z + 60.0 >= zbuf[zi] {
            blend_pixel(dst, x, y, bright, alpha);
        }
    }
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
fn draw_cohost_head(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32), frame: Option<&Frame>) {
    let hud = crate::cohost::hud();
    let (dx, dy, dw, dh) = rect;
    if dw < 80.0 || dh < 80.0 {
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
    if let Some(img) = frame {
        // Zoom-crop her page frame so the head dominates the portrait
        // stage like the reference (head ~65% of width, crown ~13%
        // from the top) instead of sitting small in a sea of black.
        // Her page/file is untouched; only the captured frame is
        // cropped. Crop window: x 16.6%..88.6%, y 22.4%..94.4%.
        let mut zoomed = src.clone();
        zoomed.crop_l = src.crop_l + 0.166 * (1.0 - src.crop_l - src.crop_r);
        zoomed.crop_r = src.crop_r + 0.114 * (1.0 - src.crop_l - src.crop_r);
        zoomed.crop_t = src.crop_t + 0.224 * (1.0 - src.crop_t - src.crop_b);
        zoomed.crop_b = src.crop_b + 0.056 * (1.0 - src.crop_t - src.crop_b);
        blit(dst, img, (dx + sway, dy, dw, dh), &zoomed);
    } else {
        fill_rect_px(dst, dx as i32, dy as i32, (dx + dw) as i32, (dy + dh) as i32,
                     [4, 5, 8, (255.0 * opacity) as u8]);
        let base = crate::cohost::head_color(&hud.color);
        draw_wireframe_head(dst, dx + dw * 0.455 + sway, dy + dh * 0.365,
                            (dw * 0.36).min(dh * 0.205), dh * 0.47, base,
                            hud.level(), t_ms, opacity);
    }
    // ---- gift effects over the head ----
    // Effect geometry follows the head actually on stage. Her page
    // frame is zoom-cropped above (crop x .166, y .224, size .72),
    // so her head metrics (centre x .494, centre y .490, half-width
    // .235, eyes .472, crown .318, mouth .578 in the raw frame)
    // map through (v - crop_start) / 0.72.
    let (hx, hy, hr, eye_y, eye_dx, head_top, mouth_y) = if frame.is_some() {
        (dx + dw * 0.456 + sway, dy + dh * 0.369, dw * 0.326,
         dy + dh * 0.344, dw * 0.115, dy + dh * 0.131, dy + dh * 0.492)
    } else {
        (dx + dw * 0.455 + sway, dy + dh * 0.365, dw * 0.33,
         dy + dh * 0.335, dw * 0.115, dy + dh * 0.13, dy + dh * 0.49)
    };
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
                if let Some(pr) = prev { draw_line(dst, pr, pt, [64, 200, 255, 255], 4); }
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
    // ---- gift goal bar (real coins only), centred like the reference ----
    if hud.gift_goal_target > 0 && hud.reader_live {
        let bw = dw * 0.56;
        let bx = dx + (dw - bw) / 2.0;
        let by = dy + dh * 0.020;
        let label = format!("Gift goal {}/{}", hud.gift_goal_current, hud.gift_goal_target);
        draw_text_center_px(dst, &label, dx + dw / 2.0, by + dh * 0.014, (dh * 0.0155).clamp(10.0, 20.0), [226, 232, 240], opacity);
        let bar_y = by + dh * 0.021;
        let bar_h = dh * 0.013;
        fill_rounded_rect(dst, (bx, bar_y, bw, bar_h), bar_h / 2.0, [38, 44, 56, 235]);
        let frac = (hud.gift_goal_current as f32 / hud.gift_goal_target as f32).clamp(0.0, 1.0);
        if frac > 0.0 {
            fill_rounded_rect(dst, (bx, bar_y, (bw * frac).max(bar_h), bar_h), bar_h / 2.0, [64, 220, 230, 255]);
        }
        let pct = format!("{}%", (frac * 100.0).round() as i32);
        draw_text_center_px(dst, &pct, dx + dw / 2.0, bar_y + bar_h * 0.82, bar_h * 0.78, [240, 248, 250], opacity);
    }
    // ---- gift menu (right panel): every row is a real effect ----
    if hud.reader_live {
        let rows: [(&str, &str, &str); 5] = [
            ("rose", "NEON PINK", "& PULSE"),
            ("heart", "CYBER BLUE", "KACAMATA+HEADSET"),
            ("donut", "SOLAR FLARE", "+ JOGET"),
            ("plasma", "VOID PLASMA", "+ PETIR"),
            ("crown", "MAHKOTA 3D", "+ SEMUA!"),
        ];
        let panel_w = dw * 0.238;
        let panel_x = dx + dw - panel_w - dw * 0.016;
        let row_h = dh * 0.054;
        let panel_y = dy + dh * 0.205;
        let panel_h = row_h * 5.0 + dh * 0.016;
        fill_rounded_rect(dst, (panel_x, panel_y, panel_w, panel_h), dw * 0.022, [8, 10, 16, 158]);
        let px = (dh * 0.0132).clamp(9.0, 17.0);
        for (i, (kind, line1, line2)) in rows.iter().enumerate() {
            let row_y = panel_y + dh * 0.008 + i as f32 * row_h;
            let cy = row_y + row_h / 2.0;
            let active = effect == *kind;
            if active {
                fill_rounded_rect(dst, (panel_x + dw * 0.008, row_y + row_h * 0.06, panel_w - dw * 0.016, row_h * 0.88),
                                  row_h * 0.20, [255, 170, 60, 46]);
            }
            let ix = panel_x + dw * 0.034;
            match *kind {
                "rose" => draw_rose(dst, ix, cy - dh * 0.004, dw * 0.019),
                "heart" => draw_heart_icon(dst, ix, cy, dw * 0.019),
                "donut" => draw_donut(dst, ix, cy, dw * 0.020),
                "plasma" => draw_bolt_icon(dst, ix, cy, dw * 0.019),
                _ => draw_crown_icon(dst, ix, cy, dw * 0.019),
            }
            let tx = panel_x + dw * 0.064;
            let col = if active { [255, 214, 130] } else { [238, 241, 246] };
            // Shrink the long second line to fit the panel neatly.
            let mut px2 = px;
            while text_width_px(px2, line2) > panel_w - dw * 0.072 && px2 > 8.0 { px2 -= 0.5; }
            draw_text_px(dst, line1, tx, cy - px * 0.12, px, col, opacity);
            draw_text_px(dst, line2, tx, cy + px * 1.05, px2, col, opacity);
        }
    }
    // ---- host name + speaking waveform under the head ----
    {
        // Chin sits at ~59% after the zoom; title clears it with a
        // real gap instead of touching the jaw.
        let title_px = (dh * 0.033).clamp(18.0, 44.0);
        let ty = dy + dh * 0.640;
        draw_text_center_px(dst, &hud.name.to_uppercase(), dx + dw / 2.0, ty, title_px, [245, 247, 250], opacity);
        let speaking = hud.speaking();
        let wy = ty + dh * 0.033;
        // Thin rules either side of the SPEAKING label.
        let label = if speaking { "SPEAKING" } else { "ADI AI LIVE" };
        let label_px = (dh * 0.0140).clamp(10.0, 18.0);
        let lw = text_width_px(label_px, label);
        let rule_y = wy - label_px * 0.32;
        draw_line(dst, (dx + dw * 0.30, rule_y), (dx + dw / 2.0 - lw / 2.0 - dw * 0.02, rule_y), [255, 140, 60, 200], 2);
        draw_line(dst, (dx + dw / 2.0 + lw / 2.0 + dw * 0.02, rule_y), (dx + dw * 0.70, rule_y), [255, 140, 60, 200], 2);
        draw_text_center_px(dst, label, dx + dw / 2.0, wy, label_px, [255, 150, 70], opacity);
        // Centred waveform, alive while speaking, flat when idle.
        let lvl = if speaking { hud.level().max(0.15) } else { 0.0 };
        let bars = 40;
        let wave_w = dw * 0.46;
        let wave_y = wy + dh * 0.024;
        for i in 0..bars {
            let x = dx + (dw - wave_w) / 2.0 + i as f32 * wave_w / bars as f32;
            let env = 1.0 - ((i as f32 / bars as f32) - 0.5).abs() * 1.1;
            let h = (dh * 0.0045 + lvl * env.max(0.15) * dh * 0.020
                     * (0.35 + 0.65 * ((i as f32 * 1.63 + t_ms / 85.0).sin().abs())));
            let a = if speaking { 255 } else { 90 };
            draw_line(dst, (x, wave_y - h / 2.0), (x, wave_y + h / 2.0), [255, 140, 60, a], 3);
        }
    }
    // ---- recent chat (fades away once answered) ----
    let row_h = dh * 0.030;
    let chat_px = (dh * 0.0165).clamp(11.0, 21.0);
    let visible: Vec<&crate::cohost::ChatRow> = hud.recent_chat.iter().filter(|r| r.alpha() > 0.02).collect();
    for (i, row) in visible.iter().rev().take(4).collect::<Vec<_>>().iter().rev().enumerate() {
        let y = dy + dh * 0.728 + i as f32 * row_h;
        let a = row.alpha() * opacity;
        let mut msg = row.text.clone();
        while text_width_px(chat_px, &msg) > dw * 0.52 && msg.chars().count() > 4 { msg.pop(); }
        let name_w = text_width_px(chat_px * 0.92, &row.user);
        let msg_w = text_width_px(chat_px, &msg);
        // Subtle pill behind the row, sized to the text.
        let pill_w = dw * 0.075 + name_w + dw * 0.014 + msg_w + dw * 0.030;
        fill_rounded_rect(dst, (dx + dw * 0.028, y, pill_w.min(dw * 0.80), row_h * 0.92),
                          row_h * 0.46, [8, 10, 16, (130.0 * a) as u8]);
        draw_avatar_photo(dst, dx + dw * 0.028 + row_h * 0.46, y + row_h * 0.46, row_h * 0.34, &row.user, &row.avatar_url, a);
        let tx = dx + dw * 0.028 + row_h * 0.95;
        draw_text_px(dst, &row.user, tx, y + row_h * 0.64, chat_px * 0.92, [156, 164, 178], a);
        draw_text_px(dst, &msg, tx + name_w + dw * 0.014, y + row_h * 0.64, chat_px, [240, 243, 248], a);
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
        (String::new(), String::new(), String::new())
    };
    if !box_text.is_empty() {
        let bw = dw * 0.92;
        let bx = dx + dw * 0.04;
        let text_px = (dh * 0.0205).clamp(13.0, 27.0);
        let tx = bx + if reading { dh * 0.062 } else { bw * 0.045 };
        let lines = wrap_px(&box_text, text_px, bx + bw - tx - bw * 0.045, 2);
        // Box height follows the content: no big empty slab.
        let bh = (dh * (0.038 + lines.len() as f32 * 0.023)).clamp(dh * 0.058, dh * 0.096);
        let by = dy + dh - bh - dh * 0.024;
        fill_rounded_rect(dst, (bx, by, bw, bh), bh * 0.14, [9, 11, 17, 236]);
        // Slim accent bar on the left edge.
        fill_rounded_rect(dst, (bx, by + bh * 0.14, 4.0, bh * 0.72), 2.0, [255, 140, 60, 255]);
        if reading {
            draw_avatar_photo(dst, bx + dh * 0.034, by + bh / 2.0, bh * 0.24, &box_label, &box_avatar, opacity);
        }
        let label_px = (dh * 0.0142).clamp(10.0, 18.0);
        draw_text_px(dst, &box_label, tx, by + bh * 0.30, label_px, [255, 176, 102], opacity);
        for (i, line) in lines.iter().enumerate() {
            draw_text_px(dst, line, tx, by + bh * 0.30 + text_px * (1.25 + i as f32 * 1.22), text_px, [246, 248, 251], opacity);
        }
    }
    // No watermark/badge on the streamed stage.
}

/// AI Co-host display dispatch: full-screen wireframe head host
/// (default) or the small corner ring overlay.
fn draw_cohost(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32), frame: Option<&Frame>) {
    if crate::cohost::hud().style == "ring" {
        draw_cohost_ring(dst, src, rect);
    } else {
        draw_cohost_head(dst, src, rect, frame);
    }
}

/// AI Co-host HUD (ring style): code-drawn flat hologram ring face,
/// mouth/level follows speech, caption + viewer, honest AI badge,
/// gift burst.
fn draw_cohost_ring(dst: &mut Frame, src: &Source, rect: (f32, f32, f32, f32)) {
    let hud = crate::cohost::hud();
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
    if folder.is_empty() {
        return None;
    }
    // Cache folder listing 5s: render calls this at preview+output fps,
    // read_dir+sort per frame was pure waste.
    use std::sync::Mutex;
    static CACHE: std::sync::OnceLock<Mutex<Option<(String, std::time::Instant, Vec<String>)>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let cached = {
        let guard = cache.lock().unwrap();
        match &*guard {
            Some((f, at, files))
                if f == folder && at.elapsed() < std::time::Duration::from_secs(5) =>
            {
                Some(files.clone())
            }
            _ => None,
        }
    };
    let files: Vec<String> = if let Some(files) = cached {
        files
    } else {
        let files: Vec<String> = std::fs::read_dir(folder)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
                    .unwrap_or(false)
            })
            .map(|p| p.display().to_string())
            .collect();
        let mut sorted = files;
        sorted.sort();
        *cache.lock().unwrap() =
            Some((folder.to_owned(), std::time::Instant::now(), sorted.clone()));
        sorted
    };
    if files.is_empty() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(files[((secs / 5) as usize) % files.len()].clone())
}

/// Cross-fade two frames (transition). t in 0..1.
pub fn blend(a: &Frame, b: &Frame, t: f32) -> Frame {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    let t = t.clamp(0.0, 1.0);
    let mut out = Frame::new(a.width, a.height);
    for i in 0..out.rgba.len() {
        out.rgba[i] = (a.rgba[i] as f32 * (1.0 - t) + b.rgba[i] as f32 * t).round() as u8;
    }
    out
}

/// Scene transition frame. t in 0..1: 0 = old scene, 1 = new scene.
pub fn transition_frame(kind: crate::model::TransitionKind, a: &Frame, b: &Frame, t: f32) -> Frame {
    use crate::model::TransitionKind as K;
    let t = t.clamp(0.0, 1.0);
    match kind {
        K::Cut => b.clone(),
        K::Fade => blend(a, b, t),
        K::FadeToColor => {
            let black = Frame::solid(a.width, a.height, [0, 0, 0, 255]);
            if t < 0.5 {
                blend(a, &black, t * 2.0)
            } else {
                blend(&black, b, (t - 0.5) * 2.0)
            }
        }
        K::Swipe => {
            let mut out = a.clone();
            let cut = (a.width as f32 * t) as u32;
            for y in 0..a.height {
                for x in 0..cut.min(a.width) {
                    let i = ((y * a.width + x) * 4) as usize;
                    out.rgba[i..i + 4].copy_from_slice(&b.rgba[i..i + 4]);
                }
            }
            out
        }
        K::Slide => {
            // New scene slides in from the right over the old one.
            let mut out = a.clone();
            let shift = ((1.0 - t) * a.width as f32) as i64;
            for y in 0..a.height {
                for x in 0..a.width {
                    let sx = x as i64 - shift;
                    if sx >= 0 && sx < a.width as i64 {
                        let di = ((y * a.width + x) * 4) as usize;
                        let si = ((y * a.width + sx as u32) * 4) as usize;
                        out.rgba[di..di + 4].copy_from_slice(&b.rgba[si..si + 4]);
                    }
                }
            }
            out
        }
    }
}

/// RGBA -> YUV420 planar (BT.601 limited range), for H.264 encoders.
pub fn rgba_to_yuv420(frame: &Frame) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut y = vec![0u8; w * h];
    let mut u = vec![0u8; (w / 2) * (h / 2)];
    let mut v = vec![0u8; (w / 2) * (h / 2)];
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * 4;
            let r = frame.rgba[i] as f32;
            let g = frame.rgba[i + 1] as f32;
            let b = frame.rgba[i + 2] as f32;
            y[row * w + col] =
                (16.0 + (65.481 * r + 128.553 * g + 24.966 * b) / 255.0).clamp(16.0, 235.0) as u8;
        }
    }
    for row in 0..h / 2 {
        for col in 0..w / 2 {
            // average 2x2
            let mut r = 0f32;
            let mut g = 0f32;
            let mut b = 0f32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = ((row * 2 + dy) * w + col * 2 + dx) * 4;
                    r += frame.rgba[i] as f32;
                    g += frame.rgba[i + 1] as f32;
                    b += frame.rgba[i + 2] as f32;
                }
            }
            r /= 4.0;
            g /= 4.0;
            b /= 4.0;
            let idx = row * (w / 2) + col;
            u[idx] =
                (128.0 + (-37.797 * r - 74.203 * g + 112.0 * b) / 255.0).clamp(16.0, 240.0) as u8;
            v[idx] =
                (128.0 + (112.0 * r - 93.786 * g - 18.214 * b) / 255.0).clamp(16.0, 240.0) as u8;
        }
    }
    (y, u, v)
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
    fn cohost_head_portrait_renders_wireframe() {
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
            recent_chat: vec![crate::cohost::ChatRow { user: "Rina".into(), text: "halo bang".into(), ..Default::default() }],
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
        // Black stage corners, orange wireframe head in the middle.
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
        assert!(orange > 20_000, "wireframe head pixels: {orange}");
        assert!(bright > 500, "caption/eyes/card text pixels: {bright}");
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
    let (y, u, v) = rgba_to_yuv420(frame);
    let mut out = Vec::with_capacity(y.len() + u.len() * 2);
    out.extend_from_slice(&y);
    for i in 0..u.len() {
        out.push(u[i]);
        out.push(v[i]);
    }
    out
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
    use super::chatbox_layout;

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
}
