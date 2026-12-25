//! Linux X11 capture (used for server-side verification; Windows build
//! uses Windows Graphics Capture in capture_windows.rs).

use crate::capture::{DeviceInfo, SharedProvider};
use crate::compose::Frame;
use crate::model::SourceKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

fn connect() -> Option<(x11rb::rust_connection::RustConnection, usize)> {
    x11rb::connect(None).ok()
}

pub fn list_monitors() -> Vec<DeviceInfo> {
    let Some((conn, screen)) = connect() else {
        return Vec::new();
    };
    let setup = conn.setup();
    let s = &setup.roots[screen];
    vec![DeviceInfo {
        id: "0".into(),
        name: format!("Display {}x{}", s.width_in_pixels, s.height_in_pixels),
    }]
}

pub fn list_windows() -> Vec<DeviceInfo> {
    let Some((conn, screen)) = connect() else {
        return Vec::new();
    };
    let root = conn.setup().roots[screen].root;
    let mut out = Vec::new();
    if let Ok(tree) = conn.query_tree(root) {
        if let Ok(tree) = tree.reply() {
            for win in tree.children {
                let name = window_name(&conn, win).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                if let Ok(geo) = conn.get_geometry(win) {
                    if let Ok(geo) = geo.reply() {
                        if geo.width > 50 && geo.height > 50 {
                            out.push(DeviceInfo {
                                id: win.to_string(),
                                name,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

fn window_name(conn: &x11rb::rust_connection::RustConnection, win: Window) -> Option<String> {
    let atom = conn
        .intern_atom(false, b"_NET_WM_NAME")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let utf8 = conn
        .intern_atom(false, b"UTF8_STRING")
        .ok()?
        .reply()
        .ok()?
        .atom;
    if let Ok(prop) = conn.get_property(false, win, atom, utf8, 0, 256) {
        if let Ok(prop) = prop.reply() {
            if !prop.value.is_empty() {
                return Some(String::from_utf8_lossy(&prop.value).into_owned());
            }
        }
    }
    if let Ok(prop) = conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256) {
        if let Ok(prop) = prop.reply() {
            if !prop.value.is_empty() {
                return Some(String::from_utf8_lossy(&prop.value).into_owned());
            }
        }
    }
    None
}

pub fn run_capture(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    kind: SourceKind,
    device_id: &str,
) {
    let Some((conn, screen)) = connect() else {
        let mut st = state.lock().unwrap();
        st.error = Some("No X11 display available for capture".into());
        return;
    };
    let root = conn.setup().roots[screen].root;
    let target: Window = if matches!(kind, SourceKind::WindowCapture | SourceKind::GameCapture) {
        device_id.parse().unwrap_or(root)
    } else {
        root
    };
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
    }
    let mut frames = 0u32;
    let mut last = std::time::Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let geo = conn.get_geometry(target).ok().and_then(|c| c.reply().ok());
        let Some(geo) = geo else {
            let mut st = state.lock().unwrap();
            st.error = Some("Capture target disappeared".into());
            st.running = false;
            return;
        };
        let (w, h) = (geo.width as u32, geo.height as u32);
        match conn.get_image(
            ImageFormat::Z_PIXMAP,
            target,
            0,
            0,
            geo.width,
            geo.height,
            !0,
        ) {
            Ok(cookie) => match cookie.reply() {
                Ok(img) => {
                    // X11 ZPixmap is typically BGRA/BGRX 32bpp
                    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                    for px in img.data.chunks_exact(4) {
                        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    }
                    if rgba.len() == (w * h * 4) as usize {
                        frames += 1;
                        let mut st = state.lock().unwrap();
                        st.frame = Some(Arc::new(Frame {
                            width: w,
                            height: h,
                            rgba,
                        }));
                        st.width = w;
                        st.height = h;
                        st.error = None;
                        if last.elapsed() >= std::time::Duration::from_secs(1) {
                            st.fps = frames as f32 / last.elapsed().as_secs_f32();
                            frames = 0;
                            last = std::time::Instant::now();
                        }
                    }
                }
                Err(e) => {
                    let mut st = state.lock().unwrap();
                    st.error = Some(format!("Capture failed: {e}"));
                }
            },
            Err(e) => {
                let mut st = state.lock().unwrap();
                st.error = Some(format!("Capture failed: {e}"));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
    let mut st = state.lock().unwrap();
    st.running = false;
}
