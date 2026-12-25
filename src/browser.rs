//! Browser Source (explicit tradeoff): rendering modern JS/WebSocket
//! web pages cannot be done by a lightweight pure-Rust engine today,
//! so this isolated module uses the system Microsoft Edge (Chromium,
//! preinstalled on Windows 11) in headless mode to render the URL.
//! AdiStudio's UI/core stays native Rust with no WebView/Electron;
//! only this source spawns Edge. Frames refresh by re-render, so it
//! suits alert/stat widgets, not 60 fps video pages. This tradeoff
//! is stated in the UI and audit instead of hidden.

use crate::capture::SharedProvider;
use crate::compose::Frame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn edge_path() -> Option<String> {
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        for c in candidates {
            if std::path::Path::new(c).exists() {
                return Some(c.to_owned());
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        for c in ["microsoft-edge", "chromium", "chromium-browser", "google-chrome"] {
            if std::process::Command::new("which")
                .arg(c)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return Some(c.to_owned());
            }
        }
        None
    }
}

pub fn run_browser(state: SharedProvider, stop: Arc<AtomicBool>, url: &str) {
    if url.trim().is_empty() {
        let mut st = state.lock().unwrap();
        st.error = Some("Enter a Browser Source URL in Properties.".into());
        return;
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        let mut st = state.lock().unwrap();
        st.error = Some("Browser Source URL must start with http:// or https://".into());
        return;
    }
    let Some(edge) = edge_path() else {
        let mut st = state.lock().unwrap();
        st.error = Some(
            "Browser Source needs Microsoft Edge (preinstalled on Windows 11); not found."
                .into(),
        );
        return;
    };
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
    }
    let shot = std::env::temp_dir().join(format!(
        "adistudio-browser-{}-{}.png",
        std::process::id(),
        url.len()
    ));
    let mut frames = 0u32;
    let mut last = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let output = std::process::Command::new(&edge)
            .args([
                "--headless=new",
                "--disable-gpu",
                "--hide-scrollbars",
                "--window-size=1280,720",
                "--virtual-time-budget=4000",
                &format!("--screenshot={}", shot.display()),
                url,
            ])
            .output();
        match output {
            Ok(o) if o.status.success() => match image::open(&shot) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let (w, h) = (rgba.width(), rgba.height());
                    frames += 1;
                    let mut st = state.lock().unwrap();
                    st.width = w;
                    st.height = h;
                    st.frame = Some(Arc::new(Frame {
                        width: w,
                        height: h,
                        rgba: rgba.into_raw(),
                    }));
                    st.error = None;
                    if last.elapsed() >= Duration::from_secs(2) {
                        st.fps = frames as f32 / last.elapsed().as_secs_f32();
                        frames = 0;
                        last = Instant::now();
                    }
                }
                Err(e) => {
                    state.lock().unwrap().error =
                        Some(format!("Browser Source render could not be read: {e}"));
                }
            },
            Ok(o) => {
                state.lock().unwrap().error = Some(format!(
                    "Browser Source (Edge) failed: {}",
                    String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("unknown error")
                ));
            }
            Err(e) => {
                state.lock().unwrap().error =
                    Some(format!("Could not start Edge for Browser Source: {e}"));
                break;
            }
        }
        // refresh cadence: alert widgets update on re-render
        for _ in 0..10 {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = std::fs::remove_file(&shot);
    state.lock().unwrap().running = false;
}
