//! Windows Media Foundation hardware H.264 encoder (NVENC / Quick Sync /
//! AMF and any other hardware MFT Windows exposes), with an honest
//! fallback contract: every failure is a descriptive `Err`, never a
//! silent software encode. The caller is expected to fall back to the
//! OpenH264 encoder in [`crate::encode`] when [`MfH264Encoder::new`]
//! fails or [`probe_hardware_encoders`] returns an empty list.
//!
//! Only hardware MFTs are enumerated (`MFT_ENUM_FLAG_HARDWARE`), so the
//! Microsoft software H.264 encoder MFT is never picked up here —
//! OpenH264 already covers software encoding with known behaviour.
//!
//! Input is tightly packed NV12 (`width * height * 3 / 2` bytes, stride
//! == width). Output samples are AVCC (length-prefixed NAL units) in
//! [`crate::encode::EncodedVideo`], converted from the Annex-B stream
//! the MFT produces via [`crate::mp4::annexb_to_avcc`]; SPS/PPS are
//! cached from the in-band keyframe and/or the output type's
//! `MF_MT_MPEG_SEQUENCE_HEADER`.
//!
//! Threading: on Windows the encoder initializes COM as MTA on the
//! creating thread and is `!Send` (the COM interfaces are). Create it
//! and use it on the same thread — the engine thread that owns the
//! other encoders is the natural home. [`probe_hardware_encoders`] is
//! self-contained and may be called from any thread.
//!
//! Extra `windows` crate features required beyond the ones already in
//! Cargo.toml: `Win32_System_Variant` and `Win32_System_Ole` (the
//! `ICodecAPI::SetValue` binding is cfg-gated on
//! `Win32_System_Com` + `Win32_System_Ole` + `Win32_System_Variant`).
//!
//! On non-Windows targets this module is a stub: probing returns an
//! empty list and construction returns an explanatory `Err`.

use crate::encode::EncodedVideo;

/// One hardware H.264 encoder MFT found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwEncoderInfo {
    /// MFT friendly name, e.g. "NVIDIA H.264 Encoder MFT".
    pub name: String,
    /// Vendor guessed from the friendly name, e.g. "NVIDIA (NVENC)",
    /// "Intel (Quick Sync)", "AMD (AMF)", or "Hardware" when unknown.
    pub vendor: String,
}

/// Cached probe result. Enumerating MFTs initializes COM + Media
/// Foundation and walks the driver store; doing that on every UI
/// repaint (the old Settings behaviour) burned CPU on exactly the
/// low-spec laptops this app targets. The hardware set does not
/// change while the app runs, so probe once and cache; the only
/// refresh points are explicit: [`probe_hardware_encoders_fresh`]
/// (Settings Refresh button, Self-Test) and a real encoder open,
/// which re-enumerates anyway and stores what it saw.
static PROBE_CACHE: std::sync::Mutex<Option<Vec<HwEncoderInfo>>> =
    std::sync::Mutex::new(None);

fn cached_probe(
    cache: &std::sync::Mutex<Option<Vec<HwEncoderInfo>>>,
    probe_fn: impl FnOnce() -> Vec<HwEncoderInfo>,
) -> Vec<HwEncoderInfo> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = guard.as_ref() {
        return hit.clone();
    }
    let fresh = probe_fn();
    *guard = Some(fresh.clone());
    fresh
}

fn store_probe_cache(
    cache: &std::sync::Mutex<Option<Vec<HwEncoderInfo>>>,
    infos: Vec<HwEncoderInfo>,
) -> Vec<HwEncoderInfo> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(infos.clone());
    infos
}

/// List the hardware H.264 encoder MFTs Windows reports, in Media
/// Foundation's preference order (`MFT_ENUM_FLAG_SORTANDFILTER`).
/// Empty on non-Windows, when Media Foundation is unavailable, or when
/// the machine has no hardware H.264 encoder.
///
/// Cached after the first call (see `PROBE_CACHE`): safe and cheap to
/// call from UI repaint code. Use [`probe_hardware_encoders_fresh`]
/// when the user explicitly asks to re-check (e.g. after installing
/// a GPU driver without restarting AdiStudio).
pub fn probe_hardware_encoders() -> Vec<HwEncoderInfo> {
    cached_probe(&PROBE_CACHE, imp::probe)
}

/// Re-enumerate hardware encoders now and replace the cached result.
pub fn probe_hardware_encoders_fresh() -> Vec<HwEncoderInfo> {
    store_probe_cache(&PROBE_CACHE, imp::probe())
}

/// Record what a real encoder open enumerated, so Settings never
/// shows a stale list after an output start proved otherwise.
pub(crate) fn note_enumerated_encoders(infos: Vec<HwEncoderInfo>) {
    store_probe_cache(&PROBE_CACHE, infos);
}

/// A live hardware H.264 encoder. See the module docs for the
/// threading and fallback contract.
pub struct MfH264Encoder {
    imp: imp::Encoder,
}

impl MfH264Encoder {
    /// Open the best available hardware H.264 encoder for
    /// `width`x`height` at `fps` and `bitrate_kbps`.
    ///
    /// `prefer_name` optionally names a preferred encoder (matched
    /// case-insensitively as a substring of the friendly name, e.g.
    /// "NVIDIA"); it is tried first, then the remaining hardware
    /// encoders in Media Foundation's order. Returns `Err` with every
    /// candidate's failure reason when none can be configured — the
    /// caller should then fall back to OpenH264.
    pub fn new(
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        prefer_name: Option<&str>,
    ) -> Result<Self, String> {
        imp::Encoder::new(width, height, fps, bitrate_kbps, prefer_name).map(|imp| Self { imp })
    }

    /// Encode one tightly packed NV12 frame (`width * height * 3 / 2`
    /// bytes). `force_key` asks the encoder for an IDR on this frame
    /// (best effort, via `CODECAPI_AVEncVideoForceKeyFrame`).
    ///
    /// Hardware MFTs are asynchronous and may buffer a frame, so a call
    /// can legitimately return zero samples (especially the first) and
    /// output can lag input by a frame; each returned sample carries
    /// the PTS the encoder stamped on it.
    pub fn encode_nv12(
        &mut self,
        nv12: &[u8],
        pts_ms: u64,
        force_key: bool,
    ) -> Result<Vec<EncodedVideo>, String> {
        self.imp.encode_nv12(nv12, pts_ms, force_key)
    }

