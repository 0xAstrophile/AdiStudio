//! AdiStudio-VstHost: isolated helper that hosts the user's own
//! officially installed ReaStream VST2 plug-in (ReaPlugs) and streams
//! its output as interleaved float32 stereo PCM on stdout to the
//! AdiStudio mixer. AdiStudio never bundles Cockos/Steinberg code or
//! binaries; the plug-in DLL is the user's own installation, loaded
//! in this separate process so a plug-in crash cannot take the LIVE
//! down. ABI definitions below are functional interface facts written
//! by us; no Steinberg SDK headers/code are copied.
//!
//! Usage: AdiStudio-VstHost.exe <path-to-plugin.dll> [seconds]
//! Status lines go to stderr; stdout is pure PCM.

#[cfg(not(windows))]
fn main() {
    eprintln!("AdiStudio-VstHost is Windows-only (VST2 plug-ins are Windows DLLs).");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::run());
}

#[cfg(windows)]
mod win {
    use std::ffi::{c_char, c_void, CString};
    use std::io::Write;
    use windows::core::PCSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress, LoadLibraryA};
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub type AudioMasterCallback = unsafe extern "C" fn(
        effect: *mut AEffect,
        opcode: i32,
        index: i32,
        value: isize,
        ptr: *mut c_void,
        opt: f32,
    ) -> isize;

    pub type DispatcherProc = unsafe extern "C" fn(
        effect: *mut AEffect,
        opcode: i32,
        index: i32,
        value: isize,
        ptr: *mut c_void,
        opt: f32,
    ) -> isize;
    pub type ProcessProc = unsafe extern "C" fn(
        effect: *mut AEffect,
        inputs: *mut *mut f32,
        outputs: *mut *mut f32,
        sample_frames: i32,
    );
    pub type SetParameterProc =
        unsafe extern "C" fn(effect: *mut AEffect, index: i32, parameter: f32);
    pub type GetParameterProc = unsafe extern "C" fn(effect: *mut AEffect, index: i32) -> f32;

    /// VST2 AEffect layout (functional ABI fact).
    #[repr(C)]
    pub struct AEffect {
        pub magic: i32,
        pub dispatcher: Option<DispatcherProc>,
        pub process: Option<ProcessProc>,
        pub set_parameter: Option<SetParameterProc>,
        pub get_parameter: Option<GetParameterProc>,
        pub num_programs: i32,
        pub num_params: i32,
        pub num_inputs: i32,
        pub num_outputs: i32,
        pub flags: i32,
        pub resvd1: isize,
        pub resvd2: isize,
        pub initial_delay: i32,
        pub real_qualities: i32,
        pub off_qualities: i32,
        pub io_ratio: f32,
        pub object: *mut c_void,
        pub user: *mut c_void,
        pub unique_id: i32,
        pub version: i32,
        pub process_replacing: Option<ProcessProc>,
        pub process_replacing_double: Option<ProcessProc>,
        pub future: [u8; 56],
    }

    const EFF_OPEN: i32 = 0;
    const EFF_CLOSE: i32 = 1;
    const EFF_SET_SAMPLE_RATE: i32 = 10;
    const EFF_SET_BLOCK_SIZE: i32 = 11;
    const EFF_MAINS_CHANGED: i32 = 12;
    const EFF_EDIT_GET_RECT: i32 = 13;
    const EFF_EDIT_OPEN: i32 = 14;
    const EFF_EDIT_CLOSE: i32 = 15;
    const EFF_EDIT_IDLE: i32 = 19;
    const EFF_GET_EFFECT_NAME: i32 = 45;
    const EFF_GET_VENDOR_STRING: i32 = 47;
    const EFF_CAN_DO: i32 = 51;
    const EFF_GET_VST_VERSION: i32 = 58;

    unsafe extern "C" fn audio_master(
        _effect: *mut AEffect,
        opcode: i32,
        _index: i32,
        _value: isize,
        _ptr: *mut c_void,
        _opt: f32,
    ) -> isize {
        match opcode {
            1 => 2400,   // audioMasterVersion -> VST 2.4
            15 => 48000, // audioMasterGetSampleRate
            16 => 512,   // audioMasterGetBlockSize
            6 => 0,      // audioMasterGetTime (no transport)
            36 => 1,     // audioMasterCanDo: accept
            _ => 0,
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcA(hwnd, msg, wparam, lparam) }
    }

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().collect();
        let Some(plugin_path) = args.get(1) else {
            eprintln!("usage: AdiStudio-VstHost.exe <plugin.dll> [seconds]");
            return 2;
        };
        let seconds: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        match run_inner(plugin_path, seconds) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("VST host error: {e}");
                1
            }
        }
    }

    fn run_inner(plugin_path: &str, seconds: f64) -> Result<(), String> {
        unsafe {
            let cpath = CString::new(plugin_path).map_err(|_| "bad plugin path")?;
            let lib = LoadLibraryA(PCSTR(cpath.as_ptr() as *const u8))
                .map_err(|e| format!("could not load plug-in DLL: {e}"))?;
            let main_proc = GetProcAddress(lib, PCSTR(b"VSTPluginMain\0".as_ptr()))
                .or_else(|| GetProcAddress(lib, PCSTR(b"main\0".as_ptr())))
                .ok_or("plug-in has no VSTPluginMain export (not a VST2 plug-in?)")?;
            type PluginMain = unsafe extern "C" fn(AudioMasterCallback) -> *mut AEffect;
            let plugin_main: PluginMain = std::mem::transmute(main_proc);
            let effect = plugin_main(audio_master);
            if effect.is_null() {
                return Err("plug-in returned null AEffect".into());
            }
            if (*effect).magic != i32::from_be_bytes(*b"VstP") {
                return Err("plug-in AEffect magic mismatch (not VST2)".into());
            }
            let dispatcher = (*effect).dispatcher.ok_or("plug-in has no dispatcher")?;
            let mut name_buf = [0u8; 64];
            dispatcher(
                effect,
                EFF_GET_EFFECT_NAME,
                0,
                0,
                name_buf.as_mut_ptr() as *mut c_void,
                0.0,
            );
            let mut vendor_buf = [0u8; 64];
            dispatcher(
                effect,
                EFF_GET_VENDOR_STRING,
                0,
                0,
                vendor_buf.as_mut_ptr() as *mut c_void,
                0.0,
            );
            let cstr = |b: &[u8]| {
                let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
                String::from_utf8_lossy(&b[..end]).to_string()
            };
            eprintln!(
                "VST host: {} by {} ({} in / {} out, vst version {})",
                cstr(&name_buf),
                cstr(&vendor_buf),
                (*effect).num_inputs,
                (*effect).num_outputs,
                dispatcher(effect, EFF_GET_VST_VERSION, 0, 0, std::ptr::null_mut(), 0.0)
            );
            dispatcher(effect, EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
            dispatcher(
                effect,
                EFF_SET_SAMPLE_RATE,
                0,
                0,
                std::ptr::null_mut(),
                48000.0,
            );
            dispatcher(
                effect,
                EFF_SET_BLOCK_SIZE,
                0,
                512,
                std::ptr::null_mut(),
                0.0,
            );
            dispatcher(effect, EFF_MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);
            let _ = dispatcher(
                effect,
                EFF_CAN_DO,
                0,
                0,
                b"receiveVstEvents\0".as_ptr() as *mut c_void,
                0.0,
            );

            // Editor window (user sets Identifier + Receive + Enabled
            // in the official plug-in UI).
            let class_name = CString::new("AdiStudioVstHost").unwrap();
            let hinstance = GetModuleHandleA(None).unwrap_or_default();
            let wc = WNDCLASSA {
                hInstance: hinstance.into(),
                lpfnWndProc: Some(wnd_proc),
                lpszClassName: PCSTR(class_name.as_ptr() as *const u8),
                ..Default::default()
            };
            RegisterClassA(&wc);
            let title = CString::new("AdiStudio - ReaStream VST (official plug-in)").unwrap();
            let hwnd = match CreateWindowExA(
                WINDOW_EX_STYLE(0),
                PCSTR(class_name.as_ptr() as *const u8),
                PCSTR(title.as_ptr() as *const u8),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                640,
                420,
                None,
                None,
                Some(hinstance.into()),
                None,
            ) {
                Ok(h) => Some(h),
                Err(e) => {
                    eprintln!(
                        "VST host: editor window unavailable ({e}); audio continues without editor"
                    );
                    None
                }
            };
            let mut rect_ptr: *mut c_void = std::ptr::null_mut();
            dispatcher(
                effect,
                EFF_EDIT_GET_RECT,
                0,
                0,
                &mut rect_ptr as *mut _ as *mut c_void,
                0.0,
            );
            if let Some(hwnd) = hwnd {
                dispatcher(effect, EFF_EDIT_OPEN, 0, 0, hwnd.0 as *mut c_void, 0.0);
            }
            eprintln!("VST host: editor open; streaming PCM to AdiStudio");

            let process = (*effect)
                .process_replacing
                .or((*effect).process)
                .ok_or("plug-in has no processReplacing")?;
            let num_in = (*effect).num_inputs.max(0) as usize;
            let num_out = (*effect).num_outputs.max(0) as usize;
            if num_out == 0 {
                return Err("plug-in reports no audio outputs".into());
            }
            const BLOCK: usize = 512;
            let mut in_bufs: Vec<Vec<f32>> = (0..num_in.max(1)).map(|_| vec![0.0; BLOCK]).collect();
            let mut out_bufs: Vec<Vec<f32>> = (0..num_out).map(|_| vec![0.0; BLOCK]).collect();
            let mut in_ptrs: Vec<*mut f32> = in_bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
            let mut out_ptrs: Vec<*mut f32> = out_bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
            let stdout = std::io::stdout();
            let mut sink = stdout.lock();
            let start = std::time::Instant::now();
            let mut msg = MSG::default();
            loop {
                while PeekMessageA(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        dispatcher(effect, EFF_EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
                        dispatcher(effect, EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
                        dispatcher(effect, EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
                        return Ok(());
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageA(&msg);
                }
                for b in out_bufs.iter_mut() {
                    b.iter_mut().for_each(|s| *s = 0.0);
                }
                process(
                    effect,
                    in_ptrs.as_mut_ptr(),
                    out_ptrs.as_mut_ptr(),
                    BLOCK as i32,
                );
                // interleaved stereo f32 (duplicate mono, take L/R)
                let mut bytes = Vec::with_capacity(BLOCK * 8);
                for i in 0..BLOCK {
                    let l = out_bufs[0][i];
                    let r = if num_out > 1 { out_bufs[1][i] } else { l };
                    bytes.extend_from_slice(&l.to_le_bytes());
                    bytes.extend_from_slice(&r.to_le_bytes());
                }
                if sink.write_all(&bytes).is_err() {
                    break; // AdiStudio closed the pipe
                }
                let _ = sink.flush();
                dispatcher(effect, EFF_EDIT_IDLE, 0, 0, std::ptr::null_mut(), 0.0);
                if seconds > 0.0 && start.elapsed().as_secs_f64() >= seconds {
                    break;
                }
                // pace to realtime 512/48000
                std::thread::sleep(std::time::Duration::from_micros(9_000));
            }
            dispatcher(effect, EFF_EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
            dispatcher(effect, EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
            dispatcher(effect, EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
            Ok(())
        }
    }
}
