//! Pre-LIVE checklist (Ximena 2026-12-26): mic audible, camera
//! showing, login/stream key ready, internet reachable. Pure check
//! assembly is unit-tested; the dialog lives in main.rs for now.

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub label_en: &'static str,
    pub label_id: &'static str,
    pub detail: String,
}

pub fn checks(
    mic_running: bool,
    mic_signal_recent: bool,
    mic_error: Option<&str>,
    camera_present: bool,
    camera_frame: bool,
    login_or_key_ready: bool,
    net_ok: bool,
) -> Vec<Check> {
    vec![
        Check {
            ok: mic_running && mic_error.is_none() && mic_signal_recent,
            label_en: "Microphone audible",
            label_id: "Mic bersuara",
            detail: match mic_error {
                Some(_) => "mic error".into(),
                None if !mic_running => "mic not running".into(),
                None if !mic_signal_recent => "no signal yet - speak to test".into(),
                None => "signal OK".into(),
            },
        },
        Check {
            ok: !camera_present || camera_frame,
            label_en: "Camera showing",
            label_id: "Kamera tampil",
            detail: if !camera_present {
                "no camera source in scene".into()
            } else if camera_frame {
                "frame OK".into()
            } else {
                "camera source has no frame yet".into()
            },
        },
        Check {
            ok: login_or_key_ready,
            label_en: "Login / stream key ready",
            label_id: "Login / stream key siap",
            detail: if login_or_key_ready { "ready".into() } else { "sign in or create LIVE room first".into() },
        },
        Check {
            ok: net_ok,
            label_en: "Internet reachable",
            label_id: "Internet terhubung",
            detail: if net_ok { "RTMP host reachable".into() } else { "could not reach RTMP host".into() },
        },
    ]
}

/// Quick TCP reachability of the RTMP host (800 ms cap so the UI
/// never hangs on a dead network).
pub fn net_reachable(rtmp_url: &str) -> bool {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let hostport = rtmp_url
        .trim()
        .trim_start_matches("rtmps://")
        .trim_start_matches("rtmp://")
        .split('/')
        .next()
        .unwrap_or("");
    if hostport.is_empty() {
        return false;
    }
    let addr = if hostport.contains(':') {
        hostport.to_string()
    } else {
        format!("{hostport}:1935")
    };
    match std::net::ToSocketAddrs::to_socket_addrs(&addr.as_str()) {
        Ok(mut addrs) => addrs.any(|a| {
            std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(800)).is_ok()
        }),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prelive_checks_flag_problems() {
        let c = checks(true, true, None, true, true, true, true);
        assert!(c.iter().all(|x| x.ok));
        let c = checks(false, false, Some("mic_not_found"), true, false, false, false);
        assert!(c.iter().all(|x| !x.ok));
        // No camera source is not a failure (game/AI scenes).
        let c = checks(true, true, None, false, false, true, true);
        assert!(c[1].ok);
        assert!(!net_reachable(""));
    }
}
