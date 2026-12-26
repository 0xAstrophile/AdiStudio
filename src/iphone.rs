//! iPhone USB capture via Apple CoreDevice display stream (iOS 17.4+).
//!
//! Transport/protocol: `idevice` crate (MIT, pinned =0.1.68) — usbmux
//! through the user-installed Apple Mobile Device Service
//! (127.0.0.1:27015 on Windows), pairing/Trust, CoreDeviceProxy
//! userspace tunnel, RSD, `com.apple.coredevice.displayservice`,
//! plaintext RTP/HEVC depacketized to Annex-B access units.
//! Decode: Media Foundation HEVC decoder MFT on Windows; other
//! platforms report the stream honestly without frames (AdiStudio
//! ships for Windows). Audio RTP is received and counted; its codec
//! (reported AAC-ELD) is unconfirmed on-device, so it is not faked
//! into the mixer yet.
//!
//! Everything device-side is unproven until tested with a real
//! iPhone on the user's laptop. Errors are surfaced as status text
//! with the exact fix, never as a silent black source.

use crate::capture::SharedProvider;
use crate::compose::Frame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Parse "17.4.1" -> (17, 4). CoreDevice display needs iOS 17.4+.
pub fn parse_ios_version(v: &str) -> Option<(u32, u32)> {
    let mut it = v.trim().split('.');
    let major: u32 = it.next()?.parse().ok()?;
    let minor: u32 = it.next().unwrap_or("0").parse().ok()?;
    Some((major, minor))
}

pub fn ios_supports_coredevice(v: &str) -> bool {
    matches!(parse_ios_version(v), Some((maj, min)) if maj > 17 || (maj == 17 && min >= 4))
}

/// NV12 (Y plane + interleaved UV, BT.601 limited) -> RGBA.
/// `stride` is the Y row stride in bytes (>= width).
pub fn nv12_to_rgba(data: &[u8], width: u32, height: u32, stride: u32) -> Option<Frame> {
    let (w, h, s) = (width as usize, height as usize, stride as usize);
    if w == 0 || h == 0 || s < w || data.len() < s * h + s * (h / 2) {
        return None;
    }
    let uv_base = s * h;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let yy = data[y * s + x] as f32;
            let uv = uv_base + (y / 2) * s + (x & !1);
            let u = data[uv] as f32 - 128.0;
            let v = data[uv + 1] as f32 - 128.0;
            let c = 1.164 * (yy - 16.0);
            let r = c + 1.596 * v;
            let g = c - 0.813 * v - 0.391 * u;
            let b = c + 2.018 * u;
            let o = (y * w + x) * 4;
            rgba[o] = r.clamp(0.0, 255.0) as u8;
            rgba[o + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[o + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[o + 3] = 255;
        }
    }
    Some(Frame {
        width,
        height,
        rgba,
    })
}

fn set_status(state: &SharedProvider, msg: impl Into<String>) {
    let mut st = state.lock().unwrap();
    st.error = Some(msg.into());
    st.running = false;
}

