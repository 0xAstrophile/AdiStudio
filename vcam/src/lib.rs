//! AdiStudio virtual camera media source DLL (Windows 11).
//! Registered under HKLM by the installer; MFCreateVirtualCamera in
//! the app creates the camera with this CLSID. Frames come from
//! %ProgramData%\AdiStudio\vcam-frame.bin written by the app
//! (u32 w, u32 h, u64 seq, BGRA). Without a frame, black is served
//! so consumers never hang.

#![cfg(windows)]

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;

pub const CLSID_VCAM: GUID = GUID::from_u128(0xad157d10_2026_4a11_9b01_000000000001);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FPS: u32 = 30;

fn frame_path() -> std::path::PathBuf {
    let base = std::env::var("ProgramData").unwrap_or_else(|_| ".".into());
    std::path::PathBuf::from(base)
        .join("AdiStudio")
        .join("vcam-frame.bin")
}

fn read_frame_bgra() -> Vec<u8> {
    let mut out = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    if let Ok(data) = std::fs::read(frame_path()) {
        if data.len() >= 16 {
            let w = u32::from_le_bytes(data[0..4].try_into().unwrap());
            let h = u32::from_le_bytes(data[4..8].try_into().unwrap());
            let pixels = &data[16..];
            if w > 0 && h > 0 && pixels.len() >= (w * h * 4) as usize {
                // nearest-neighbour scale to 1280x720 (letterbox-free stretch)
                for y in 0..HEIGHT {
                    let sy = (y * h / HEIGHT).min(h - 1);
                    for x in 0..WIDTH {
                        let sx = (x * w / WIDTH).min(w - 1);
                        let si = ((sy * w + sx) * 4) as usize;
                        let di = ((y * WIDTH + x) * 4) as usize;
                        out[di..di + 4].copy_from_slice(&pixels[si..si + 4]);
                    }
                }
            }
        }
    }
    out
}

fn make_media_type() -> Result<IMFMediaType> {
    unsafe {
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        mt.SetUINT64(
            &MF_MT_FRAME_SIZE,
            ((WIDTH as u64) << 32) | HEIGHT as u64,
        )?;
        mt.SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1)?;
        mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        Ok(mt)
    }
}

fn make_stream_descriptor() -> Result<IMFStreamDescriptor> {
    unsafe {
        let mt = make_media_type()?;
        let sd = MFCreateStreamDescriptor(0, &[Some(mt)])?;
        let handler = sd.GetMediaTypeHandler()?;
        handler.SetCurrentMediaType(&make_media_type()?)?;
        Ok(sd)
    }
}

// ---------- event generator delegation ----------

struct EventQueue(IMFMediaEventQueue);
impl EventQueue {
    fn new() -> Self {
        Self(unsafe { MFCreateEventQueue().expect("event queue") })
    }
    fn queue(&self, met: u32) {
        unsafe {
            let _ = self.0.QueueEventParamVar(
                met,
                &GUID::zeroed(),
                S_OK,
                &PROPVARIANT::default(),
            );
        }
    }
}

macro_rules! impl_event_generator {
    ($ty:ty, $field:ident) => {
        impl IMFMediaEventGenerator_Impl for $ty {
            fn GetEvent(
                &self,
                dwflags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
            ) -> Result<IMFMediaEvent> {
                unsafe { self.$field.0.GetEvent(dwflags.0 as u32) }
            }
            fn BeginGetEvent(
                &self,
                pcallback: Ref<IMFAsyncCallback>,
                punkstate: Ref<IUnknown>,
            ) -> Result<()> {
                unsafe { self.$field.0.BeginGetEvent(pcallback.ok()?, punkstate.as_ref()) }
            }
            fn EndGetEvent(&self, presult: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
                unsafe { self.$field.0.EndGetEvent(presult.ok()?) }
            }
            fn QueueEvent(
                &self,
                met: u32,
                guidextendedtype: *const GUID,
                hrstatus: HRESULT,
                pvvalue: *const PROPVARIANT,
            ) -> Result<()> {
                unsafe {
                    self.$field.0.QueueEventParamVar(
                        met,
                        &*guidextendedtype,
                        hrstatus,
                        &*pvvalue,
                    )
                }
            }
        }
    };
}

// ---------- media stream ----------

