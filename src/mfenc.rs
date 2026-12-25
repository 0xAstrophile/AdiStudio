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

/// List the hardware H.264 encoder MFTs Windows reports, in Media
/// Foundation's preference order (`MFT_ENUM_FLAG_SORTANDFILTER`).
/// Empty on non-Windows, when Media Foundation is unavailable, or when
/// the machine has no hardware H.264 encoder.
pub fn probe_hardware_encoders() -> Vec<HwEncoderInfo> {
    imp::probe()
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
}

/// Vendor label guessed from an MFT friendly name.
fn vendor_from_name(name: &str) -> &'static str {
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
        || n.contains("advanced micro")
    {
        "AMD (AMF)"
    } else if n.contains("qualcomm") {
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

/// Encoder choice logic shared by Settings/diagnostics: prefer the
/// first hardware MFT when the user asked for hardware, else software.
pub(crate) fn choose_encoder(prefer_hardware: bool, hw: &[HwEncoderInfo]) -> String {
    if prefer_hardware {
        if let Some(first) = hw.first() {
            return format!("{} ({})", first.name, first.vendor);
        }
        return "OpenH264 software (no hardware encoder found)".into();
    }
    "OpenH264 software".into()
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
            name: "NVIDIA H.264 Encoder MFT".into(),
            vendor: "NVIDIA (NVENC)".into(),
        }];
        assert!(choose_encoder(true, &hw).contains("NVENC"));
        assert!(choose_encoder(true, &[]).contains("no hardware"));
        assert_eq!(choose_encoder(false, &hw), "OpenH264 software");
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
    /// Grace period after feeding to collect a promptly produced output
    /// sample before returning whatever is available.
    const OUTPUT_GRACE: Duration = Duration::from_millis(10);
    /// Upper bound for `drain`.
    const DRAIN_TIMEOUT: Duration = Duration::from_millis(2000);
    /// Queued-but-unfed input cap; beyond this the encoder is stalled.
    const MAX_QUEUED_INPUT: usize = 4;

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
                last_pts_ms: 0,
                drained: false,
                _guard: guard,
            })
        }

        pub fn name(&self) -> &str {
            &self.name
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
            if self.input_queue.len() >= MAX_QUEUED_INPUT {
                return Err(format!(
                    "hardware encoder {} is stalled ({} frames queued unfed)",
                    self.name,
                    self.input_queue.len()
                ));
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

            // Async MFT: wait (bounded) for a NeedInput credit, feed,
            // then collect announced outputs, with a short grace so a
            // promptly produced sample is returned in the same call.
            let feed_deadline = Instant::now() + FEED_TIMEOUT;
            let mut fed_at: Option<Instant> = None;
            loop {
                self.poll_events()?;
                if self.feed_queued()? && fed_at.is_none() {
                    fed_at = Some(Instant::now());
                }
                self.collect_outputs(&mut out)?;
                let now = Instant::now();
                match fed_at {
                    Some(t) => {
                        if !out.is_empty() || now.duration_since(t) >= OUTPUT_GRACE {
                            break;
                        }
                    }
                    None => {
                        if now >= feed_deadline {
                            // Frame stays queued; next call retries.
                            // Returning collected output keeps the
                            // pipeline moving instead of erroring.
                            break;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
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
