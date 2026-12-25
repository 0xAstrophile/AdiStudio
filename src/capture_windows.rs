//! Windows capture via Windows Graphics Capture (windows-capture crate)
//! and desktop audio loopback via WASAPI (wasapi crate).

use crate::audio::{AudioState, SharedAudio};
use crate::capture::{DeviceInfo, SharedProvider};
use crate::compose::Frame;
use crate::model::SourceKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame as WcFrame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

pub fn list_monitors() -> Vec<DeviceInfo> {
    match Monitor::enumerate() {
        Ok(monitors) => monitors
            .iter()
            .enumerate()
            .map(|(i, m)| DeviceInfo {
                id: i.to_string(),
                name: format!(
                    "{} ({}x{})",
                    m.name().unwrap_or_else(|_| format!("Display {}", i + 1)),
                    m.width().unwrap_or(0),
                    m.height().unwrap_or(0)
                ),
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub fn list_windows() -> Vec<DeviceInfo> {
    match Window::enumerate() {
        Ok(windows) => windows
            .iter()
            .filter_map(|w| {
                let title = w.title().ok()?;
                if title.trim().is_empty() {
                    return None;
                }
                Some(DeviceInfo {
                    id: title.clone(),
                    name: title,
                })
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

struct CapHandler {
    tx: mpsc::SyncSender<(u32, u32, Vec<u8>)>,
    scratch: Vec<u8>,
}
impl GraphicsCaptureApiHandler for CapHandler {
    type Flags = mpsc::SyncSender<(u32, u32, Vec<u8>)>;
    type Error = Box<dyn std::error::Error + Send + Sync>;
    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            tx: ctx.flags,
            scratch: Vec::new(),
        })
    }
    fn on_frame_arrived(
        &mut self,
        frame: &mut WcFrame,
        _ctl: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let (w, h) = (frame.width(), frame.height());
        let mut buf = frame.buffer()?;
        let px = buf.as_nopadding_buffer(&mut self.scratch).to_vec();
        let _ = self.tx.try_send((w, h, px));
        Ok(())
    }
}

pub fn run_capture(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    kind: SourceKind,
    device_id: &str,
) {
    let (tx, rx) = mpsc::sync_channel::<(u32, u32, Vec<u8>)>(2);
    macro_rules! start {
        ($target:expr) => {{
            let settings = Settings::new(
                $target,
                CursorCaptureSettings::WithCursor,
                DrawBorderSettings::WithoutBorder,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                tx.clone(),
            );
            CapHandler::start_free_threaded(settings)
        }};
    }
    let control = if matches!(kind, SourceKind::WindowCapture | SourceKind::GameCapture) {
        let windows = Window::enumerate().unwrap_or_default();
        let target = windows
            .into_iter()
            .find(|w| w.title().map(|t| t == device_id).unwrap_or(false));
        match target {
            Some(w) => start!(w),
            None => {
                let mut st = state.lock().unwrap();
                st.error = Some(format!("Window not found: {device_id}"));
                st.running = false;
                return;
            }
        }
    } else {
        let idx: usize = device_id.parse().unwrap_or(0);
        let monitors = Monitor::enumerate().unwrap_or_default();
        match monitors.into_iter().nth(idx) {
            Some(m) => start!(m),
            None => match Monitor::primary() {
                Ok(m) => start!(m),
                Err(e) => {
                    let mut st = state.lock().unwrap();
                    st.error = Some(format!("No display found: {e}"));
                    st.running = false;
                    return;
                }
            },
        }
    };
    let control = match control {
        Ok(c) => c,
        Err(e) => {
            let mut st = state.lock().unwrap();
            st.error = Some(format!("Capture failed to start: {e}"));
            st.running = false;
            return;
        }
    };
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
    }
    let mut frames = 0u32;
    let mut last = std::time::Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match rx.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok((w, h, bgra)) => {
                if bgra.len() != (w * h * 4) as usize {
                    continue;
                }
                let mut rgba = Vec::with_capacity(bgra.len());
                for px in bgra.chunks_exact(4) {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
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
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut st = state.lock().unwrap();
                st.error = Some("Capture stopped".into());
                st.running = false;
                break;
            }
        }
    }
    let _ = control.stop();
    let mut st = state.lock().unwrap();
    st.running = false;
}

pub fn wasapi_loopback(state: SharedAudio, stop: Arc<AtomicBool>, app_pid: u32) {
    use std::collections::VecDeque;
    use wasapi::*;
    let fail = |state: &SharedAudio, msg: String| {
        let mut st = state.lock().unwrap();
        st.desktop.error = Some(msg);
        st.desktop.running = false;
    };
    if initialize_mta().is_err() {
        fail(&state, "WASAPI init failed".into());
        return;
    }
    // Per-app capture: WASAPI process loopback (Windows 11 / Server 2022+).
    // app_pid == 0 means whole-desktop loopback on the default render device.
    let (name, mut client) = if app_pid != 0 {
        match AudioClient::new_application_loopback_client(app_pid, true) {
            Ok(c) => (format!("App audio (pid {app_pid})"), c),
            Err(e) => {
                return fail(
                    &state,
                    format!(
                "Per-app audio capture unavailable for pid {app_pid} (needs Windows 11): {e}"),
                )
            }
        }
    } else {
        let enumerator = match DeviceEnumerator::new() {
            Ok(e) => e,
            Err(e) => return fail(&state, format!("WASAPI enumerator failed: {e}")),
        };
        let device = match enumerator.get_default_device(Direction::Render) {
            Ok(d) => d,
            Err(e) => return fail(&state, "No output device for loopback".into()),
        };
        let name = device
            .get_friendlyname()
            .unwrap_or_else(|_| "Desktop Audio".into());
        match device.get_iaudioclient() {
            Ok(c) => (name, c),
            Err(e) => return fail(&state, format!("WASAPI client failed: {e}")),
        }
    };
    let format = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
    let min_period = client.get_device_period().map(|(_, m)| m).unwrap_or(0);
    if let Err(e) = client.initialize_client(
        &format,
        Direction::Capture,
        StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: min_period,
        },
        None,
    ) {
        return fail(&state, format!("WASAPI loopback init failed: {e}"));
    }
    let event = match client.set_get_eventhandle() {
        Ok(e) => e,
        Err(e) => return fail(&state, format!("WASAPI event failed: {e}")),
    };
    let capture = match client.get_audiocaptureclient() {
        Ok(c) => c,
        Err(e) => return fail(&state, format!("WASAPI capture client failed: {e}")),
    };
    if let Err(e) = client.start_stream() {
        return fail(&state, format!("WASAPI start failed: {e}"));
    }
    {
        let mut st = state.lock().unwrap();
        st.desktop.device_name = name;
        st.desktop.error = None;
        st.desktop.running = true;
    }
    let mut queue: VecDeque<u8> = VecDeque::new();
    while !stop.load(Ordering::SeqCst) {
        let _ = event.wait_for_event(200);
        if capture.read_from_device_to_deque(&mut queue).is_ok() && queue.len() >= 8 {
            let bytes: Vec<u8> = queue.drain(..).collect();
            let mut samples = Vec::with_capacity(bytes.len() / 4);
            for chunk in bytes.chunks_exact(4) {
                samples.push(f32::from_le_bytes(chunk.try_into().unwrap()));
            }
            let mut st = state.lock().unwrap();
            push_desktop(&mut st, &samples);
        }
    }
    let _ = client.stop_stream();
    let mut st = state.lock().unwrap();
    st.desktop.running = false;
    st.desktop.peak = 0.0;
}

fn push_desktop(st: &mut AudioState, stereo: &[f32]) {
    let mut peak = 0f32;
    for s in stereo {
        peak = peak.max(s.abs());
    }
    st.desktop.peak = peak;
    st.desktop.ring.extend(stereo.iter().copied());
    let max = 48000 * 2 * 2;
    while st.desktop.ring.len() > max {
        st.desktop.ring.pop_front();
    }
}

/// Running processes (pid, exe name) for per-app audio capture selection.
pub fn list_processes() -> Vec<DeviceInfo> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let name = String::from_utf16_lossy(
                    &entry.szExeFile[..entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(260)],
                );
                if entry.th32ProcessID > 4 && !name.is_empty() {
                    out.push(DeviceInfo {
                        id: entry.th32ProcessID.to_string(),
                        name: format!("{name} (pid {})", entry.th32ProcessID),
                    });
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}