#[implement(IMFMediaStream)]
struct VCamStream {
    events: EventQueue,
    source: Mutex<Option<IMFMediaSource>>,
    descriptor: IMFStreamDescriptor,
    sample_time: AtomicI64,
    started: Mutex<bool>,
}
impl_event_generator!(VCamStream_Impl, events);

impl IMFMediaStream_Impl for VCamStream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        self.source
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| Error::from_hresult(E_FAIL))
    }
    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        Ok(self.descriptor.clone())
    }
    fn RequestSample(&self, _ptoken: Ref<IUnknown>) -> Result<()> {
        unsafe {
            let frame = read_frame_bgra();
            let buffer = MFCreateMemoryBuffer(frame.len() as u32)?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            let mut cur_len = 0u32;
            buffer.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), ptr, frame.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(frame.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let dur = 10_000_000i64 / FPS as i64;
            let t = self.sample_time.fetch_add(dur, Ordering::SeqCst);
            sample.SetSampleTime(t)?;
            sample.SetSampleDuration(dur)?;
            self.events.0.QueueEventParamUnk(
                MEMediaSample.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &sample.cast::<IUnknown>()?,
            )?;
        }
        Ok(())
    }
}

// ---------- media source ----------

#[implement(IMFMediaSource)]
struct VCamSource {
    events: EventQueue,
    stream: IMFMediaStream,
    stream_obj: ComObject<VCamStream>,
}
impl_event_generator!(VCamSource_Impl, events);

impl VCamSource {
    fn new() -> ComObject<Self> {
        let descriptor = make_stream_descriptor().expect("stream descriptor");
        let stream_obj = ComObject::new(VCamStream {
            events: EventQueue::new(),
            source: Mutex::new(None),
            descriptor,
            sample_time: AtomicI64::new(0),
            started: Mutex::new(false),
        });
        let stream: IMFMediaStream = stream_obj.to_interface();
        let source = ComObject::new(VCamSource {
            events: EventQueue::new(),
            stream,
            stream_obj,
        });
        let source_iface: IMFMediaSource = source.to_interface();
        *source.stream_obj.source.lock().unwrap() = Some(source_iface);
        source
    }
}

impl IMFMediaSource_Impl for VCamSource_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }
    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        unsafe {
            let sd = make_stream_descriptor()?;
            let pd = MFCreatePresentationDescriptor(Some(&[Some(sd)]))?;
            pd.SelectStream(0)?;
            Ok(pd)
        }
    }
    fn Start(
        &self,
        _pd: Ref<IMFPresentationDescriptor>,
        _time_format: *const GUID,
        _start_pos: *const PROPVARIANT,
    ) -> Result<()> {
        *self.stream_obj.started.lock().unwrap() = true;
        self.stream_obj.events.queue(MEStreamStarted.0 as u32);
        self.events.queue(MESourceStarted.0 as u32);
        // announce the stream
        unsafe {
            let _ = self.events.0.QueueEventParamUnk(
                MENewStream.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &self.stream.cast::<IUnknown>()?,
            );
        }
        Ok(())
    }
    fn Stop(&self) -> Result<()> {
        *self.stream_obj.started.lock().unwrap() = false;
        self.stream_obj.events.queue(MEStreamStopped.0 as u32);
        self.events.queue(MESourceStopped.0 as u32);
        Ok(())
    }
    fn Pause(&self) -> Result<()> {
        self.events.queue(MESourcePaused.0 as u32);
        Ok(())
    }
    fn Shutdown(&self) -> Result<()> {
        unsafe {
            let _ = self.events.0.Shutdown();
            let _ = self.stream_obj.events.0.Shutdown();
        }
        Ok(())
    }
}

// ---------- activate ----------

#[implement(IMFActivate)]
struct VCamActivate {
    attrs: IMFAttributes,
    source: Mutex<Option<ComObject<VCamSource>>>,
}

impl VCamActivate {
    fn new() -> ComObject<Self> {
        let attrs = unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 4).expect("attributes");
            attrs.expect("attributes")
        };
        ComObject::new(Self {
            attrs,
            source: Mutex::new(None),
        })
    }
}