    /// Flush any frames still buffered inside the encoder (end of
    /// stream). After draining, the encoder should not be fed again.
    pub fn drain(&mut self) -> Result<Vec<EncodedVideo>, String> {
        self.imp.drain()
    }

    /// Friendly name of the encoder MFT actually in use.
    pub fn name(&self) -> &str {
        self.imp.name()
    }

    /// Input frames dropped because the hardware encoder could
    /// not accept them fast enough (queue full). Dropping a
    /// video frame keeps LIVE realtime; erroring here used to
    /// flip Auto mode to the software encoder mid-LIVE.
    pub fn dropped_input(&self) -> u64 {
        self.imp.dropped_input()
    }
}

/// Vendor label guessed from an MFT friendly name.
///
/// Real-world AMD names seen in the wild include `AMDh264Encoder`
/// (no spaces, older AMF MFT), `AMD H.264 Encoder MFT`, and
/// `Radeon ...` variants; all must classify as AMD so a Ryzen/Vega
/// laptop is never reported as a mystery "Hardware" encoder. The
/// check is substring-based on the lowercased name, so the spaceless
/// form matches via `amd`.
pub(crate) fn vendor_from_name(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("nvidia") || n.contains("nvenc") {
        "NVIDIA (NVENC)"
    } else if n.contains("intel")
        || n.contains("quicksync")
        || n.contains("quick sync")
        || n.contains("qsv")
    {
        "Intel (Quick Sync)"
    } else if n.contains("amd")
        || n.contains("radeon")
        || n.contains("amf")
        || n.contains("vega")
        || n.contains("ryzen")
        || n.contains("advanced micro")
    {
        "AMD (AMF)"
    } else if n.contains("qualcomm") || n.contains("snapdragon") {
        "Qualcomm"
    } else {
        "Hardware"
    }
}

/// Pack two u32s into the u64 MF attributes expect (frame size/rate).
pub(crate) fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// Extract SPS/PPS from an `MF_MT_MPEG_SEQUENCE_HEADER` blob, which
/// encoders provide either as Annex-B or as an avcC record.
pub(crate) fn parse_sequence_header(blob: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let (_, sps, pps, _) = crate::mp4::annexb_to_avcc(blob);
    if sps.is_some() || pps.is_some() {
        return (sps, pps);
    }
    if blob.len() >= 8 && blob[0] == 1 && blob[4] & 0xFC == 0xFC {
        let sps_len = u16::from_be_bytes([blob[6], blob[7]]) as usize;
        let sps_end = 8 + sps_len;
        if sps_len > 0 && blob.len() > sps_end + 3 {
            let sps = blob[8..sps_end].to_vec();
            let pps_len = u16::from_be_bytes([blob[sps_end + 1], blob[sps_end + 2]]) as usize;
            let pps_start = sps_end + 3;
            if pps_len > 0 && blob.len() >= pps_start + pps_len {
                return (
                    Some(sps),
                    Some(blob[pps_start..pps_start + pps_len].to_vec()),
                );
            }
            return (Some(sps), None);
        }
    }
    (None, None)
}

/// What the configured encoder preference will actually do on this
/// machine, for honest Settings labelling. The three modes differ
/// when no hardware encoder exists, and the label must say so:
/// Auto falls back to software, Hardware-only fails to start (it
/// must never be labelled as if software were "selected").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EncoderChoice<'a> {
    /// A hardware MFT will be tried first (Media Foundation order;
    /// on a single-GPU laptop such as Ryzen/Vega that is the AMD
    /// MFT). Opening can still fail per-size, which Auto then
    /// reports as a software fallback with the exact reason.
    Hardware(&'a HwEncoderInfo),
    /// Software mode: OpenH264 only, hardware never probed.
    Software,
    /// Auto mode with no hardware encoder: OpenH264 fallback.
    AutoSoftwareFallback,
    /// Hardware-only mode with no hardware encoder: output will
    /// refuse to start until the user picks Auto or Software.
    HardwareUnavailable,
}

/// Resolve `Profile::encoder_pref` ("auto" | "hardware" | "software",
/// same forgiving parse as `engine::EncoderPref`) against the probed
/// hardware list.
pub(crate) fn choose_encoder<'a>(encoder_pref: &str, hw: &'a [HwEncoderInfo]) -> EncoderChoice<'a> {
    match encoder_pref.trim().to_ascii_lowercase().as_str() {
        "software" | "sw" | "openh264" => EncoderChoice::Software,
        "hardware" | "hw" | "mf" => match hw.first() {
            Some(first) => EncoderChoice::Hardware(first),
            None => EncoderChoice::HardwareUnavailable,
        },
        // "auto" and anything unrecognised (legacy/hand-edited).
        _ => match hw.first() {
            Some(first) => EncoderChoice::Hardware(first),
            None => EncoderChoice::AutoSoftwareFallback,
        },
    }
}

/// One synthetic NV12 frame (moving luma gradient + flat chroma) for
/// the hardware self-test: real motion so the encoder does real work,
/// deterministic so results are comparable between runs.
pub(crate) fn synthetic_nv12(width: u32, height: u32, frame_index: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut nv12 = vec![128u8; w * h * 3 / 2];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            nv12[row + x] = ((x + y + frame_index as usize * 7) % 256) as u8;
        }
    }
    nv12
}

/// Result of a real hardware-encode self-test (opened the MFT and
/// encoded synthetic frames through it — not just a name probe).
#[derive(Debug, Clone)]
pub struct HwEncodeProbe {
    /// Exact MFT friendly name that encoded, e.g. "AMDh264Encoder".
    pub name: String,
    pub vendor: String,
    pub width: u32,
    pub height: u32,
    pub frames_in: u32,
    pub frames_out: u32,
    pub bytes_out: usize,
    /// Wall-clock encode throughput (frames submitted / elapsed).
    pub fps: f64,
    /// Sizes that failed before the one that worked (empty when the
    /// first, portrait 720x1280, size worked). Kept so a portrait
    /// failure on the user's GPU is reported, not hidden by a
    /// landscape success.
    pub failed_attempts: Vec<String>,
}

