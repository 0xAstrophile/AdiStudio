//! Virtual camera (Windows 11 official path): MFCreateVirtualCamera
//! with a registered COM media-source DLL (adistudio_vcam.dll, built
//! from vcam/ in this repo and registered by the installer under
//! HKLM). The app publishes program frames to a shared frame file the
//! DLL reads. On non-Windows / Windows 10 this reports honestly.

use crate::compose::Frame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const VCAM_CLSID: &str = "{AD157D10-2026-4A11-9B01-000000000001}";
static ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_WRITE: Mutex<Option<Instant>> = Mutex::new(None);

pub fn frame_file_path() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var("ProgramData").unwrap_or_else(|_| ".".into());
        std::path::PathBuf::from(base)
            .join("AdiStudio")
            .join("vcam-frame.bin")
    }
    #[cfg(not(windows))]
    {
        std::env::temp_dir().join("adistudio-vcam-frame.bin")
    }
}

/// Publish latest program frame for the virtual camera DLL.
/// Format: u32 width, u32 height, u64 sequence, then BGRA bytes.
pub fn publish_frame(frame: &Frame) {
    if !ENABLED.load(Ordering::SeqCst) {
        return;
    }
    {
        let mut last = LAST_WRITE.lock().unwrap();
        if let Some(t) = *last {
            if t.elapsed() < Duration::from_millis(33) {
                return;
            }
        }
        *last = Some(Instant::now());
    }
    let path = frame_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut buf = Vec::with_capacity(16 + frame.rgba.len());
    buf.extend_from_slice(&frame.width.to_le_bytes());
    buf.extend_from_slice(&frame.height.to_le_bytes());
    buf.extend_from_slice(
        &std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
            .to_le_bytes(),
    );
    for px in frame.rgba.chunks_exact(4) {
        buf.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let tmp = path.with_extension("bin.tmp");
    if std::fs::write(&tmp, &buf).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

#[cfg(windows)]
struct SendCam(windows::Win32::Media::MediaFoundation::IMFVirtualCamera);
#[cfg(windows)]
unsafe impl Send for SendCam {}
#[cfg(windows)]
static VCAM: Mutex<Option<SendCam>> = Mutex::new(None);

/// Start the Windows virtual camera. Requires Windows 11 and the
/// installer-registered adistudio_vcam.dll media source.
pub fn start() -> Result<String, String> {
    #[cfg(windows)]
    {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::Media::MediaFoundation::*;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        unsafe {
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
            // Load mfsensorgroup.dll dynamically so AdiStudio still
            // starts on Windows 10 (where virtual cameras do not exist).
            let lib = LoadLibraryW(&HSTRING::from("mfsensorgroup.dll")).map_err(|_| {
                "Virtual camera needs Windows 11 (mfsensorgroup.dll not found).".to_owned()
            })?;
            type CreateFn = unsafe extern "system" fn(
                MFVirtualCameraType,
                MFVirtualCameraLifetime,
                MFVirtualCameraAccess,
                PCWSTR,
                PCWSTR,
                *const windows::core::GUID,
                u32,
                *mut *mut core::ffi::c_void,
            ) -> windows::core::HRESULT;
            let proc = GetProcAddress(
                lib,
                windows::core::s!("MFCreateVirtualCamera"),
            )
            .ok_or("MFCreateVirtualCamera not available on this Windows version.")?;
            let create: CreateFn = std::mem::transmute(proc);
            let name = HSTRING::from("AdiStudio");
            let clsid = HSTRING::from(VCAM_CLSID);
            let mut cam_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            create(
                MFVirtualCameraType_SoftwareCameraSource,
                MFVirtualCameraLifetime_Session,
                MFVirtualCameraAccess_CurrentUser,
                PCWSTR(name.as_ptr()),
                PCWSTR(clsid.as_ptr()),
                std::ptr::null(),
                0,
                &mut cam_ptr,
            )
            .ok()
            .map_err(|e| {
                format!(
                    "Virtual camera could not start (needs Windows 11 and AdiStudio installed with the virtual camera component): {e}"
                )
            })?;
            let cam: IMFVirtualCamera =
                windows::core::Interface::from_raw(cam_ptr);
            cam.Start(None)
                .map_err(|e| format!("Virtual camera start failed: {e}"))?;
            *VCAM.lock().unwrap() = Some(SendCam(cam));
        }
        ENABLED.store(true, Ordering::SeqCst);
        Ok("Virtual camera started: AdiStudio Windows Virtual Camera".into())
    }
    #[cfg(not(windows))]
    {
        Err("Virtual camera is a Windows 11 feature; not available on this OS.".into())
    }
}

pub fn stop() {
    ENABLED.store(false, Ordering::SeqCst);
    #[cfg(windows)]
    {
        if let Some(SendCam(cam)) = VCAM.lock().unwrap().take() {
            unsafe {
                let _ = cam.Shutdown();
            }
        }
    }
}
