//! AdiStudio LIVE core engine component (1.0.51).
//!
//! The Setup component "TikTok LIVE core engine (AdiStudio
//! native)" installs `AdiStudio-LiveCore.exe` beside AdiStudio
//! (the portable zip ships it too). It is AdiStudio's own
//! clean-room engine helper -- never ByteDance's proprietary
//! MediaSDK, which AdiStudio does not bundle or download.
//! The helper owns the pre-LIVE push-endpoint probe; room
//! creation, heartbeat, RTMP publish verdict, virtual camera
//! and every existing LIVE method (1 automatic, 2 official
//! LIVE Studio + virtual camera, 3 manual RTMP) stay exactly
//! as before. If the helper is missing (component unchecked
//! at install time), the previous in-app probe runs instead,
//! so nothing breaks.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const HELPER_NAME: &str = if cfg!(windows) {
    "AdiStudio-LiveCore.exe"
} else {
    "AdiStudio-LiveCore"
};

/// Helper beside the running AdiStudio executable.
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join(HELPER_NAME))
}

pub fn is_installed() -> bool {
    helper_path().map(|p| p.is_file()).unwrap_or(false)
}

/// `rtmp://host[:port]/app/key` -> `rtmp://host[:port]`.
/// The stream key must never reach the helper's command line
/// (visible in process lists) or its report.
pub fn sanitize_push_endpoint(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = if let Some(r) = url.strip_prefix("rtmps://") {
        ("rtmps", r)
    } else if let Some(r) = url.strip_prefix("rtmp://") {
        ("rtmp", r)
    } else {
        return None;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub version: String,
    pub protocol: u32,
    pub push_host: String,
    /// None = no endpoint was given to probe.
    pub push_reachable: Option<bool>,
    pub latency_ms: Option<u64>,
}

pub fn parse_report(stdout: &str) -> Result<Report, String> {
    let mut engine_ok = false;
    let mut version = String::new();
    let mut protocol = 0u32;
    let mut push_host = String::new();
    let mut push_reachable = None;
    let mut latency_ms = None;
    for line in stdout.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "engine" => engine_ok = value.trim() == "adistudio-livecore",
            "version" => version = value.trim().to_string(),
            "protocol" => protocol = value.trim().parse().unwrap_or(0),
            "push_host" => push_host = value.trim().to_string(),
            "push_reachable" => {
                push_reachable = match value.trim() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                }
            }
            "latency_ms" => latency_ms = value.trim().parse().ok(),
            _ => {}
        }
    }
    if !engine_ok || protocol == 0 {
        return Err(
            "LIVE core engine answered with an unknown protocol; reinstall AdiStudio with the core engine component checked."
                .into(),
        );
    }
    Ok(Report {
        version,
        protocol,
        push_host,
        push_reachable,
        latency_ms,
    })
}

/// Run the helper's self-test against the push endpoint in
/// `rtmp_url` (sanitized first; the key never leaves this
/// process). Hard 3 s cap: a hung helper is killed, never
/// allowed to hang Go LIVE.
pub fn check(rtmp_url: &str) -> Result<Report, String> {
    let path = helper_path()
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            "LIVE core engine is not installed (Setup component unchecked). Existing LIVE methods still work; reinstall with \"TikTok LIVE core engine\" checked to add it."
                .to_string()
        })?;
    let mut cmd = Command::new(&path);
    cmd.arg("--self-test");
    if let Some(endpoint) = sanitize_push_endpoint(rtmp_url) {
        cmd.arg(endpoint);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("LIVE core engine could not start: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(
                        "LIVE core engine self-test timed out; existing LIVE methods still work."
                            .into(),
                    );
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(format!("LIVE core engine check failed: {e}")),
        }
    }
    let mut stdout = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    parse_report(&stdout)
}

/// Pre-LIVE push probe through the core engine when installed,
/// falling back to the previous in-app probe when it is not.
/// Returns None only when neither could decide (no endpoint).
pub fn push_reachable(rtmp_url: &str) -> bool {
    match check(rtmp_url) {
        Ok(report) => match report.push_reachable {
            Some(ok) => ok,
            None => crate::ui::prelive::net_reachable(rtmp_url),
        },
        Err(_) => crate::ui::prelive::net_reachable(rtmp_url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_never_carries_the_key() {
        assert_eq!(
            sanitize_push_endpoint("rtmp://push.example.com/stage/SECRETKEY"),
            Some("rtmp://push.example.com".into())
        );
        assert_eq!(
            sanitize_push_endpoint("rtmps://user:pass@push.example.com:443/live/k"),
            Some("rtmps://push.example.com:443".into())
        );
        assert_eq!(sanitize_push_endpoint("https://example.com"), None);
        assert_eq!(sanitize_push_endpoint(""), None);
    }

    #[test]
    fn report_parse_roundtrip_and_rejects_foreign() {
        let ok = parse_report(
            "engine=adistudio-livecore\nversion=1.0.51\nprotocol=1\npush_host=push.example.com\npush_reachable=true\nlatency_ms=42\n",
        )
        .unwrap();
        assert_eq!(ok.version, "1.0.51");
        assert_eq!(ok.push_reachable, Some(true));
        assert_eq!(ok.latency_ms, Some(42));
        let unknown = parse_report(
            "engine=adistudio-livecore\nversion=1.0.51\nprotocol=1\npush_host=\npush_reachable=unknown\nlatency_ms=\n",
        )
        .unwrap();
        assert_eq!(unknown.push_reachable, None);
        assert!(parse_report("engine=mediasdk\nprotocol=1\n").is_err());
        assert!(parse_report("").is_err());
    }
}
