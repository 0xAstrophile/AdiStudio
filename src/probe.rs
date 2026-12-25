//! Real hardware probe: OS, CPU, displays, windows, cameras, audio
//! devices, encoder availability.

use crate::{audio, capture};

pub struct Probe {
    pub lines: Vec<(String, String)>,
}

pub fn run() -> Probe {
    let mut lines = Vec::new();
    lines.push(("OS".into(), std::env::consts::OS.to_string()));
    lines.push(("Architecture".into(), std::env::consts::ARCH.to_string()));
    lines.push((
        "CPU threads".into(),
        std::thread::available_parallelism()
            .map(|n| n.get().to_string())
            .unwrap_or_else(|_| "unknown".into()),
    ));
    let monitors = capture::list_monitors();
    lines.push((
        "Displays".into(),
        if monitors.is_empty() {
            "none detected".into()
        } else {
            monitors
                .iter()
                .map(|m| m.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        },
    ));
    let windows = capture::list_windows();
    lines.push(("Capturable windows".into(), windows.len().to_string()));
    let cameras = capture::list_cameras();
    lines.push((
        "Cameras".into(),
        if cameras.is_empty() {
            "none detected".into()
        } else {
            cameras
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        },
    ));
    let inputs = audio::list_input_devices();
    lines.push((
        "Audio inputs".into(),
        if inputs.is_empty() {
            "none detected".into()
        } else {
            inputs.join(", ")
        },
    ));
    lines.push((
        "Default microphone".into(),
        audio::default_input_name().unwrap_or_else(|| "none".into()),
    ));
    lines.push((
        "Desktop audio".into(),
        if cfg!(windows) {
            "WASAPI loopback".into()
        } else {
            "monitor device (if present)".into()
        },
    ));
    // encoder self-test: actually encode one frame
    let encoder_status = match crate::encode::Encoders::new(320, 240, 30, 1000, 128) {
        Ok(mut enc) => {
            let frame = crate::compose::Frame::solid(320, 240, [20, 20, 40, 255]);
            match enc.encode_video(&frame, 0, true) {
                Ok(v) if !v.is_empty() => "OpenH264 H.264 + AAC-LC ready".to_string(),
                Ok(_) => "encoder produced no frame".to_string(),
                Err(e) => format!("encoder error: {e}"),
            }
        }
        Err(e) => format!("encoder unavailable: {e}"),
    };
    lines.push(("Encoder".into(), encoder_status));
    #[cfg(windows)]
    {
        let mf = std::path::Path::new("C:\\Windows\\System32\\mfplat.dll").exists();
        lines.push((
            "Media Foundation".into(),
            if mf {
                "present".into()
            } else {
                "not found".into()
            },
        ));
    }
    Probe { lines }
}