macro_rules! delegate_attrs {
    () => {
        fn GetItem(&self, k: *const GUID, v: *mut PROPVARIANT) -> Result<()> {
            unsafe { self.attrs.GetItem(&*k, Some(v)) }
        }
        fn GetItemType(&self, k: *const GUID) -> Result<MF_ATTRIBUTE_TYPE> {
            unsafe { self.attrs.GetItemType(&*k) }
        }
        fn CompareItem(&self, k: *const GUID, v: *const PROPVARIANT) -> Result<BOOL> {
            unsafe { self.attrs.CompareItem(&*k, &*v) }
        }
        fn Compare(&self, theirs: Ref<IMFAttributes>, t: MF_ATTRIBUTES_MATCH_TYPE) -> Result<BOOL> {
            unsafe { self.attrs.Compare(theirs.ok()?, t) }
        }
        fn GetUINT32(&self, k: *const GUID) -> Result<u32> {
            unsafe { self.attrs.GetUINT32(&*k) }
        }
        fn GetUINT64(&self, k: *const GUID) -> Result<u64> {
            unsafe { self.attrs.GetUINT64(&*k) }
        }
        fn GetDouble(&self, k: *const GUID) -> Result<f64> {
            unsafe { self.attrs.GetDouble(&*k) }
        }
        fn GetGUID(&self, k: *const GUID) -> Result<GUID> {
            unsafe { self.attrs.GetGUID(&*k) }
        }
        fn GetStringLength(&self, k: *const GUID) -> Result<u32> {
            unsafe { self.attrs.GetStringLength(&*k) }
        }
        fn GetString(&self, k: *const GUID, buf: PWSTR, size: u32, len: *mut u32) -> Result<()> {
            unsafe { self.attrs.GetString(&*k, std::slice::from_raw_parts_mut(buf.0, size as usize), Some(len)) }
        }
        fn GetAllocatedString(&self, k: *const GUID, buf: *mut PWSTR, len: *mut u32) -> Result<()> {
            unsafe { self.attrs.GetAllocatedString(&*k, buf, len) }
        }
        fn GetBlobSize(&self, k: *const GUID) -> Result<u32> {
            unsafe { self.attrs.GetBlobSize(&*k) }
        }
        fn GetBlob(&self, k: *const GUID, buf: *mut u8, size: u32, out: *mut u32) -> Result<()> {
            unsafe { self.attrs.GetBlob(&*k, std::slice::from_raw_parts_mut(buf, size as usize), Some(out)) }
        }
        fn GetAllocatedBlob(&self, k: *const GUID, buf: *mut *mut u8, size: *mut u32) -> Result<()> {
            unsafe { self.attrs.GetAllocatedBlob(&*k, buf, size) }
        }
        fn GetUnknown(&self, k: *const GUID, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
            unsafe {
                let unk: IUnknown = self.attrs.GetUnknown(&*k)?;
                unk.query(&*riid, ppv).ok()
            }
        }
        fn SetItem(&self, k: *const GUID, v: *const PROPVARIANT) -> Result<()> {
            unsafe { self.attrs.SetItem(&*k, &*v) }
        }
        fn DeleteItem(&self, k: *const GUID) -> Result<()> {
            unsafe { self.attrs.DeleteItem(&*k) }
        }
        fn DeleteAllItems(&self) -> Result<()> {
            unsafe { self.attrs.DeleteAllItems() }
        }
        fn SetUINT32(&self, k: *const GUID, v: u32) -> Result<()> {
            unsafe { self.attrs.SetUINT32(&*k, v) }
        }
        fn SetUINT64(&self, k: *const GUID, v: u64) -> Result<()> {
            unsafe { self.attrs.SetUINT64(&*k, v) }
        }
        fn SetDouble(&self, k: *const GUID, v: f64) -> Result<()> {
            unsafe { self.attrs.SetDouble(&*k, v) }
        }
        fn SetGUID(&self, k: *const GUID, v: *const GUID) -> Result<()> {
            unsafe { self.attrs.SetGUID(&*k, &*v) }
        }
        fn SetString(&self, k: *const GUID, v: &PCWSTR) -> Result<()> {
            unsafe { self.attrs.SetString(&*k, *v) }
        }
        fn SetBlob(&self, k: *const GUID, buf: *const u8, size: u32) -> Result<()> {
            unsafe { self.attrs.SetBlob(&*k, std::slice::from_raw_parts(buf, size as usize)) }
        }
        fn SetUnknown(&self, k: *const GUID, v: Ref<IUnknown>) -> Result<()> {
            unsafe { self.attrs.SetUnknown(&*k, v.ok()?) }
        }
        fn LockStore(&self) -> Result<()> {
            unsafe { self.attrs.LockStore() }
        }
        fn UnlockStore(&self) -> Result<()> {
            unsafe { self.attrs.UnlockStore() }
        }
        fn GetCount(&self) -> Result<u32> {
            unsafe { self.attrs.GetCount() }
        }
        fn GetItemByIndex(&self, i: u32, k: *mut GUID, v: *mut PROPVARIANT) -> Result<()> {
            unsafe { self.attrs.GetItemByIndex(i, &mut *k, Some(v)) }
        }
        fn CopyAllItems(&self, dest: Ref<IMFAttributes>) -> Result<()> {
            unsafe { self.attrs.CopyAllItems(dest.ok()?) }
        }
    };
}

