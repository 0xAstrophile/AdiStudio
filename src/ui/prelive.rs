//! Pre-LIVE checklist (Ximena 2026-12-26): mic audible, camera
//! showing, login/stream key ready, internet reachable. Pure check
//! assembly is unit-tested; the dialog lives in main.rs for now.

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub ok: bool,
    /// Still being checked (async internet probe): the dialog shows
    /// "…" instead of ✗ and it does not count as a failure yet.
    pub pending: bool,
    pub label_en: &'static str,
    pub label_id: &'static str,
    pub detail: String,
    pub detail_id: &'static str,
}

pub fn checks(
    mic_running: bool,
    mic_signal_recent: bool,
    mic_error: Option<&str>,
    camera_present: bool,
    camera_frame: bool,
    login_or_key_ready: bool,
    // None = internet check still running.
    net_ok: Option<bool>,
) -> Vec<Check> {
    vec![
        Check {
            ok: mic_running && mic_error.is_none() && mic_signal_recent,
            pending: false,
            label_en: "Microphone audible",
            label_id: "Mic bersuara",
            detail: match mic_error {
                Some(_) => "mic error".into(),
                None if !mic_running => "mic not running".into(),
                None if !mic_signal_recent => "no signal yet - speak to test".into(),
                None => "signal OK".into(),
            },
            detail_id: match mic_error {
                Some(_) => "mic bermasalah",
                None if !mic_running => "mic belum jalan",
                None if !mic_signal_recent => "belum ada sinyal - coba bicara",
                None => "sinyal OK",
            },
        },
        Check {
            ok: !camera_present || camera_frame,
            pending: false,
            label_en: "Camera showing",
            label_id: "Kamera tampil",
            detail: if !camera_present {
                "no camera source in scene".into()
            } else if camera_frame {
                "frame OK".into()
            } else {
                "camera source has no frame yet".into()
            },
            detail_id: if !camera_present {
                "tidak ada sumber kamera di scene"
            } else if camera_frame {
                "frame OK"
            } else {
                "sumber kamera belum ada frame"
            },
        },
        Check {
            ok: login_or_key_ready,
            pending: false,
            label_en: "Login / stream key ready",
            label_id: "Login / stream key siap",
            detail: if login_or_key_ready {
                "ready".into()
            } else {
                "sign in or create LIVE room first".into()
            },
            detail_id: if login_or_key_ready {
                "siap"
            } else {
                "masuk atau buat room LIVE dulu"
            },
        },
        Check {
            ok: net_ok == Some(true),
            pending: net_ok.is_none(),
            label_en: "Internet reachable",
            label_id: "Internet terhubung",
            detail: match net_ok {
                None => "Checking internet...".into(),
                Some(true) => "RTMP host reachable".into(),
                Some(false) => "could not reach RTMP host".into(),
            },
            detail_id: match net_ok {
                None => "Mengecek internet...",
                Some(true) => "host RTMP terjangkau",
                Some(false) => "host RTMP tidak terjangkau",
            },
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
        let c = checks(true, true, None, true, true, true, Some(true));
        assert!(c.iter().all(|x| x.ok && !x.pending));
        let c = checks(false, false, Some("mic_not_found"), true, false, false, Some(false));
        assert!(c.iter().all(|x| !x.ok && !x.pending));
        // No camera source is not a failure (game/AI scenes).
        let c = checks(true, true, None, false, false, true, Some(true));
        assert!(c[1].ok);
        assert!(!net_reachable(""));
    }
    #[test]
    fn prelive_details_bilingual_and_net_pending() {
        // Every detail has an Indonesian twin, in both states.
        for c in checks(false, false, None, true, false, false, Some(false)) {
            assert!(!c.detail.is_empty() && !c.detail_id.is_empty(), "{c:?}");
        }
        for c in checks(true, true, None, true, true, true, Some(true)) {
            assert!(!c.detail.is_empty() && !c.detail_id.is_empty(), "{c:?}");
        }
        // Internet check still running: pending, not a ✗ failure.
        let c = checks(true, true, None, true, true, true, None);
        assert!(c[3].pending && !c[3].ok);
        assert_eq!(c[3].detail, "Checking internet...");
        assert_eq!(c[3].detail_id, "Mengecek internet...");
        assert!(c[..3].iter().all(|x| x.ok && !x.pending));
    }
}
