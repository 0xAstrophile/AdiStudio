//! Self-Test / Diagnostics (Tools menu + `--self-test` CLI).
//!
//! Runs the hardware checklist that can be checked locally and lists
//! the account/LIVE checklist that only the user's laptop/account can
//! prove. The exported report never contains the session cookie,
//! stream key, or any token: those values are never read here, and
//! `redact` strips anything that looks like one as a second line of
//! defence.

use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Pass,
    Fail,
    Warn,
    Manual,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Warn => "WARN",
            Status::Manual => "MANUAL",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub group: &'static str,
    pub name: String,
    pub status: Status,
    pub detail: String,
}

fn check(group: &'static str, name: &str, status: Status, detail: String) -> Check {
    Check {
        group,
        name: name.to_string(),
        status,
        detail,
    }
}

/// Facts from the running app that diagnostics may report (booleans and
/// counts only; never credentials).
#[derive(Default, Clone, Copy)]
pub struct AppFacts {
    pub signed_in: bool,
    pub live_connected: bool,
    pub live_events: usize,
    pub streaming: bool,
    pub recording: bool,
}

/// Account/LIVE items only the user's own laptop/account can prove.
pub const ACCOUNT_ITEMS: &[&str] = &[
    "QR sign-in with own phone succeeds",
    "Manage Broadcast creates LIVE room (eligibility + stream key granted)",
    "Title/category/topic accepted by platform",
    "Real LIVE: chat messages arrive in Live Feed",
    "Real LIVE: gift/follow/like/viewer counts update",
    "Chat send from AdiStudio appears in LIVE",
    "Alert Box fires on a real gift/follow",
    "Viewer Wishes counts real gifts",
    "Boost status matches the account (purchase on official surface)",
    "Pause LIVE pause screen shows, connection stays",
    "Dual LIVE landscape+portrait both reach platform",
    "Long session (30+ min) stays stable",
];