/// Provider thread entry (capture.rs). Owns a tokio runtime; retries
/// the session while the source exists so plug-in later just works.
pub fn run_iphone_usb(state: SharedProvider, stop: Arc<AtomicBool>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            set_status(&state, format!("iPhone USB: runtime failed: {e}"));
            return;
        }
    };
    while !stop.load(Ordering::SeqCst) {
        let result = runtime.block_on(session(&state, &stop));
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match result {
            Ok(()) => set_status(
                &state,
                "iPhone USB disconnected. Reconnect the cable; AdiStudio retries automatically.",
            ),
            Err(msg) => set_status(&state, msg),
        }
        // Retry cadence; stop flag checked in slices.
        for _ in 0..20 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

async fn session(state: &SharedProvider, stop: &Arc<AtomicBool>) -> Result<(), String> {
    use idevice::core_device::display_stream::{
        build_screen_audio_offer, build_screen_video_offer, build_start_audio_parameters,
        build_start_video_parameters, rtcp, CallInfoBlob, DisplayServiceClient, HevcDepacketizer,
        RtpPacket,
    };
    use idevice::core_device_proxy::CoreDeviceProxy;
    use idevice::lockdown::LockdownClient;
    use idevice::provider::RsdProvider;
    use idevice::rsd::RsdHandshake;
    use idevice::usbmuxd::{Connection, UsbmuxdAddr};
    use idevice::{IdeviceError, IdeviceService, RsdService};

    let status = |msg: &str| set_status(state, format!("iPhone USB: {msg}"));

    // --- Discovery via usbmux (Apple Mobile Device Service) ---
    status("looking for iPhone over USB (Apple Mobile Device Service)...");
    let addr = UsbmuxdAddr::from_env_var().unwrap_or_default();
    let mut mux = tokio::time::timeout(Duration::from_secs(5), addr.connect(0))
        .await
        .map_err(|_| {
            "iPhone USB: Apple Mobile Device Service did not answer. Install Apple Devices/iTunes yourself, then reconnect the iPhone.".to_string()
        })?
        .map_err(|e| {
            format!(
                "iPhone USB: cannot reach Apple Mobile Device Service ({e}). Install Apple Devices/iTunes yourself, connect the iPhone by USB, tap Trust."
            )
        })?;
    let devices = mux
        .get_devices()
        .await
        .map_err(|e| format!("iPhone USB: device list failed: {e}"))?;
    let dev = devices
        .into_iter()
        .find(|d| d.connection_type == Connection::Usb)
        .ok_or_else(|| {
            "iPhone USB: no iPhone found over USB. Connect the cable, unlock the iPhone, tap Trust This Computer.".to_string()
        })?;
    let provider = dev.to_provider(addr.clone(), "AdiStudio");

    // --- Pairing / Trust ---
    if mux.get_pair_record(&dev.udid).await.is_err() {
        status("waiting for Trust: tap Trust This Computer on the iPhone and enter its passcode...");
        let buid = mux
            .get_buid()
            .await
            .map_err(|e| format!("iPhone USB: pairing setup failed: {e}"))?;
        let mut paired = false;
        for _ in 0..30 {
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let mut lockdown = LockdownClient::connect(&provider)
                .await
                .map_err(|e| format!("iPhone USB: lockdown connect failed: {e}"))?;
            match lockdown
                .pair_once(uuid::Uuid::new_v4().to_string(), buid.clone(), Some("AdiStudio"))
                .await
            {
                Ok(pf) => {
                    let bytes = pf
                        .serialize()
                        .map_err(|e| format!("iPhone USB: pair record failed: {e}"))?;
                    mux.save_pair_record(&dev.udid, bytes)
                        .await
                        .map_err(|e| format!("iPhone USB: saving pair record failed: {e}"))?;
                    paired = true;
                    break;
                }
                Err(IdeviceError::PairingDialogResponsePending) => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Err(IdeviceError::UserDeniedPairing) => {
                    return Err(
                        "iPhone USB: Trust was denied on the iPhone. Reconnect and tap Trust."
                            .into(),
                    );
                }
                Err(IdeviceError::PasswordProtected) => {
                    return Err(
                        "iPhone USB: iPhone is locked. Unlock it, then tap Trust.".into(),
                    );
                }
                Err(e) => return Err(format!("iPhone USB: pairing failed: {e}")),
            }
        }
        if !paired {
            return Err(
                "iPhone USB: Trust not confirmed in time. Unlock the iPhone and tap Trust This Computer.".into(),
            );
        }
    }

    // --- iOS version gate ---
    let mut lockdown = LockdownClient::connect(&provider)
        .await
        .map_err(|e| format!("iPhone USB: lockdown connect failed: {e}"))?;
    if let Ok(v) = lockdown.get_value(Some("ProductVersion"), None).await {
        if let Some(version) = v.as_string() {
            if !ios_supports_coredevice(version) {
                return Err(format!(
                    "iPhone USB: iOS {version} is too old for CoreDevice display (needs iOS 17.4+). Update iOS, or use AirPlay / Mobile Cast RTMP."
                ));
            }
            status(&format!("iPhone found (iOS {version}), starting CoreDevice tunnel..."));
        }
    }

    // --- Tunnel + RSD + display service presence ---
    let proxy = CoreDeviceProxy::connect(&provider).await.map_err(|e| match e {
        IdeviceError::DeveloperModeNotEnabled => {
            "iPhone USB: Developer Mode is off. On iPhone: Settings > Privacy & Security > Developer Mode > On, restart, then reconnect.".to_string()
        }
        other => format!("iPhone USB: CoreDevice tunnel failed: {other}"),
    })?;
    let info = proxy.tunnel_info().clone();
    let adapter = proxy
        .create_software_tunnel()
        .map_err(|e| format!("iPhone USB: tunnel adapter failed: {e}"))?;
    let mut handle = adapter.to_async_handle();
    let rsd_stream = handle
        .connect_to_service_port(info.server_rsd_port)
        .await
        .map_err(|e| format!("iPhone USB: RSD connect failed: {e}"))?;
    let mut handshake = RsdHandshake::new(rsd_stream)
        .await
        .map_err(|e| format!("iPhone USB: RSD handshake failed: {e}"))?;
    if !handshake
        .services
        .contains_key("com.apple.coredevice.displayservice")
    {
        return Err(
            "iPhone USB: display service not offered by this iPhone. Enable Developer Mode (Settings > Privacy & Security), restart the iPhone, reconnect. Needs iOS 17.4+.".into(),
        );
    }

    let video_udp = handle
        .bind_udp(0)
        .await
        .map_err(|e| format!("iPhone USB: video socket failed: {e}"))?;
    let audio_udp = handle
        .bind_udp(0)
        .await
        .map_err(|e| format!("iPhone USB: audio socket failed: {e}"))?;
    let video_port = video_udp.local_port();
    let audio_port = audio_udp.local_port();

    let mut client: DisplayServiceClient<Box<dyn idevice::ReadWrite>> =
        DisplayServiceClient::connect_rsd(&mut handle, &mut handshake)
            .await
            .map_err(|e| format!("iPhone USB: display service connect failed: {e}"))?;
    let _ = client.get_media_support_info().await;

    let call_info = CallInfoBlob {
        call_id: 1,
        client_version: 1,
        device_type: "Mac".into(),
        framework_version: "1".into(),
        os_version: "1".into(),
        device_name: Some("AdiStudio".into()),
        audio_device_uid: None,
    };
    let session_id = uuid::Uuid::new_v4();
    let call_id = session_id.to_string();
    let features: u64 = 140; // per idevice example; unproven on device
    let our_ssrc: u32 = 0x4144_4953; // "ADIS"

    // Audio first, same session id, then video (crate-documented order).
    let audio_offer = build_screen_audio_offer(&call_id, &call_info)
        .map_err(|e| format!("iPhone USB: audio offer failed: {e}"))?;
    client
        .start_media_stream(build_start_audio_parameters(
            &info.client_address,
            audio_port,
            &info.server_address,
            audio_port,
            audio_offer,
            features,
            session_id,
        ))
        .await
        .map_err(|e| format!("iPhone USB: starting audio stream failed: {e}"))?;
    let video_offer = build_screen_video_offer(&call_id, &call_info, our_ssrc)
        .map_err(|e| format!("iPhone USB: video offer failed: {e}"))?;
    client
        .start_media_stream(build_start_video_parameters(
            &info.client_address,
            video_port,
            &info.server_address,
            video_port,
            video_offer,
            features,
            1,
            session_id,
        ))
        .await
        .map_err(|e| format!("iPhone USB: starting video stream failed: {e}"))?;
    status("stream started, waiting for first frame...");

    // --- Receive loop: RTP/HEVC -> Annex-B AU -> MF decode -> Frame ---
    let mut decoder = HevcDecoder::new();
    let mut depack = HevcDepacketizer::new();
    let mut media_ssrc: u32 = 0;
    let mut highest_seq: u16 = 0;
    let mut frames: u64 = 0;
    let mut audio_packets: u64 = 0;
    let started = Instant::now();
    let mut last_frame_at = Instant::now();
    let mut rctl_tick = tokio::time::interval(Duration::from_millis(50));
    let mut live_tick = tokio::time::interval(Duration::from_secs(1));
    let mut fir_seq: u8 = 0;
    // RTCP destination port learned from the first datagram (unproven
    // convention; sender_port we advertised is the fallback).
    let mut rtcp_dest: u16 = video_port;

    let result = loop {
        if stop.load(Ordering::SeqCst) {
            break Ok(());
        }
        tokio::select! {
            dg = video_udp.recv() => {
                let dg = match dg {
                    Ok(d) => d,
                    Err(e) => break Err(format!("iPhone USB: video receive failed: {e}")),
                };
                rtcp_dest = dg.source_port;
                if rtcp::is_rtcp(&dg.data) {
                    continue;
                }
                if let Some(pkt) = RtpPacket::parse(&dg.data) {
                    if pkt.payload_type != 100 {
                        continue;
                    }
                    media_ssrc = pkt.ssrc;
                    highest_seq = pkt.sequence_number;
                    depack.push(pkt.sequence_number, pkt.timestamp, pkt.payload);
                    if pkt.marker {
                        let au = depack.take_output();
                        if !au.is_empty() {
                            let _ = video_udp.send_to(rtcp_dest, rtcp::build_frame_ack(our_ssrc, pkt.timestamp)).await;
                            match decoder.decode(&au) {
                                Ok(Some(frame)) => {
                                    frames += 1;
                                    last_frame_at = Instant::now();
                                    let mut st = state.lock().unwrap();
                                    st.width = frame.width;
                                    st.height = frame.height;
                                    st.fps = frames as f32 / started.elapsed().as_secs_f32().max(0.001);
                                    st.frame = Some(Arc::new(frame));
                                    st.running = true;
                                    st.error = None;
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    // Decoder reset + keyframe request; keep stream alive.
                                    decoder = HevcDecoder::new();
                                    fir_seq = fir_seq.wrapping_add(1);
                                    let _ = video_udp.send_to(rtcp_dest, rtcp::build_keyframe_request(our_ssrc, "adistudio", media_ssrc, &[], fir_seq)).await;
                                    if frames == 0 {
                                        status(&format!("HEVC decode problem: {e}"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            dg = audio_udp.recv() => {
                if dg.is_ok() {
                    // Codec unconfirmed on-device (reported AAC-ELD);
                    // counted, not faked into the mixer.
                    audio_packets += 1;
                    let _ = audio_packets;
                }
            }
            _ = rctl_tick.tick() => {
                if media_ssrc != 0 {
                    let clock = (started.elapsed().as_millis() & 0xffff) as u16;
                    let _ = video_udp.send_to(rtcp_dest, rtcp::build_rctl(our_ssrc, clock, frames.min(0xffff) as u16, highest_seq)).await;
                }
                if frames > 0 && last_frame_at.elapsed() > Duration::from_secs(10) {
                    break Err("iPhone USB: no frames for 10s (cable unplugged or iPhone locked?). Retrying...".into());
                }
            }
            _ = live_tick.tick() => {
                if media_ssrc != 0 {
                    let block = rtcp::ReportBlock {
                        source_ssrc: media_ssrc,
                        fraction_lost: 0,
                        cumulative_lost: 0,
                        highest_seq: highest_seq as u32,
                        jitter: 0,
                        lsr: 0,
                        dlsr: 0,
                    };
                    let _ = video_udp.send_to(rtcp_dest, rtcp::build_liveness(our_ssrc, "adistudio", &[block])).await;
                }
            }
        }
    };

    let _ = client.stop_media_stream().await;
    result
}

// ---------------------------------------------------------------------
// HEVC decode: Media Foundation decoder MFT on Windows.
// ---------------------------------------------------------------------

#[cfg(windows)]
struct HevcDecoder {
    inner: Option<mf_hevc::Decoder>,
    init_error: Option<String>,
}

#[cfg(windows)]
impl HevcDecoder {
    fn new() -> Self {
        match mf_hevc::Decoder::new() {
            Ok(d) => Self {
                inner: Some(d),
                init_error: None,
            },
            Err(e) => Self {
                inner: None,
                init_error: Some(e),
            },
        }
    }
    fn decode(&mut self, annex_b: &[u8]) -> Result<Option<Frame>, String> {
        match &mut self.inner {
            Some(d) => d.decode(annex_b),
            None => Err(self
                .init_error
                .clone()
                .unwrap_or_else(|| "no HEVC decoder".into())),
        }
    }
}

#[cfg(not(windows))]
struct HevcDecoder;

#[cfg(not(windows))]
impl HevcDecoder {
    fn new() -> Self {
        Self
    }
    fn decode(&mut self, _annex_b: &[u8]) -> Result<Option<Frame>, String> {
        Err("HEVC decode uses Media Foundation on Windows; this build cannot decode the iPhone stream.".into())
    }
}

#[cfg(windows)]
mod mf_hevc {
    use super::{nv12_to_rgba, Frame};
    use windows::core::GUID;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };

    fn err(what: &str, e: windows::core::Error) -> String {
        format!("{what}: {e}")
    }

    pub struct Decoder {
        transform: IMFTransform,
        width: u32,
        height: u32,
        stride: u32,
        sample_time: i64,
        com_owned: bool,
    }

    impl Drop for Decoder {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.com_owned {
                    CoUninitialize();
                }
            }
        }
    }

    fn make_type(subtype: GUID) -> Result<IMFMediaType, String> {
        let ty = unsafe { MFCreateMediaType() }.map_err(|e| err("MFCreateMediaType", e))?;
        unsafe {
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| err("SetGUID major", e))?;
            ty.SetGUID(&MF_MT_SUBTYPE, &subtype)
                .map_err(|e| err("SetGUID subtype", e))?;
        }
        Ok(ty)
    }

    impl Decoder {
        pub fn new() -> Result<Self, String> {
            let com_owned = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
                .map_err(|e| err("MFStartup", e))?;

            // Enumerate HEVC -> NV12 decoder MFTs (system HEVC decoder;
            // may need the HEVC Video Extensions on some laptops).
            let input = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_HEVC,
            };
            let output = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            unsafe {
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_DECODER,
                    MFT_ENUM_FLAG_SORTANDFILTER,
                    Some(&input),
                    Some(&output),
                    &mut ptr,
                    &mut count,
                )
            }
            .map_err(|e| err("MFTEnumEx HEVC decoder", e))?;
            let mut activates = Vec::new();
            if !ptr.is_null() {
                for i in 0..count as usize {
                    if let Some(act) = unsafe { std::ptr::read(ptr.add(i)) } {
                        activates.push(act);
                    }
                }
                unsafe { CoTaskMemFree(Some(ptr as *const _)) };
            }
            let activate = activates.into_iter().next().ok_or_else(|| {
                "No HEVC decoder found. Install 'HEVC Video Extensions' from the Microsoft Store, or use AirPlay / Mobile Cast.".to_string()
            })?;
            let transform: IMFTransform = unsafe { activate.ActivateObject() }
                .map_err(|e| err("ActivateObject HEVC decoder", e))?;

            let in_type = make_type(MFVideoFormat_HEVC)?;
            unsafe { transform.SetInputType(0, &in_type, 0) }
                .map_err(|e| err("SetInputType HEVC", e))?;
            let out_type = make_type(MFVideoFormat_NV12)?;
            // Output size unknown until SPS arrives; the decoder
            // signals MF_E_TRANSFORM_STREAM_CHANGE, handled in decode.
            let _ = unsafe { transform.SetOutputType(0, &out_type, 0) };
            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }
            Ok(Self {
                transform,
                width: 0,
                height: 0,
                stride: 0,
                sample_time: 0,
                com_owned,
            })
        }

        fn refresh_output_type(&mut self) -> Result<(), String> {
            // Pick the first available NV12 output type.
            for i in 0..16 {
                let ty = match unsafe { self.transform.GetOutputAvailableType(0, i) } {
                    Ok(t) => t,
                    Err(_) => break,
                };
                let subtype = unsafe { ty.GetGUID(&MF_MT_SUBTYPE) }.unwrap_or_default();
                if subtype != MFVideoFormat_NV12 {
                    continue;
                }
                unsafe { self.transform.SetOutputType(0, &ty, 0) }
                    .map_err(|e| err("SetOutputType NV12", e))?;
                if let Ok(size) = unsafe { ty.GetUINT64(&MF_MT_FRAME_SIZE) } {
                    self.width = (size >> 32) as u32;
                    self.height = (size & 0xffff_ffff) as u32;
                }
                self.stride = unsafe { ty.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                    .unwrap_or(self.width);
                if self.stride == 0 {
                    self.stride = self.width;
                }
                return Ok(());
            }
            Err("HEVC decoder offers no NV12 output type.".into())
        }

        pub fn decode(&mut self, annex_b: &[u8]) -> Result<Option<Frame>, String> {
            // Feed one access unit.
            let sample = unsafe { MFCreateSample() }.map_err(|e| err("MFCreateSample", e))?;
            let buffer = unsafe { MFCreateMemoryBuffer(annex_b.len() as u32) }
                .map_err(|e| err("MFCreateMemoryBuffer", e))?;
            unsafe {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut max_len = 0u32;
                let mut cur_len = 0u32;
                buffer
                    .Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
                    .map_err(|e| err("buffer Lock", e))?;
                std::ptr::copy_nonoverlapping(annex_b.as_ptr(), ptr, annex_b.len());
                buffer.Unlock().map_err(|e| err("buffer Unlock", e))?;
                buffer
                    .SetCurrentLength(annex_b.len() as u32)
                    .map_err(|e| err("SetCurrentLength", e))?;
                sample
                    .AddBuffer(&buffer)
                    .map_err(|e| err("AddBuffer", e))?;
                let _ = sample.SetSampleTime(self.sample_time);
                let _ = sample.SetSampleDuration(333_333);
            }
            self.sample_time += 333_333;
            match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_NOTACCEPTING => {}
                Err(e) => return Err(err("HEVC ProcessInput", e)),
            }

            // Drain one output frame if ready.
            for _ in 0..4 {
                let info = unsafe { self.transform.GetOutputStreamInfo(0) }
                    .map_err(|e| err("GetOutputStreamInfo", e))?;
                let out_sample =
                    unsafe { MFCreateSample() }.map_err(|e| err("MFCreateSample out", e))?;
                if info.cbSize > 0 {
                    let out_buf = unsafe { MFCreateMemoryBuffer(info.cbSize) }
                        .map_err(|e| err("MFCreateMemoryBuffer out", e))?;
                    unsafe { out_sample.AddBuffer(&out_buf) }
                        .map_err(|e| err("AddBuffer out", e))?;
                }
                let mut out = MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(Some(out_sample)),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                };
                let mut status = 0u32;
                let hr = unsafe {
                    self.transform
                        .ProcessOutput(0, std::slice::from_mut(&mut out), &mut status)
                };
                let sample_out = unsafe { std::mem::ManuallyDrop::take(&mut out.pSample) };
                match hr {
                    Ok(()) => {
                        let Some(s) = sample_out else {
                            return Ok(None);
                        };
                        if self.width == 0 {
                            let _ = self.refresh_output_type();
                        }
                        let buf = unsafe { s.ConvertToContiguousBuffer() }
                            .map_err(|e| err("ConvertToContiguousBuffer", e))?;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut max_len = 0u32;
                        let mut cur_len = 0u32;
                        unsafe {
                            buf.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
                                .map_err(|e| err("out Lock", e))?;
                        }
                        let data =
                            unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) }.to_vec();
                        unsafe {
                            let _ = buf.Unlock();
                        }
                        return Ok(nv12_to_rgba(&data, self.width, self.height, self.stride));
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.refresh_output_type()?;
                        continue;
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                        return Ok(None);
                    }
                    Err(e) => return Err(err("HEVC ProcessOutput", e)),
                }
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_version_gate() {
        assert!(ios_supports_coredevice("17.4"));
        assert!(ios_supports_coredevice("17.4.1"));
        assert!(ios_supports_coredevice("18.0"));
        assert!(!ios_supports_coredevice("17.3.1"));
        assert!(!ios_supports_coredevice("16.7"));
        assert!(!ios_supports_coredevice("junk"));
    }

    #[test]
    fn nv12_conversion() {
        // 2x2, stride 2: Y=235 (white-ish), U=V=128 -> near white.
        let data = vec![235, 235, 235, 235, 128, 128];
        let f = nv12_to_rgba(&data, 2, 2, 2).unwrap();
        assert_eq!((f.width, f.height), (2, 2));
        assert!(f.rgba[0] > 250 && f.rgba[1] > 250 && f.rgba[2] > 250);
        assert_eq!(f.rgba[3], 255);
        // Black: Y=16.
        let data = vec![16, 16, 16, 16, 128, 128];
        let f = nv12_to_rgba(&data, 2, 2, 2).unwrap();
        assert!(f.rgba[0] < 5);
        // Too short -> None, no panic.
        assert!(nv12_to_rgba(&[0u8; 3], 2, 2, 2).is_none());
    }

    #[test]
    fn depacketizer_annex_b_au() {
        use idevice::core_device::display_stream::HevcDepacketizer;
        let mut depack = HevcDepacketizer::new();
        let mk = |nal_type: u8, body: &[u8]| {
            let mut p = vec![(nal_type << 1) & 0x7e, 0x01];
            p.extend_from_slice(body);
            p
        };
        depack.push(1, 9000, &mk(32, &[0xaa])); // VPS
        depack.push(2, 9000, &mk(33, &[0xbb])); // SPS
        depack.push(3, 9000, &mk(34, &[0xcc])); // PPS
        depack.push(4, 9000, &mk(19, &[0xdd, 0xee])); // IRAP
        let au = depack.take_output();
        assert!(depack.has_parameter_sets());
        assert!(au.starts_with(&[0, 0, 0, 1]));
        assert!(au.windows(2).any(|w| w == [0x26, 0x01])); // IRAP NAL header
    }
}