impl IMFAttributes_Impl for VCamActivate_Impl {
    delegate_attrs!();
}

impl IMFActivate_Impl for VCamActivate_Impl {
    fn ActivateObject(&self, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
        unsafe {
            let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
        }
        let mut guard = self.source.lock().unwrap();
        if guard.is_none() {
            *guard = Some(VCamSource::new());
        }
        let source = guard.as_ref().unwrap();
        let iface: IMFMediaSource = source.to_interface();
        unsafe {
            iface.query(&*riid, ppv).ok()
        }
    }
    fn ShutdownObject(&self) -> Result<()> {
        if let Some(source) = self.source.lock().unwrap().take() {
            let iface: IMFMediaSource = source.to_interface();
            unsafe {
                let _ = iface.Shutdown();
            }
        }
        Ok(())
    }
    fn DetachObject(&self) -> Result<()> {
        Ok(())
    }
}

// ---------- class factory + DLL exports ----------

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        riid: *const GUID,
        ppv: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if outer.is_some() {
            return Err(Error::from_hresult(CLASS_E_NOAGGREGATION));
        }
        let activate = VCamActivate::new();
        let iface: IMFActivate = activate.to_interface();
        unsafe { iface.query(&*riid, ppv).ok() }
    }
    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

#[no_mangle]
pub extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut core::ffi::c_void,
) -> HRESULT {
    unsafe {
        if rclsid.is_null() || *rclsid != CLSID_VCAM {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory = ComObject::new(Factory);
        let iface: IClassFactory = factory.to_interface();
        match iface.query(&*riid, ppv).ok() {
            Ok(()) => S_OK,
            Err(e) => e.code(),
        }
    }
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

fn dll_path() -> Option<String> {
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    unsafe {
        let mut buf = vec![0u16; 1024];
        let len = GetModuleFileNameW(None, &mut buf);
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn set_reg_value(path: &str, name: Option<&str>, value: &str) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyW(HKEY_LOCAL_MACHINE, &HSTRING::from(path), &mut key).ok()?;
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
        let name_h = name.map(HSTRING::from);
        let result = RegSetValueExW(
            key,
            name_h.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null()),
            None,
            REG_SZ,
            Some(&bytes),
        );
        let _ = RegCloseKey(key);
        result.ok()
    }
}

#[no_mangle]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    let Some(path) = dll_path() else {
        return E_FAIL;
    };
    let clsid = "{AD157D10-2026-4A11-9B01-000000000001}";
    let base = format!(r"Software\Classes\CLSID\{clsid}");
    let results = [
        set_reg_value(&base, None, "AdiStudio Virtual Camera"),
        set_reg_value(&format!(r"{base}\InProcServer32"), None, &path),
        set_reg_value(
            &format!(r"{base}\InProcServer32"),
            Some("ThreadingModel"),
            "Both",
        ),
    ];
    for r in results {
        if let Err(e) = r {
            return e.code();
        }
    }
    S_OK
}

#[no_mangle]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    let clsid = "{AD157D10-2026-4A11-9B01-000000000001}";
    unsafe {
        let _ = RegDeleteTreeW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(format!(r"Software\Classes\CLSID\{clsid}")),
        );
    }
    S_OK
}