/// Really open a hardware encoder and encode synthetic NV12 frames.
///
/// Tries the app's portrait output size first (720x1280), then
/// 1280x720 and 640x480, because some iGPU MFTs reject portrait or
/// large frames while accepting landscape. Success requires at
/// least one output sample after draining; an encoder that opens
/// but produces nothing is an `Err` with that exact fact. On
/// non-Windows this is an honest `Err` — Media Foundation/AMF can
/// only be proven on the Windows laptop itself.
pub fn self_test_hardware_encoder() -> Result<HwEncodeProbe, String> {
    #[cfg(not(windows))]
    {
        Err(
            "not Windows: Media Foundation hardware encoding cannot be tested here; \
             run Self-Test on the Windows laptop to prove the AMD/Intel/NVIDIA encoder"
                .to_string(),
        )
    }
    #[cfg(windows)]
    {
        // 60 frames: 30 was too short to separate encoder
        // start-up latency from steady-state throughput.
        const FRAMES: u32 = 60;
        let mut failed_attempts: Vec<String> = Vec::new();
        for (width, height) in [(720u32, 1280u32), (1280, 720), (640, 480)] {
            // The real LIVE rate (720p30 safe bitrate), not the
            // old 4500 kbps default.
            let mut enc = match MfH264Encoder::new(width, height, 30, 2500, None) {
                Ok(enc) => enc,
                Err(e) => {
                    failed_attempts.push(format!("{width}x{height}: {e}"));
                    continue;
                }
            };
            let name = enc.name().to_string();
            // Pre-generate the synthetic frames BEFORE timing:
            // generating a 720x1280 gradient per frame inside
            // the timed loop charged CPU frame synthesis to the
            // hardware encoder (part of the 24 fps reading on
            // Ximena's Ryzen 3 laptop).
            let frames: Vec<Vec<u8>> =
                (0..FRAMES).map(|i| synthetic_nv12(width, height, i)).collect();
            let started = std::time::Instant::now();
            let mut frames_out = 0u32;
            let mut bytes_out = 0usize;
            let mut encode_err: Option<String> = None;
            for (i, frame) in frames.iter().enumerate() {
                match enc.encode_nv12(frame, (i as u64) * 1000 / 30, i == 0) {
                    Ok(samples) => {
                        frames_out += samples.len() as u32;
                        bytes_out += samples.iter().map(|s| s.avcc.len()).sum::<usize>();
                    }
                    Err(e) => {
                        encode_err = Some(e);
                        break;
                    }
                }
            }
            if encode_err.is_none() {
                match enc.drain() {
                    Ok(samples) => {
                        frames_out += samples.len() as u32;
                        bytes_out += samples.iter().map(|s| s.avcc.len()).sum::<usize>();
                    }
                    Err(e) => encode_err = Some(format!("drain: {e}")),
                }
            }
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            if let Some(e) = encode_err {
                failed_attempts.push(format!("{width}x{height} ({name}): {e}"));
                continue;
            }
            if frames_out == 0 {
                failed_attempts.push(format!(
                    "{width}x{height} ({name}): encoder opened but produced no output \
                     for {FRAMES} frames"
                ));
                continue;
            }
            return Ok(HwEncodeProbe {
                vendor: vendor_from_name(&name).to_string(),
                name,
                width,
                height,
                frames_in: FRAMES,
                frames_out,
                bytes_out,
                fps: FRAMES as f64 / elapsed,
                failed_attempts,
            });
        }
        Err(format!(
            "no hardware encoder could encode ({})",
            failed_attempts.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mf_transform_logic() {
        assert_eq!(pack_u32_pair(1920, 1080), (1920u64 << 32) | 1080);
        assert_eq!(pack_u32_pair(60, 1), (60u64 << 32) | 1);
        assert_eq!(
            vendor_from_name("NVIDIA H.264 Encoder MFT"),
            "NVIDIA (NVENC)"
        );
        assert_eq!(
            vendor_from_name("Intel Quick Sync H.264"),
            "Intel (Quick Sync)"
        );
        assert_eq!(vendor_from_name("AMD AMF H264"), "AMD (AMF)");
        // Real AMD MFT friendly names, incl. the spaceless AMF one a
        // Ryzen/Vega laptop reports.
        assert_eq!(vendor_from_name("AMDh264Encoder"), "AMD (AMF)");
        assert_eq!(vendor_from_name("AMD H.264 Encoder MFT"), "AMD (AMF)");
        assert_eq!(
            vendor_from_name("Radeon RX Vega H.264 Encoder"),
            "AMD (AMF)"
        );
        assert_eq!(
            vendor_from_name("Intel(R) Quick Sync Video H.264 Encoder MFT"),
            "Intel (Quick Sync)"
        );
        assert_eq!(vendor_from_name("Snapdragon H.264 Encoder"), "Qualcomm");
        assert_eq!(vendor_from_name("Some Encoder"), "Hardware");
        // avcC blob
        let sps = [0x67u8, 0x64, 0x00, 0x1f];
        let pps = [0x68u8, 0xee, 0x3c];
        let mut blob = vec![1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 4];
        blob.extend_from_slice(&sps);
        blob.push(1);
        blob.extend_from_slice(&[0, 3]);
        blob.extend_from_slice(&pps);
        let (s, p) = parse_sequence_header(&blob);
        assert_eq!(s.as_deref(), Some(&sps[..]));
        assert_eq!(p.as_deref(), Some(&pps[..]));
        assert_eq!(parse_sequence_header(&[]), (None, None));
        assert_eq!(parse_sequence_header(&[1, 2, 3]), (None, None));
        let hw = vec![HwEncoderInfo {
            name: "AMDh264Encoder".into(),
            vendor: "AMD (AMF)".into(),
        }];
        // Auto + hardware present: hardware first.
        assert_eq!(
            choose_encoder("auto", &hw),
            EncoderChoice::Hardware(&hw[0])
        );
        assert_eq!(
            choose_encoder("hardware", &hw),
            EncoderChoice::Hardware(&hw[0])
        );
        // Software never picks hardware, even when present.
        assert_eq!(choose_encoder("software", &hw), EncoderChoice::Software);
        // No hardware: Auto falls back, Hardware-only is unavailable
        // (and must not be labelled as software-selected).
        assert_eq!(
            choose_encoder("auto", &[]),
            EncoderChoice::AutoSoftwareFallback
        );
        assert_eq!(
            choose_encoder("hardware", &[]),
            EncoderChoice::HardwareUnavailable
        );
        assert_eq!(choose_encoder("software", &[]), EncoderChoice::Software);
        // Legacy/hand-edited values parse like engine::EncoderPref.
        assert_eq!(choose_encoder(" Hardware ", &[]), EncoderChoice::HardwareUnavailable);
        assert_eq!(choose_encoder("", &hw), EncoderChoice::Hardware(&hw[0]));
        assert_eq!(choose_encoder("nvenc-please", &[]), EncoderChoice::AutoSoftwareFallback);
    }

    #[test]
    fn probe_cache_enumerates_once_until_refreshed() {
        use std::cell::Cell;
        let cache = std::sync::Mutex::new(None);
        let calls = Cell::new(0u32);
        let probe = || {
            calls.set(calls.get() + 1);
            vec![HwEncoderInfo {
                name: "AMDh264Encoder".into(),
                vendor: "AMD (AMF)".into(),
            }]
        };
        // Repaint-style repeated calls hit the cache, not COM/MF.
        for _ in 0..50 {
            assert_eq!(cached_probe(&cache, probe).len(), 1);
        }
        assert_eq!(calls.get(), 1);
        // Explicit refresh replaces the cached result.
        let refreshed = store_probe_cache(&cache, Vec::new());
        assert!(refreshed.is_empty());
        assert!(cached_probe(&cache, probe).is_empty());
        assert_eq!(calls.get(), 1, "refresh result must be served from cache");
    }

    #[test]
    fn synthetic_nv12_shape_and_motion() {
        let a = synthetic_nv12(720, 1280, 0);
        assert_eq!(a.len(), 720 * 1280 * 3 / 2);
        // Chroma plane flat, luma moves between frames.
        assert!(a[720 * 1280..].iter().all(|&b| b == 128));
        let b = synthetic_nv12(720, 1280, 1);
        assert_ne!(a[..720 * 1280], b[..720 * 1280]);
    }

    #[cfg(not(windows))]
    #[test]
    fn self_test_is_honest_off_windows() {
        let err = self_test_hardware_encoder().unwrap_err();
        assert!(err.contains("not Windows"), "{err}");
        assert!(probe_hardware_encoders().is_empty());
    }
}

#[cfg(not(windows))]
mod imp {
    use super::HwEncoderInfo;
    use crate::encode::EncodedVideo;

    pub fn probe() -> Vec<HwEncoderInfo> {
        Vec::new()
    }

    pub struct Encoder {
        name: String,
    }

    impl Encoder {
        pub fn new(
            _width: u32,
            _height: u32,
            _fps: u32,
            _bitrate_kbps: u32,
            _prefer_name: Option<&str>,
        ) -> Result<Self, String> {
            Err(
                "Media Foundation hardware encoding is only available on Windows; \
                 use the OpenH264 software encoder"
                    .to_string(),
            )
        }

        pub fn encode_nv12(
            &mut self,
            _nv12: &[u8],
            _pts_ms: u64,
            _force_key: bool,
        ) -> Result<Vec<EncodedVideo>, String> {
            Err("Media Foundation hardware encoder is not available on this platform".into())
        }

        pub fn drain(&mut self) -> Result<Vec<EncodedVideo>, String> {
            Ok(Vec::new())
        }

        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn dropped_input(&self) -> u64 {
            0
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{vendor_from_name, HwEncoderInfo};
    use crate::encode::EncodedVideo;
    use crate::mp4;
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};
    use windows::core::{Interface, GUID, HRESULT};
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, VARIANT_BOOL};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_UI4};

    /// How long `encode_nv12` waits for a `METransformNeedInput` credit
    /// before giving up feeding this call (the frame stays queued).
    const FEED_TIMEOUT: Duration = Duration::from_millis(500);
    // 1.0.42: no output grace wait. Waiting up to 10 ms per
    // frame for a sample serialised submission on output
    // latency and capped the AMF encoder at ~24 fps in the
    // Self-Test; frames are now pipelined (submit, collect
    // whatever is ready, return) and output arrives on a
    // later call with its own PTS.
    /// Upper bound for `drain`.
    const DRAIN_TIMEOUT: Duration = Duration::from_millis(2000);
    /// Queued-but-unfed input cap. Beyond this the oldest
    /// queued frame is dropped (video only; audio never goes
    /// through here) instead of erroring into a software
    /// fallback mid-LIVE.
    const MAX_QUEUED_INPUT: usize = 3;

    fn err(context: &str, e: windows::core::Error) -> String {
        format!("{context}: {e} (HRESULT 0x{:08X})", e.code().0 as u32)
    }

    /// COM (MTA) + Media Foundation lifetime. `MFStartup`/`MFShutdown`
    /// are refcounted by MF itself, so probing while an encoder is
    /// alive (or vice versa) is safe.
    struct MfGuard {
        com_owned: bool,
    }

    impl MfGuard {
        fn new() -> Result<Self, String> {
            // S_FALSE (already initialized on this thread, same mode)
            // is success; RPC_E_CHANGED_MODE means the thread is STA —
            // proceed without owning COM, MF still works, but the
            // objects must stay on this thread (they do: !Send).
            let hr: HRESULT = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let com_owned = if hr.is_ok() {
                true
            } else if hr == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(format!(
                    "CoInitializeEx failed (HRESULT 0x{:08X})",
                    hr.0 as u32
                ));
            };
            if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
                if com_owned {
                    unsafe { CoUninitialize() };
                }
                return Err(err(
                    "MFStartup failed (Media Foundation unavailable; \
                     on Windows N editions the Media Feature Pack is required)",
                    e,
                ));
            }
            Ok(Self { com_owned })
        }
    }

    impl Drop for MfGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.com_owned {
                    CoUninitialize();
                }
            }
        }
    }

    /// Enumerate hardware H.264 encoder MFTs. The returned activates
    /// are in MF preference order; the caller owns them.
    fn enum_hardware_h264_encoders() -> Result<Vec<IMFActivate>, String> {
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        unsafe {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                None,
                Some(&output),
                &mut ptr,
                &mut count,
            )
        }
        .map_err(|e| err("MFTEnumEx for hardware H.264 encoders failed", e))?;
        let mut activates = Vec::with_capacity(count as usize);
        if !ptr.is_null() {
            for i in 0..count as usize {
                // Take ownership of each interface pointer; the array
                // itself is freed with CoTaskMemFree below.
                if let Some(act) = unsafe { std::ptr::read(ptr.add(i)) } {
                    activates.push(act);
                }
            }
            unsafe { CoTaskMemFree(Some(ptr as *const _)) };
        }
        Ok(activates)
    }

    fn friendly_name(activate: &IMFActivate) -> String {
        let attrs = match activate.cast::<IMFAttributes>() {
            Ok(a) => a,
            Err(_) => return "Hardware H.264 encoder".to_string(),
        };
        unsafe {
            if let Ok(len) = attrs.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) {
                let mut buf = vec![0u16; len as usize + 1];
                if attrs
                    .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None)
                    .is_ok()
                {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    let name = String::from_utf16_lossy(&buf[..end]);
                    if !name.trim().is_empty() {
                        return name;
                    }
                }
            }
        }
        "Hardware H.264 encoder".to_string()
    }

    pub fn probe() -> Vec<HwEncoderInfo> {
        let _guard = match MfGuard::new() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        match enum_hardware_h264_encoders() {
            Ok(activates) => activates
                .iter()
                .map(|act| {
                    let name = friendly_name(act);
                    let vendor = vendor_from_name(&name).to_string();
                    HwEncoderInfo { name, vendor }
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    fn variant_ui4(v: u32) -> VARIANT {
        let mut var: VARIANT = unsafe { std::mem::zeroed() };
        unsafe {
            let inner = &mut *var.Anonymous.Anonymous;
            inner.vt = VT_UI4;
            inner.Anonymous.ulVal = v;
        }
        var
    }

    fn variant_bool(v: bool) -> VARIANT {
        let mut var: VARIANT = unsafe { std::mem::zeroed() };
        unsafe {
            let inner = &mut *var.Anonymous.Anonymous;
            inner.vt = VT_BOOL;
            inner.Anonymous.boolVal = VARIANT_BOOL(if v { -1 } else { 0 });
        }
        var
    }

    /// Best-effort ICodecAPI set; unsupported properties are ignored
    /// (support varies a lot between NVENC/QSV/AMF MFTs).
    fn codecapi_set(api: &ICodecAPI, guid: &GUID, value: &VARIANT) {
        unsafe {
            let _ = api.SetValue(guid, value);
        }
    }

    fn make_media_type(
        subtype: GUID,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<IMFMediaType, String> {
        let ty = unsafe { MFCreateMediaType() }.map_err(|e| err("MFCreateMediaType failed", e))?;
        let attrs = ty
            .cast::<IMFAttributes>()
            .map_err(|e| err("IMFMediaType has no IMFAttributes", e))?;
        unsafe {
            attrs
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| err("SetGUID MF_MT_MAJOR_TYPE failed", e))?;
            attrs
                .SetGUID(&MF_MT_SUBTYPE, &subtype)
                .map_err(|e| err("SetGUID MF_MT_SUBTYPE failed", e))?;
            attrs
                .SetUINT64(&MF_MT_FRAME_SIZE, super::pack_u32_pair(width, height))
                .map_err(|e| err("SetUINT64 MF_MT_FRAME_SIZE failed", e))?;
            attrs
                .SetUINT64(&MF_MT_FRAME_RATE, super::pack_u32_pair(fps, 1))
                .map_err(|e| err("SetUINT64 MF_MT_FRAME_RATE failed", e))?;
            attrs
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, super::pack_u32_pair(1, 1))
                .map_err(|e| err("SetUINT64 MF_MT_PIXEL_ASPECT_RATIO failed", e))?;
            attrs
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| err("SetUINT32 MF_MT_INTERLACE_MODE failed", e))?;
        }
        Ok(ty)
    }

    pub struct Encoder {
        // COM objects first, guard last: fields drop in declaration
        // order, so the transform is released before MFShutdown.
        activate: Option<IMFActivate>,
        transform: Option<IMFTransform>,
        events: Option<IMFMediaEventGenerator>,
        codecapi: Option<ICodecAPI>,
        name: String,
        width: u32,
        height: u32,
        fps: u32,
        input_stream: u32,
        output_stream: u32,
        provides_samples: bool,
        output_buffer_size: u32,
        sps: Vec<u8>,
        pps: Vec<u8>,
        /// `METransformNeedInput` credits not yet spent (async MFTs).
        need_input_credits: i32,
        /// `METransformHaveOutput` notifications not yet collected.
        have_output_pending: i32,
        input_queue: VecDeque<IMFSample>,
        dropped_input: u64,
        last_pts_ms: u64,
        drained: bool,
        _guard: MfGuard,
    }

    impl Encoder {
        pub fn new(
            width: u32,
            height: u32,
            fps: u32,
            bitrate_kbps: u32,
            prefer_name: Option<&str>,
        ) -> Result<Self, String> {
            if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
                return Err(format!(
                    "hardware H.264 encoder needs even, non-zero dimensions, got {width}x{height}"
                ));
            }
            let fps = fps.clamp(1, 60);
            let bitrate_bps = bitrate_kbps.max(200) * 1000;

            // Held for the enumeration; the winning encoder carries
            // its own refcounted guard (see try_open call below).
            let _guard = MfGuard::new()?;
            let activates = enum_hardware_h264_encoders()?;
            // A real open just enumerated for real: refresh the UI
            // probe cache with exactly what Windows reported, so
            // Settings can never show hardware that is not there
            // (or miss hardware that is) after an output start.
            super::note_enumerated_encoders(
                activates
                    .iter()
                    .map(|act| {
                        let name = friendly_name(act);
                        let vendor = vendor_from_name(&name).to_string();
                        HwEncoderInfo { name, vendor }
                    })
                    .collect(),
            );
            if activates.is_empty() {
                return Err(
                    "no hardware H.264 encoder MFT found (no NVENC/Quick Sync/AMF); \
                     fall back to the OpenH264 software encoder"
                        .to_string(),
                );
            }
            // Preferred encoder first, then MF's order for the rest.
            let mut order: Vec<usize> = (0..activates.len()).collect();
            if let Some(pref) = prefer_name.filter(|p| !p.trim().is_empty()) {
                let pref = pref.to_ascii_lowercase();
                order.sort_by_key(|&i| {
                    !friendly_name(&activates[i])
                        .to_ascii_lowercase()
                        .contains(&pref)
                });
            }

            let mut failures: Vec<String> = Vec::new();
            let mut activates: Vec<Option<IMFActivate>> = activates.into_iter().map(Some).collect();
            for idx in order {
                let activate = activates[idx].take().expect("each candidate tried once");
                let name = friendly_name(&activate);
                match Self::try_open(
                    activate,
                    name.clone(),
                    width,
                    height,
                    fps,
                    bitrate_bps,
                    // Only the winning encoder keeps the guard; losers
                    // must not MFShutdown under the winner, so each
                    // attempt gets its own refcounted guard and the
                    // outer one is dropped at the end of `new`.
                    MfGuard::new()?,
                ) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => failures.push(format!("{name}: {e}")),
                }
            }
            Err(format!(
                "no hardware H.264 encoder could be configured ({}); \
                 fall back to the OpenH264 software encoder",
                failures.join("; ")
            ))
        }

        fn try_open(
            activate: IMFActivate,
            name: String,
            width: u32,
            height: u32,
            fps: u32,
            bitrate_bps: u32,
            guard: MfGuard,
        ) -> Result<Self, String> {
            let transform: IMFTransform = unsafe { activate.ActivateObject() }
                .map_err(|e| err("ActivateObject for encoder MFT failed", e))?;

            // Async MFTs (all the hardware ones) refuse to work until
            // unlocked; this must happen before anything else.
            let mut is_async = false;
            if let Ok(attrs) = unsafe { transform.GetAttributes() } {
                if let Ok(v) = unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) } {
                    is_async = v != 0;
                }
                if is_async {
                    unsafe {
                        attrs
                            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                            .map_err(|e| err("MF_TRANSFORM_ASYNC_UNLOCK failed", e))?;
                    }
                }
            }
            // Low-latency mode where the MFT honours it (AMF
            // does): fewer frames buffered inside the encoder.
            if let Ok(attrs) = unsafe { transform.GetAttributes() } {
                unsafe {
                    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                }
            }
            let events = if is_async {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| err("async encoder MFT has no IMFMediaEventGenerator", e))?,
                )
            } else {
                None
            };

            // Stream IDs are usually 0/0; MF_E_NOT_IMPLEMENTED from
            // GetStreamIDs means exactly that.
            let (mut input_stream, mut output_stream) = (0u32, 0u32);
            {
                let mut ins = [0u32; 1];
                let mut outs = [0u32; 1];
                if unsafe { transform.GetStreamIDs(&mut ins, &mut outs) }.is_ok() {
                    input_stream = ins[0];
                    output_stream = outs[0];
                }
            }

            // Output type first (encoders derive input constraints
            // from it), then the NV12 input type.
            let mut output_set = false;
            let mut last_err = String::new();
            for with_profile in [true, false] {
                let out_ty = make_media_type(MFVideoFormat_H264, width, height, fps)?;
                let attrs = out_ty
                    .cast::<IMFAttributes>()
                    .map_err(|e| err("output media type has no IMFAttributes", e))?;
                unsafe {
                    let _ = attrs.SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps);
                    if with_profile {
                        // High profile; some MFTs reject an explicit
                        // profile, hence the retry without it.
                        let _ =
                            attrs.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32);
                    }
                    match transform.SetOutputType(output_stream, &out_ty, 0) {
                        Ok(()) => {
                            output_set = true;
                            break;
                        }
                        Err(e) => last_err = err("SetOutputType(H.264) failed", e),
                    }
                }
            }
            if !output_set {
                let _ = unsafe { activate.ShutdownObject() };
                return Err(last_err);
            }

            let in_ty = make_media_type(MFVideoFormat_NV12, width, height, fps)?;
            if let Ok(attrs) = in_ty.cast::<IMFAttributes>() {
                unsafe {
                    let _ = attrs.SetUINT32(&MF_MT_DEFAULT_STRIDE, width);
                }
            }
            if let Err(e) = unsafe { transform.SetInputType(input_stream, &in_ty, 0) } {
                let _ = unsafe { activate.ShutdownObject() };
                return Err(err("SetInputType(NV12) failed", e));
            }

            // Low-latency CBR with a 2 s GOP, where the MFT supports
            // it. All best effort: NVENC/QSV/AMF each honour a
            // different subset.
            let codecapi = transform.cast::<ICodecAPI>().ok();
            if let Some(api) = &codecapi {
                codecapi_set(api, &CODECAPI_AVLowLatencyMode, &variant_bool(true));
                codecapi_set(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    &variant_ui4(eAVEncCommonRateControlMode_CBR.0 as u32),
                );
                codecapi_set(
                    api,
                    &CODECAPI_AVEncCommonMeanBitRate,
                    &variant_ui4(bitrate_bps),
                );
                codecapi_set(api, &CODECAPI_AVEncMPVGOPSize, &variant_ui4(fps * 2));
                // 1.0.42 AMF throughput tuning (Self-Test on the
                // Ryzen 3 / Vega laptop: AMDh264Encoder present
                // and encoding, but only 24 fps at 720x1280):
                // - No B-pictures: B-frame reorder makes the MFT
                //   hold frames back, which serialised our
                //   submit/collect loop and added LIVE latency.
                // - Quality-vs-speed at the speed end: this is a
                //   realtime LIVE encode on an iGPU, not archival.
                // Both are best-effort ICodecAPI sets like the
                // rest; MFTs that ignore them keep working.
                codecapi_set(
                    api,
                    &CODECAPI_AVEncMPVDefaultBPictureCount,
                    &variant_ui4(0),
                );
                codecapi_set(
                    api,
                    &CODECAPI_AVEncCommonQualityVsSpeed,
                    &variant_ui4(0),
                );
            }

            let (provides_samples, output_buffer_size) =
                match unsafe { transform.GetOutputStreamInfo(output_stream) } {
                    Ok(info) => (
                        info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0,
                        info.cbSize.max(width * height),
                    ),
                    Err(_) => (false, width * height),
                };

            // SPS/PPS may already be available from the output type.
            let (mut sps, mut pps) = (Vec::new(), Vec::new());
            if let Ok(current) = unsafe { transform.GetOutputCurrentType(output_stream) } {
                if let Some((s, p)) = sequence_header_of(&current) {
                    if let Some(s) = s {
                        sps = s;
                    }
                    if let Some(p) = p {
                        pps = p;
                    }
                }
            }

            // Begin streaming. Some MFTs return E_NOTIMPL for these
            // notifications; that is not fatal.
            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }

            Ok(Self {
                activate: Some(activate),
                transform: Some(transform),
                events,
                codecapi,
                name,
                width,
                height,
                fps,
                input_stream,
                output_stream,
                provides_samples,
                output_buffer_size,
                sps,
                pps,
                need_input_credits: 0,
                have_output_pending: 0,
                input_queue: VecDeque::new(),
                dropped_input: 0,
                last_pts_ms: 0,
                drained: false,
                _guard: guard,
            })
        }

        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn dropped_input(&self) -> u64 {
            self.dropped_input
        }

        fn transform(&self) -> &IMFTransform {
            self.transform.as_ref().expect("transform alive until drop")
        }

        fn make_input_sample(&self, nv12: &[u8], pts_ms: u64) -> Result<IMFSample, String> {
            let needed = (self.width * self.height * 3 / 2) as usize;
            let buffer = unsafe { MFCreateMemoryBuffer(needed as u32) }
                .map_err(|e| err("MFCreateMemoryBuffer for input failed", e))?;
            unsafe {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                buffer
                    .Lock(&mut ptr, None, None)
                    .map_err(|e| err("locking input buffer failed", e))?;
                std::ptr::copy_nonoverlapping(nv12.as_ptr(), ptr, needed);
                let unlock = buffer.Unlock();
                unlock.map_err(|e| err("unlocking input buffer failed", e))?;
                buffer
                    .SetCurrentLength(needed as u32)
                    .map_err(|e| err("SetCurrentLength on input buffer failed", e))?;
            }
            let sample =
                unsafe { MFCreateSample() }.map_err(|e| err("MFCreateSample failed", e))?;
            unsafe {
                sample
                    .AddBuffer(&buffer)
                    .map_err(|e| err("AddBuffer on input sample failed", e))?;
                // MF timestamps are in 100 ns units.
                let _ = sample.SetSampleTime((pts_ms as i64).saturating_mul(10_000));
                let _ = sample.SetSampleDuration(10_000_000 / self.fps.max(1) as i64);
            }
            Ok(sample)
        }

        /// Non-blocking event sweep; updates credit/output counters.
        /// Returns true on `METransformDrainComplete`.
        fn poll_events(&mut self) -> Result<bool, String> {
            let Some(events) = &self.events else {
                return Ok(false);
            };
            let mut drain_complete = false;
            loop {
                match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                    Ok(event) => {
                        let ty = unsafe { event.GetType() }.unwrap_or(0);
                        if ty == METransformNeedInput.0 as u32 {
                            self.need_input_credits += 1;
                        } else if ty == METransformHaveOutput.0 as u32 {
                            self.have_output_pending += 1;
                        } else if ty == METransformDrainComplete.0 as u32 {
                            drain_complete = true;
                        }
                    }
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(err("IMFMediaEventGenerator::GetEvent failed", e)),
                }
            }
            Ok(drain_complete)
        }

        /// Feed queued input while credits allow. Returns true when
        /// the queue is empty.
        fn feed_queued(&mut self) -> Result<bool, String> {
            while self.need_input_credits > 0 {
                let Some(sample) = self.input_queue.front().cloned() else {
                    break;
                };
                match unsafe { self.transform().ProcessInput(self.input_stream, &sample, 0) } {
                    Ok(()) => {
                        self.input_queue.pop_front();
                        self.need_input_credits -= 1;
                    }
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        self.need_input_credits = 0;
                        break;
                    }
                    Err(e) => return Err(err("ProcessInput failed", e)),
                }
            }
            Ok(self.input_queue.is_empty())
        }

        /// One `ProcessOutput` call. `Ok(None)` means no usable sample
        /// this time (stream change, or a sample dropped because
        /// SPS/PPS are not known yet).
        fn process_output(&mut self) -> Result<Option<EncodedVideo>, String> {
            // Loop only for MF_E_BUFFERTOOSMALL retries with a grown
            // output buffer (some MFTs report a cbSize too small for
            // an IDR frame); every other path returns or breaks.
            let sample = loop {
                let mut out = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: self.output_stream,
                    pSample: std::mem::ManuallyDrop::new(None),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                };
                if !self.provides_samples {
                    let buffer = unsafe { MFCreateMemoryBuffer(self.output_buffer_size) }
                        .map_err(|e| err("MFCreateMemoryBuffer for output failed", e))?;
                    let sample = unsafe { MFCreateSample() }
                        .map_err(|e| err("MFCreateSample for output failed", e))?;
                    unsafe {
                        sample
                            .AddBuffer(&buffer)
                            .map_err(|e| err("AddBuffer on output sample failed", e))?;
                    }
                    out.pSample = std::mem::ManuallyDrop::new(Some(sample));
                }
                let mut status: u32 = 0;
                let result = unsafe {
                    self.transform()
                        .ProcessOutput(0, std::slice::from_mut(&mut out), &mut status)
                };
                // Take ownership back whatever happened, so the sample and
                // any event collection are released exactly once.
                let sample = unsafe { std::mem::ManuallyDrop::take(&mut out.pSample) };
                let _events = unsafe { std::mem::ManuallyDrop::take(&mut out.pEvents) };

                match result {
                    Ok(()) => break sample,
                    Err(e) if e.code() == MF_E_BUFFERTOOSMALL && !self.provides_samples => {
                        if self.output_buffer_size >= 64 * 1024 * 1024 {
                            return Err(err("ProcessOutput buffer still too small at 64 MiB", e));
                        }
                        self.output_buffer_size = self.output_buffer_size.saturating_mul(2);
                        continue;
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        // Output format changed; adopt the new type's
                        // sequence header and let the caller retry.
                        if let Ok(current) =
                            unsafe { self.transform().GetOutputCurrentType(self.output_stream) }
                        {
                            if let Some((s, p)) = sequence_header_of(&current) {
                                if let Some(s) = s {
                                    self.sps = s;
                                }
                                if let Some(p) = p {
                                    self.pps = p;
                                }
                            }
                        }
                        return Ok(None);
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) => return Err(err("ProcessOutput failed", e)),
                }
            };

            let Some(sample) = sample else {
                return Ok(None);
            };
            let pts_ms = unsafe { sample.GetSampleTime() }
                .map(|t| (t.max(0) / 10_000) as u64)
                .unwrap_or(self.last_pts_ms);
            let annexb = read_sample_bytes(&sample)?;
            if annexb.is_empty() {
                return Ok(None);
            }
            let (avcc, sps, pps, keyframe) = mp4::annexb_to_avcc(&annexb);
            if let Some(s) = sps {
                self.sps = s;
            }
            if let Some(p) = pps {
                self.pps = p;
            }
            if self.sps.is_empty() || self.pps.is_empty() {
                // No in-band SPS/PPS; try the output type once more
                // before dropping the sample.
                if let Ok(current) =
                    unsafe { self.transform().GetOutputCurrentType(self.output_stream) }
                {
                    if let Some((s, p)) = sequence_header_of(&current) {
                        if let Some(s) = s {
                            self.sps = s;
                        }
                        if let Some(p) = p {
                            self.pps = p;
                        }
                    }
                }
            }
            if avcc.is_empty() || self.sps.is_empty() || self.pps.is_empty() {
                return Ok(None);
            }
            Ok(Some(EncodedVideo {
                avcc,
                sps: self.sps.clone(),
                pps: self.pps.clone(),
                keyframe,
                pts_ms,
            }))
        }

        /// Collect every output the MFT has announced (async) or will
        /// give up right now (sync).
        fn collect_outputs(&mut self, out: &mut Vec<EncodedVideo>) -> Result<(), String> {
            if self.events.is_some() {
                while self.have_output_pending > 0 {
                    self.have_output_pending -= 1;
                    if let Some(v) = self.process_output()? {
                        out.push(v);
                    }
                }
            } else {
                loop {
                    match self.process_output()? {
                        Some(v) => out.push(v),
                        None => break,
                    }
                }
            }
            Ok(())
        }

        pub fn encode_nv12(
            &mut self,
            nv12: &[u8],
            pts_ms: u64,
            force_key: bool,
        ) -> Result<Vec<EncodedVideo>, String> {
            if self.drained {
                return Err("hardware encoder already drained; create a new one".into());
            }
            let needed = (self.width * self.height * 3 / 2) as usize;
            if nv12.len() < needed {
                return Err(format!(
                    "NV12 frame too small: got {} bytes, need {needed} for {}x{}",
                    nv12.len(),
                    self.width,
                    self.height
                ));
            }
            while self.input_queue.len() >= MAX_QUEUED_INPUT {
                // Encoder is behind: shed the oldest unfed video
                // frame and keep the newest, so LIVE stays
                // realtime on the hardware encoder instead of
                // erroring into OpenH264 software mid-stream.
                self.input_queue.pop_front();
                self.dropped_input += 1;
            }
            self.last_pts_ms = pts_ms;
            if force_key {
                if let Some(api) = &self.codecapi {
                    codecapi_set(api, &CODECAPI_AVEncVideoForceKeyFrame, &variant_ui4(1));
                }
            }
            let sample = self.make_input_sample(&nv12[..needed], pts_ms)?;
            self.input_queue.push_back(sample);

            let mut out = Vec::new();
            if self.events.is_none() {
                // Synchronous MFT: feed, draining output whenever the
                // transform refuses input, then collect what's ready.
                while let Some(sample) = self.input_queue.front().cloned() {
                    match unsafe { self.transform().ProcessInput(self.input_stream, &sample, 0) } {
                        Ok(()) => {
                            self.input_queue.pop_front();
                        }
                        Err(e) if e.code() == MF_E_NOTACCEPTING => {
                            let before = out.len();
                            self.collect_outputs(&mut out)?;
                            if out.len() == before {
                                return Err(
                                    "synchronous encoder MFT refuses input and produces no output"
                                        .into(),
                                );
                            }
                        }
                        Err(e) => return Err(err("ProcessInput failed", e)),
                    }
                }
                self.collect_outputs(&mut out)?;
                return Ok(out);
            }

            // Async MFT (1.0.42 pipelined submission): poll
            // events, feed while NeedInput credits allow,
            // collect whatever output is already announced,
            // and return immediately. The previous loop waited
            // for a credit and then up to OUTPUT_GRACE for a
            // sample on EVERY frame, serialising submission on
            // encoder latency: on Ximena's Vega iGPU that capped
            // 720x1280 at 24 fps even though the AMF hardware
            // was present and encoding. Output now lags input
            // by a frame or two and carries its own PTS, which
            // the engine already handles. A frame that cannot
            // be fed yet stays queued for the next call; the
            // queue cap above sheds old video instead of
            // stalling or falling back to software.
            self.poll_events()?;
            let _ = self.feed_queued()?;
            self.collect_outputs(&mut out)?;
            // One more poll+collect: feeding often triggers an
            // immediate HaveOutput on AMF, and catching it in
            // the same call keeps latency at one frame without
            // ever sleeping.
            self.poll_events()?;
            let _ = self.feed_queued()?;
            self.collect_outputs(&mut out)?;
            Ok(out)
        }

        pub fn drain(&mut self) -> Result<Vec<EncodedVideo>, String> {
            if self.drained {
                return Ok(Vec::new());
            }
            self.drained = true;
            let mut out = Vec::new();
            // Feed anything still queued first (bounded), so drain
            // covers every submitted frame.
            if self.events.is_some() {
                let deadline = Instant::now() + FEED_TIMEOUT;
                loop {
                    self.poll_events()?;
                    let fed = self.feed_queued()?;
                    self.collect_outputs(&mut out)?;
                    if fed || Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            unsafe {
                let _ = self
                    .transform()
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            }
            if self.events.is_none() {
                self.collect_outputs(&mut out)?;
                return Ok(out);
            }
            let deadline = Instant::now() + DRAIN_TIMEOUT;
            loop {
                let complete = self.poll_events()?;
                self.collect_outputs(&mut out)?;
                if complete || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(out)
        }
    }

    impl Drop for Encoder {
        fn drop(&mut self) {
            // Release in dependency order before the guard drops
            // (MFShutdown + CoUninitialize).
            self.input_queue.clear();
            self.codecapi = None;
            self.events = None;
            self.transform = None;
            if let Some(activate) = self.activate.take() {
                unsafe {
                    let _ = activate.ShutdownObject();
                }
            }
        }
    }

    fn sequence_header_of(media_type: &IMFMediaType) -> Option<(Option<Vec<u8>>, Option<Vec<u8>>)> {
        let attrs = media_type.cast::<IMFAttributes>().ok()?;
        let size = unsafe { attrs.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) }.ok()?;
        if size == 0 {
            return None;
        }
        let mut blob = vec![0u8; size as usize];
        unsafe {
            attrs
                .GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None)
                .ok()?;
        }
        Some(super::parse_sequence_header(&blob))
    }

    fn read_sample_bytes(sample: &IMFSample) -> Result<Vec<u8>, String> {
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }
            .map_err(|e| err("ConvertToContiguousBuffer on output failed", e))?;
        unsafe {
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len: u32 = 0;
            buffer
                .Lock(&mut ptr, None, Some(&mut len))
                .map_err(|e| err("locking output buffer failed", e))?;
            let bytes = if ptr.is_null() || len == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(ptr, len as usize).to_vec()
            };
            let _ = buffer.Unlock();
            Ok(bytes)
        }
    }
}