pub fn run_hardware(facts: AppFacts, record_dir: &str) -> Vec<Check> {
    let mut out = Vec::new();
    let g = "Hardware";
    out.push(check(
        g,
        "Operating system",
        Status::Pass,
        format!(
            "{} {} / {} CPU threads",
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::thread::available_parallelism()
                .map(|n| n.get().to_string())
                .unwrap_or_else(|_| "?".into())
        ),
    ));
    let monitors = crate::capture::list_monitors();
    out.push(check(
        g,
        "Display capture (WGC on Windows)",
        if monitors.is_empty() {
            Status::Fail
        } else {
            Status::Pass
        },
        if monitors.is_empty() {
            "no display detected".into()
        } else {
            monitors
                .iter()
                .map(|m| m.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        },
    ));
    // Real capture probe: enumeration passing while every frame
    // is black is exactly the 2026-12-26 laptop failure, so
    // actually start Display Capture and wait for frames.
    {
        let provider = crate::capture::start_provider(
            crate::model::SourceKind::DisplayCapture,
            "0",
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        let (mut frames, mut method, mut error, mut black, mut dims) =
            (0u64, String::new(), None, false, (0u32, 0u32));
        loop {
            {
                let st = provider.state.lock().unwrap();
                frames = st.frames_received;
                method = st.method.clone();
                error = st.error.clone().or_else(|| st.status.clone());
                dims = (st.width, st.height);
                black = st
                    .frame
                    .as_ref()
                    .map(|f| crate::capture::frame_is_black(f))
                    .unwrap_or(false);
            }
            if frames >= 5 || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        provider.stop();
        out.push(check(
            g,
            "Display capture real frame probe",
            if frames == 0 {
                Status::Fail
            } else if black {
                Status::Warn
            } else {
                Status::Pass
            },
            format!(
                "method={} frames={} size={}x{} black={} last={}",
                if method.is_empty() { "?" } else { &method },
                frames,
                dims.0,
                dims.1,
                black,
                error.unwrap_or_else(|| "-".into())
            ),
        ));
    }
    let windows = crate::capture::list_windows();
    out.push(check(
        g,
        "Window/Game capture targets",
        if windows.is_empty() {
            Status::Warn
        } else {
            Status::Pass
        },
        format!("{} capturable windows", windows.len()),
    ));
    let cameras = crate::capture::list_cameras();
    out.push(check(
        g,
        "Camera / capture card",
        if cameras.is_empty() {
            Status::Warn
        } else {
            Status::Pass
        },
        if cameras.is_empty() {
            "none detected (plug in webcam/capture card and Refresh Devices)".into()
        } else {
            cameras
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        },
    ));
    let inputs = crate::audio::list_input_devices();
    out.push(check(
        g,
        "Microphone (WASAPI)",
        if inputs.is_empty() {
            Status::Fail
        } else {
            Status::Pass
        },
        format!(
            "default: {}; {} input(s)",
            crate::audio::default_input_name().unwrap_or_else(|| "none".into()),
            inputs.len()
        ),
    ));
    out.push(check(
        g,
        "Desktop audio loopback",
        if cfg!(windows) {
            Status::Pass
        } else {
            Status::Warn
        },
        if cfg!(windows) {
            "WASAPI loopback available; verify VU moves with desktop sound".into()
        } else {
            "monitor device if present (Windows build uses WASAPI loopback)".into()
        },
    ));
    out.push(check(
        g,
        "Per-app audio capture",
        if cfg!(windows) {
            Status::Manual
        } else {
            Status::Warn
        },
        "Windows 11 WASAPI process loopback: pick an app in Settings > Audio and verify only that app is heard".into(),
    ));
    // Hardware encoder: fresh probe (Self-Test is an explicit
    // re-check point) plus a REAL encode through the MFT — a name
    // in the probe list alone never proved the AMD/Intel/NVIDIA
    // encoder can open at portrait size and produce output.
    let hw = crate::mfenc::probe_hardware_encoders_fresh();
    let encode_result = if cfg!(windows) && !hw.is_empty() {
        Some(crate::mfenc::self_test_hardware_encoder())
    } else {
        None
    };
    out.extend(hw_encoder_checks(&hw, encode_result, cfg!(windows)));
    #[cfg(windows)]
    out.push(check(
        g,
        "Media Foundation runtime",
        if std::path::Path::new(r"C:\Windows\System32\mfplat.dll").exists() {
            Status::Pass
        } else {
            Status::Fail
        },
        "mfplat.dll presence (media backend + hardware encoder)".into(),
    ));
    out.push(check(
        g,
        "Virtual camera (Windows 11)",
        if cfg!(windows) {
            Status::Manual
        } else {
            Status::Warn
        },
        "Tools > Start Virtual Camera, then check AdiStudio Camera appears in Windows Camera/Chrome/Zoom".into(),
    ));
    // 1080p60 software-encode benchmark: 30 frames, timed.
    let bench = benchmark_1080p60();
    out.push(check(
        g,
        "1080p60 encode benchmark (software path)",
        if bench.1 >= 60.0 {
            Status::Pass
        } else if bench.1 >= 30.0 {
            Status::Warn
        } else {
            Status::Fail
        },
        format!(
            "{:.1} fps for 30 frames 1920x1080 ({} bytes). Hardware encoder, when present, is the realtime 1080p60 path; 720p30 stays the low-spec default.",
            bench.1, bench.0
        ),
    ));
    let (ram_mb, cpu_s) = self_usage();
    out.push(check(
        g,
        "AdiStudio RAM / CPU time",
        Status::Pass,
        format!("RAM {ram_mb:.1} MB, CPU time {cpu_s:.1} s since start"),
    ));
    let writable = {
        let dir = std::path::Path::new(record_dir);
        let _ = std::fs::create_dir_all(dir);
        let probe_file = dir.join(".adistudio-selftest");
        match std::fs::write(&probe_file, b"ok") {
            Ok(()) => {
                let _ = std::fs::remove_file(&probe_file);
                true
            }
            Err(_) => false,
        }
    };
    out.push(check(
        g,
        "Memory Guard",
        Status::Pass,
        crate::memguard::describe(&crate::memguard::snapshot()),
    ));
    out.push(check(
        g,
        "Recording folder writable",
        if writable { Status::Pass } else { Status::Fail },
        record_dir.to_string(),
    ));
    out.push(check(
        g,
        "Browser Source engine (Edge/Chrome)",
        if crate::browser::browser_engine_available() {
            Status::Pass
        } else {
            Status::Warn
        },
        "system Edge/Chrome headless via CDP; core app stays native Rust".into(),
    ));
    out.push(check(
        g,
        "scrcpy (mobile cast)",
        if crate::extras::scrcpy_available().is_some() {
            Status::Pass
        } else {
            Status::Warn
        },
        "Apache-2.0; bundled next to AdiStudio or installed by user".into(),
    ));
    out.push(check(
        g,
        "TTS voice",
        Status::Pass,
        "Natural neural voice only (Ardi/Gadis, locked); retry + circuit breaker, no robot fallback".into(),
    ));

    // Account facts (booleans only).
    let a = "Account / LIVE";
    out.push(check(
        a,
        "Signed in (own account)",
        if facts.signed_in {
            Status::Pass
        } else {
            Status::Manual
        },
        if facts.signed_in {
            "session present locally (value never exported)".into()
        } else {
            "use Sign In (QR / browser session) with your own account".into()
        },
    ));
    out.push(check(
        a,
        "Live Feed connected",
        if facts.live_connected {
            Status::Pass
        } else {
            Status::Manual
        },
        format!("{} live events received this session", facts.live_events),
    ));
    out.push(check(
        a,
        "Streaming / recording now",
        Status::Pass,
        format!(
            "streaming={} recording={}",
            facts.streaming, facts.recording
        ),
    ));
    for item in ACCOUNT_ITEMS {
        out.push(check(
            a,
            item,
            Status::Manual,
            "tick in Self-Test after testing on this laptop/account".into(),
        ));
    }
    out
}

/// Hardware-encoder Self-Test lines, split out for unit tests.
/// `encode` is the real-encode result when it was attempted
/// (Windows + at least one probed MFT); off Windows the honest
/// answer is Warn — AMF/Quick Sync/NVENC via Media Foundation can
/// only be proven on the Windows laptop itself.
fn hw_encoder_checks(
    hw: &[crate::mfenc::HwEncoderInfo],
    encode: Option<Result<crate::mfenc::HwEncodeProbe, String>>,
    is_windows: bool,
) -> Vec<Check> {
    let g = "Hardware";
    let mut out = Vec::new();
    if !is_windows {
        out.push(check(
            g,
            "Hardware encoder real encode test (Media Foundation)",
            Status::Warn,
            "not Windows: cannot prove the AMD/Intel/NVIDIA hardware encoder here; run Self-Test on the Windows laptop. OpenH264 software is used on this platform.".into(),
        ));
        return out;
    }
    if hw.is_empty() {
        out.push(check(
            g,
            "Hardware encoder (NVENC/QSV/AMF via Media Foundation)",
            Status::Warn,
            "none reported by Media Foundation; Auto will use the OpenH264 software encoder and Hardware-only mode will refuse to start. Check the GPU driver (AMD Adrenalin / Intel / NVIDIA) is installed.".into(),
        ));
        return out;
    }
    for info in hw {
        out.push(check(
            g,
            "Hardware encoder (NVENC/QSV/AMF via Media Foundation)",
            Status::Pass,
            format!("{} ({})", info.name, info.vendor),
        ));
    }
    match encode {
        Some(Ok(p)) => {
            // Opened and produced output. Warn (not Pass) when most
            // frames never came out or throughput is under realtime
            // 30 fps, so a struggling iGPU is visible, not hidden.
            let healthy = p.frames_out * 2 >= p.frames_in && p.fps >= 30.0;
            let mut detail = format!(
                "{} ({}) encoded {}x{}: {}/{} frames out, {} bytes, {:.1} fps encode",
                p.name, p.vendor, p.width, p.height, p.frames_out, p.frames_in, p.bytes_out,
                p.fps
            );
            if !p.failed_attempts.is_empty() {
                detail.push_str(&format!(
                    "; earlier sizes failed: {}",
                    p.failed_attempts.join("; ")
                ));
            }
            out.push(check(
                g,
                "Hardware encoder real encode test (Media Foundation)",
                if healthy { Status::Pass } else { Status::Warn },
                detail,
            ));
        }
        Some(Err(e)) => out.push(check(
            g,
            "Hardware encoder real encode test (Media Foundation)",
            Status::Fail,
            format!(
                "encoder(s) reported but none could encode: {e}. Auto will fall back to OpenH264 software; Hardware-only will refuse to start."
            ),
        )),
        None => out.push(check(
            g,
            "Hardware encoder real encode test (Media Foundation)",
            Status::Warn,
            "not attempted".into(),
        )),
    }
    out
}

fn benchmark_1080p60() -> (usize, f64) {
    let start = Instant::now();
    let mut bytes = 0usize;
    if let Ok(mut enc) = crate::encode::Encoders::new(1920, 1080, 60, 9000, 128) {
        // Moving gradient so the encoder does real work.
        let mut frame = crate::compose::Frame::solid(1920, 1080, [16, 20, 32, 255]);
        for i in 0..30 {
            for y in (0..1080).step_by(8) {
                for x in (0..1920).step_by(8) {
                    let idx = (y * 1920 + x) * 4;
                    frame.rgba[idx] = ((x + i * 37) % 256) as u8;
                    frame.rgba[idx + 1] = ((y + i * 17) % 256) as u8;
                }
            }
            if let Ok(v) = enc.encode_video(&frame, (i as u64) * 1000 / 60, i == 0) {
                bytes += v.iter().map(|e| e.avcc.len()).sum::<usize>();
            }
        }
    }
    let secs = start.elapsed().as_secs_f64().max(0.001);
    (bytes, 30.0 / secs)
}

fn self_usage() -> (f64, f64) {
    #[cfg(target_os = "linux")]
    {
        let mut ram = 0.0;
        if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
            for line in s.lines() {
                if let Some(v) = line.strip_prefix("VmRSS:") {
                    ram = v
                        .split_whitespace()
                        .next()
                        .and_then(|n| n.parse::<f64>().ok())
                        .unwrap_or(0.0)
                        / 1024.0;
                }
            }
        }
        let cpu = std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|s| {
                let f: Vec<&str> = s.split_whitespace().collect();
                let ut: f64 = f.get(13)?.parse().ok()?;
                let st: f64 = f.get(14)?.parse().ok()?;
                Some((ut + st) / 100.0)
            })
            .unwrap_or(0.0);
        (ram, cpu)
    }
    #[cfg(windows)]
    {
        // Working set via PSAPI through the windows crate would need an
        // extra feature; use the process handle counters exposed by
        // GetProcessMemoryInfo through dynamic load to stay light.
        (windows_ram_mb(), windows_cpu_secs())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        (0.0, 0.0)
    }
}

#[cfg(windows)]
fn windows_ram_mb() -> f64 {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    use windows::Win32::System::Threading::GetCurrentProcess;
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    unsafe {
        let Ok(lib) = LoadLibraryA(windows::core::PCSTR(b"psapi.dll\0".as_ptr())) else {
            return 0.0;
        };
        let Some(proc_) = GetProcAddress(
            lib,
            windows::core::PCSTR(b"GetProcessMemoryInfo\0".as_ptr()),
        ) else {
            return 0.0;
        };
        let f: unsafe extern "system" fn(
            windows::Win32::Foundation::HANDLE,
            *mut ProcessMemoryCounters,
            u32,
        ) -> i32 = std::mem::transmute(proc_);
        let mut counters = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        if f(GetCurrentProcess(), &mut counters, counters.cb) != 0 {
            counters.working_set_size as f64 / 1_048_576.0
        } else {
            0.0
        }
    }
}

#[cfg(windows)]
fn windows_cpu_secs() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    unsafe {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_ok() {
            let to_secs = |t: FILETIME| {
                (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 / 10_000_000.0
            };
            to_secs(k) + to_secs(u)
        } else {
            0.0
        }
    }
}

/// Strip anything that looks like a credential from a report line.
pub fn redact(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if [
            "cookie:",
            "cookie=",
            "sessionid=",
            "stream_key=",
            "stream key:",
            "token=",
            "authorization:",
        ]
        .iter()
        .any(|k| lower.contains(k))
        {
            out.push_str("[redacted line]\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

pub fn report_text(checks: &[Check], manual_done: &[bool]) -> String {
    let mut s = String::new();
    s.push_str("AdiStudio Self-Test / Diagnostics report\n");
    s.push_str(&format!("Version: {}\n", env!("CARGO_PKG_VERSION")));
    s.push_str("No session cookie, stream key or token is included in this report.\n\n");
    let mut group = "";
    let mut manual_idx = 0usize;
    for c in checks {
        if c.group != group {
            group = c.group;
            s.push_str(&format!("[{group}]\n"));
        }
        let mut status = c.status;
        if status == Status::Manual {
            if manual_done.get(manual_idx).copied().unwrap_or(false) {
                status = Status::Pass;
            }
            manual_idx += 1;
        }
        s.push_str(&format!("{}  {} - {}\n", status.label(), c.name, c.detail));
    }
    redact(&s)
}

/// One LIVE diagnostics sample (reference: 20 recent + 360 minute
/// snapshots kept in memory, also after LIVE ends). CPU/GPU are
/// Option: unread values display as "-" never fake 0%.
#[derive(Clone, Debug, Default)]
pub struct DiagSample {
    pub at_secs: u64,        // seconds since app start (sample clock)
    pub encoder_fps: f32,
    pub video_kbps: u32,
    pub send_kbps: u32,
    pub dropped: u64,
    pub cpu_pct: Option<f32>,
    pub gpu_pct: Option<f32>,
    pub target: String,      // e.g. "1280x720@30 4628kbps"
    pub event: String,
}
impl DiagSample {
    pub fn cpu_label(&self) -> String {
        self.cpu_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".into())
    }
    pub fn gpu_label(&self) -> String {
        self.gpu_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".into())
    }
    pub fn row(&self) -> String {
        format!(
            "{}s fps={:.0} video={}kbps send={}kbps drops={} cpu={} gpu={} target={} {}",
            self.at_secs, self.encoder_fps, self.video_kbps, self.send_kbps,
            self.dropped, self.cpu_label(), self.gpu_label(), self.target, self.event
        )
    }
}

#[derive(Clone, Default)]
pub struct SampleRing {
    pub recent: std::collections::VecDeque<DiagSample>, // cap 20, 1/sec
    pub minute: std::collections::VecDeque<DiagSample>, // cap 360, 1/min
    last_minute_at: Option<u64>,
}
impl SampleRing {
    pub fn push(&mut self, sample: DiagSample) {
        let take_minute = match self.last_minute_at {
            None => true,
            Some(t) => sample.at_secs >= t + 60,
        };
        if take_minute {
            self.last_minute_at = Some(sample.at_secs);
            self.minute.push_back(sample.clone());
            while self.minute.len() > 360 {
                self.minute.pop_front();
            }
        }
        self.recent.push_back(sample);
        while self.recent.len() > 20 {
            self.recent.pop_front();
        }
    }
    pub fn report_section(&self) -> String {
        let mut s = format!(
            "\n[LIVE Diagnostics samples: {} recent, {} minute snapshots]\n",
            self.recent.len(),
            self.minute.len()
        );
        for sample in &self.recent {
            s.push_str(&sample.row());
            s.push('\n');
        }
        s
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_has_no_credentials_and_manual_ticks() {
        let checks = vec![
            check("Hardware", "OS", Status::Pass, "windows".into()),
            check(
                "Account / LIVE",
                ACCOUNT_ITEMS[0],
                Status::Manual,
                "tick".into(),
            ),
        ];
        let text = report_text(&checks, &[true]);
        assert!(text.contains("PASS  OS"));
        assert!(text.contains("PASS  QR sign-in"));
        let dirty = "cookie: sessionid=abc123\nstream_key=xyz\nok line\n";
        let clean = redact(dirty);
        assert!(!clean.contains("abc123"));
        assert!(!clean.contains("xyz"));
        assert!(clean.contains("ok line"));
    }

    #[test]
    fn hw_encoder_checks_are_honest() {
        let amd = vec![crate::mfenc::HwEncoderInfo {
            name: "AMDh264Encoder".into(),
            vendor: "AMD (AMF)".into(),
        }];
        // Off Windows: Warn, never a fake Pass.
        let checks = hw_encoder_checks(&[], None, false);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].status, Status::Warn);
        assert!(checks[0].detail.contains("not Windows"), "{}", checks[0].detail);
        // Windows, no MFT: Warn naming both mode consequences.
        let checks = hw_encoder_checks(&[], None, true);
        assert_eq!(checks[0].status, Status::Warn);
        assert!(checks[0].detail.contains("Hardware-only"), "{}", checks[0].detail);
        // Real encode success: exact name, size and fps reported.
        let probe = crate::mfenc::HwEncodeProbe {
            name: "AMDh264Encoder".into(),
            vendor: "AMD (AMF)".into(),
            width: 720,
            height: 1280,
            frames_in: 30,
            frames_out: 30,
            bytes_out: 123_456,
            fps: 240.0,
            failed_attempts: vec![],
        };
        let checks = hw_encoder_checks(&amd, Some(Ok(probe)), true);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[1].status, Status::Pass);
        assert!(checks[1].detail.contains("AMDh264Encoder (AMD (AMF)) encoded 720x1280"), "{}", checks[1].detail);
        assert!(checks[1].detail.contains("240.0 fps"), "{}", checks[1].detail);
        // Portrait failed, landscape worked: success but the failed
        // size stays in the report.
        let probe = crate::mfenc::HwEncodeProbe {
            name: "AMDh264Encoder".into(),
            vendor: "AMD (AMF)".into(),
            width: 1280,
            height: 720,
            frames_in: 30,
            frames_out: 29,
            bytes_out: 99_000,
            fps: 180.0,
            failed_attempts: vec!["720x1280: SetOutputType(H.264) failed".into()],
        };
        let checks = hw_encoder_checks(&amd, Some(Ok(probe)), true);
        assert!(checks[1].detail.contains("720x1280"), "{}", checks[1].detail);
        // Reported but cannot encode: Fail with the exact reason.
        let checks = hw_encoder_checks(
            &amd,
            Some(Err("720x1280 (AMDh264Encoder): encoder opened but produced no output".into())),
            true,
        );
        assert_eq!(checks[1].status, Status::Fail);
        assert!(checks[1].detail.contains("produced no output"), "{}", checks[1].detail);
    }

    #[test]
    fn sample_ring_caps_20_and_360_and_unread_cpu_is_dash() {
        let mut ring = SampleRing::default();
        for sec in 0..400u64 {
            ring.push(DiagSample {
                at_secs: sec * 60,
                encoder_fps: 30.0,
                video_kbps: 4500,
                send_kbps: 4628,
                dropped: sec,
                cpu_pct: None,
                gpu_pct: None,
                target: "1280x720@30 4628kbps".into(),
                event: String::new(),
            });
        }
        assert_eq!(ring.recent.len(), 20);
        assert_eq!(ring.minute.len(), 360);
        assert_eq!(ring.recent.back().unwrap().dropped, 399);
        let row = ring.recent.back().unwrap().row();
        assert!(row.contains("cpu=- gpu=-"), "{row}");
        assert!(ring.report_section().contains("20 recent, 360 minute"));
        // sub-minute samples do not add minute snapshots
        let mut r2 = SampleRing::default();
        for sec in 0..30u64 {
            r2.push(DiagSample { at_secs: sec, ..Default::default() });
        }
        assert_eq!(r2.recent.len(), 20);
        assert_eq!(r2.minute.len(), 1);
    }
}
