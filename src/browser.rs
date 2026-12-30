//! Browser Source: realtime rendering of a web page (alert widgets,
//! overlays, stats pages) via the system Chromium-family browser
//! (Microsoft Edge on Windows 11, Chrome/Chromium elsewhere) driven
//! over the Chrome DevTools Protocol (CDP).
//!
//! AdiStudio's UI/core stays native Rust with no WebView/Electron;
//! only this isolated source spawns the browser, headless, with its
//! own throwaway profile directory. Frames stream in realtime with
//! `Page.startScreencast` (JPEG, or PNG when transparency is on) —
//! the page's own JS/WebSocket/canvas animation runs continuously,
//! unlike a screenshot re-render. The WebSocket + CDP client here is
//! written from scratch on `std` networking (no new dependency);
//! it only ever talks to 127.0.0.1 on an ephemeral port.
//!
//! Page audio: media elements are captured in-page via
//! captureStream + ScriptProcessor and POSTed as float32 PCM to a
//! loopback listener that feeds the mixer browser channel. WebAudio
//! graphs that never touch a media element may not be captured.
//! Killing the source kills the
//! browser process we spawned; on Windows a Job Object would also
//! reap renderer grandchildren if the main process hangs — that
//! needs the `Win32_System_JobObjects` windows-crate feature, which
//! is not enabled yet (see BROWSER_MEDIA_GAP.md).

use crate::capture::SharedProvider;
use crate::compose::Frame;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Browser Source settings. `run_browser` (the original API) uses
/// the defaults; `run_browser_cfg` takes these explicitly.
#[derive(Clone, Debug)]
#[allow(dead_code)] // hooked into capture.rs by parent
pub struct BrowserConfig {
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// 0 = uncapped (as fast as the page paints / screencast sends).
    pub fps_cap: u32,
    /// Transparent page background (PNG screencast + alpha), for
    /// overlay widgets that composite over the scene.
    pub transparent: bool,
    /// Optional CSS injected into the page after load (OBS parity).
    pub custom_css: String,
    /// JPEG quality 1..=100 for opaque screencast frames.
    pub jpeg_quality: u32,
    /// Optional JS expression evaluated ~10x/s in the page (Adi AI
    /// head stage: mouth level / colour / gift from AdiStudio).
    pub live_eval: Option<fn() -> String>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            width: 1280,
            height: 720,
            fps_cap: 30,
            transparent: false,
            custom_css: String::new(),
            jpeg_quality: 80,
            live_eval: None,
        }
    }
}

/// Live controls the UI can poke while the source runs. The browser
/// thread drains these between screencast frames.
#[derive(Clone, Debug, Default)]
#[allow(dead_code)] // hooked into capture.rs by parent
pub struct BrowserControl {
    pub reload: bool,
    pub resize: Option<(u32, u32)>,
    pub navigate: Option<String>,
}

#[allow(dead_code)] // hooked into capture.rs by parent
pub type SharedBrowserControl = Arc<Mutex<BrowserControl>>;

pub fn browser_engine_available() -> bool {
    browser_path().is_some()
}

fn browser_path() -> Option<String> {
    browser_candidates().into_iter().next()
}

/// Every usable Chromium-family browser, best first. 1.0.48: the
/// stage browser sometimes exits with code 0 during startup on
/// Windows (Edge handing the launch to an already-running Edge /
/// relaunching itself for the compat layer) and retrying the exact
/// same binary the exact same way never recovers -- Adi's Pak Guru
/// stage stayed on "Menunggu Pak Guru AI..." forever. Recovery now
/// rotates to the next installed browser (Edge -> Chrome) and
/// escalates launch flags instead of repeating the failed launch.
fn browser_candidates() -> Vec<String> {
    // Explicit override (also used by tests / portable installs).
    if let Ok(p) = std::env::var("ADISTUDIO_BROWSER") {
        if !p.trim().is_empty() {
            return vec![p];
        }
    }
    let mut out: Vec<String> = Vec::new();
    #[cfg(windows)]
    {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for c in candidates {
            if std::path::Path::new(c).exists() && !out.iter().any(|x| x == c) {
                out.push(c.to_owned());
            }
        }
    }
    #[cfg(not(windows))]
    {
        for c in [
            "microsoft-edge",
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "chrome",
        ] {
            if std::process::Command::new("which")
                .arg(c)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
                && !out.iter().any(|x| x == c)
            {
                out.push(c.to_owned());
            }
        }
    }
    out
}

/// Pure rotation helper (tested): next candidate index, wrapping.
fn next_candidate(idx: usize, len: usize) -> usize {
    if len == 0 { 0 } else { (idx + 1) % len }
}

/// Pure recovery backoff (tested): fast first retries so a stage
/// that died at startup reappears in well under a second when the
/// next strategy works, capped at 4 s -- never the old 10 s crawl
/// that made "reconnecting" look permanent.
fn recovery_backoff(failures: u32) -> Duration {
    let ms = 300u64.saturating_mul(1u64 << failures.min(4));
    Duration::from_millis(ms.min(4_000))
}

/// Extra launch flags per recovery attempt (tested). Attempt 0 is
/// the normal launch plus anti-handoff flags; later attempts move
/// rendering to software GL, then drop the sandbox as a last resort
/// for the isolated throwaway profile (local stage page only).
fn recovery_flags(attempt: u32) -> Vec<&'static str> {
    let mut flags = vec![
        // Edge relaunching itself (compat layer / startup boost /
        // background mode) is the exit-code-0-at-startup signature:
        // the spawned process exits cleanly and no DevTools port
        // ever appears. These keep the spawned process the browser.
        "--edge-skip-compat-layer-relaunch",
        "--disable-background-mode",
        "--no-service-autorun",
        "--disable-sync",
        "--disable-component-update",
        "--disable-default-apps",
        "--metrics-recording-only",
        "--password-store=basic",
    ];
    if attempt >= 1 {
        // GPU process trouble can also kill startup; software GL
        // still paints the WebGL stage (slower, but it appears).
        flags.push("--use-angle=swiftshader");
        flags.push("--enable-unsafe-swiftshader");
    }
    if attempt >= 2 {
        flags.push("--disable-gpu-sandbox");
        flags.push("--no-sandbox");
    }
    flags
}

/// True when the failure happened before any frame could exist, so
/// rotating browser/flags is worthwhile (vs a mid-session crash,
/// where the same browser usually restarts fine).
fn is_startup_failure(err: &str) -> bool {
    err.contains("exited during startup")
        || err.contains("did not open its DevTools port")
        || err.contains("could not start browser")
        || err.contains("no page target")
}

/// 1.0.52 stage frame interval (pure, tested). Speaking/gift
/// keeps the full cap at governor level 0 so the mouth chews in
/// sync; idle drops to ~8 fps. When the engine governor sheds
/// non-LIVE work first (level >= 1), the stage eases before any
/// LIVE frame is dropped: speaking 24 fps at level 1, 20 fps at
/// level >= 2 (still smooth mouth motion), idle 5/4/3 fps.
/// Non-adaptive sources (plain Browser Source) always use base.
pub(crate) fn stage_interval(
    base: Duration,
    adaptive: bool,
    speaking_or_gift: bool,
    perf_level: u8,
) -> Duration {
    if !adaptive || base == Duration::ZERO {
        return base;
    }
    if speaking_or_gift {
        match perf_level {
            0 => base,
            1 => base.max(Duration::from_millis(42)),
            _ => base.max(Duration::from_millis(50)),
        }
    } else {
        match perf_level {
            0 => Duration::from_millis(125),
            1 => Duration::from_millis(200),
            2 => Duration::from_millis(250),
            _ => Duration::from_millis(333),
        }
    }
}

/// Live-eval (mouth level) cadence matching stage_interval:
/// evaluating faster than frames are acked only burns CPU in
/// both processes.
pub(crate) fn live_eval_interval(speaking_or_gift: bool, perf_level: u8) -> Duration {
    if speaking_or_gift {
        match perf_level {
            0 => Duration::from_millis(33),
            1 => Duration::from_millis(42),
            _ => Duration::from_millis(50),
        }
    } else if perf_level >= 1 {
        Duration::from_millis(250)
    } else {
        Duration::from_millis(150)
    }
}

fn url_ok(url: &str) -> bool {
    url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("file://")
        || url == "about:blank"
}

static AUDIO_SINK: Mutex<Option<crate::audio::SharedAudio>> = Mutex::new(None);
static AUDIO_PORT: AtomicU64 = AtomicU64::new(0);
pub static BROWSER_AUDIO_PACKETS: AtomicU64 = AtomicU64::new(0);

/// Register the mixer sink for browser page audio (capture.rs).
pub fn set_browser_audio_sink(audio: crate::audio::SharedAudio) {
    *AUDIO_SINK.lock().unwrap() = Some(audio);
    ensure_audio_listener();
}

fn ensure_audio_listener() -> u16 {
    let existing = AUDIO_PORT.load(Ordering::SeqCst);
    if existing != 0 {
        return existing as u16;
    }
    let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 0)) else {
        return 0;
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    AUDIO_PORT.store(port as u64, Ordering::SeqCst);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
                let mut raw = Vec::new();
                let mut chunk = [0u8; 16384];
                // read headers then body per Content-Length
                let mut header_end = None;
                while header_end.is_none() {
                    match stream.read(&mut chunk) {
                        Ok(0) => return,
                        Ok(n) => {
                            raw.extend_from_slice(&chunk[..n]);
                            header_end =
                                raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
                        }
                        Err(_) => return,
                    }
                }
                let header_end = header_end.unwrap();
                let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
                let content_len: usize = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        (k.trim().eq_ignore_ascii_case("content-length"))
                            .then(|| v.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                while raw.len() - header_end < content_len {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => raw.extend_from_slice(&chunk[..n]),
                        Err(_) => break,
                    }
                }
                let body = &raw[header_end..(header_end + content_len).min(raw.len())];
                if body.len() >= 8 && body.len() % 4 == 0 {
                    let samples: Vec<f32> = body
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                        .filter(|s| s.is_finite())
                        .collect();
                    if let Some(sink) = AUDIO_SINK.lock().unwrap().clone() {
                        crate::audio::push_browser_audio(&sink, &samples);
                        BROWSER_AUDIO_PACKETS.fetch_add(1, Ordering::SeqCst);
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            });
        }
    });
    port
}

/// JS injected after load: capture every media element's audio and
/// stream float32 stereo PCM to the loopback listener. Elements are
/// muted after capture so audio does not double through speakers.
fn audio_hook_js(_port: u16) -> String {
    format!(
        r#"(()=>{{if(window.__adiAudio)return;window.__adiAudio=1;
        const ctx=new (window.AudioContext||window.webkitAudioContext)({{sampleRate:48000}});
        const seen=new WeakSet();ctx.resume();setInterval(()=>ctx.resume(),500);if(window.adiAudio)window.adiAudio('DIAG:'+ctx.state);
        function hook(el){{if(seen.has(el))return;seen.add(el);
          try{{const stream=el.captureStream?el.captureStream():el.mozCaptureStream();
          const src=ctx.createMediaStreamSource(stream);
          const proc=ctx.createScriptProcessor(4096,2,2);
          proc.onaudioprocess=e=>{{const l=e.inputBuffer.getChannelData(0);
            const r=e.inputBuffer.numberOfChannels>1?e.inputBuffer.getChannelData(1):l;
            const out=new Float32Array(l.length*2);
            for(let i=0;i<l.length;i++){{out[i*2]=l[i];out[i*2+1]=r[i];}}
            const bytes=new Uint8Array(out.buffer);let bin='';
            for(let i=0;i<bytes.length;i+=8192){{bin+=String.fromCharCode.apply(null,bytes.subarray(i,i+8192));}}
            if(window.adiAudio)window.adiAudio(btoa(bin));}};
          const mute=ctx.createGain();mute.gain.value=0;src.connect(proc);proc.connect(mute);mute.connect(ctx.destination);
          if(el.paused)el.play().catch(()=>{{}});}}catch(err){{if(window.adiAudio)window.adiAudio('DIAGERR:'+err);}}}}
        function scan(){{document.querySelectorAll('audio,video').forEach(hook);}}
        scan();setInterval(scan,1000);
        new MutationObserver(scan).observe(document.documentElement,{{childList:true,subtree:true}});
        }})()"#
    )
}

/// JS installed before page scripts run (addScriptToEvaluateOnNewDocument):
/// tap WebAudio-only graphs (oscillators, AudioBufferSource, worklets)
/// that media-element captureStream cannot see. Any node connected to
/// the context destination also feeds a ScriptProcessor tap that
/// streams float32 stereo PCM through the adiAudio binding. The
/// original connection is preserved, so page behaviour is unchanged;
/// cross-origin media elements remain blocked by the browser itself.
fn webaudio_hook_js() -> &'static str {
    r#"(()=>{if(window.__adiWebAudio)return;window.__adiWebAudio=1;
    const OrigAC=window.AudioContext||window.webkitAudioContext;if(!OrigAC)return;
    const taps=new WeakMap();
    const origConnect=AudioNode.prototype.connect;
    function tap(ctx){let t=taps.get(ctx);if(t)return t;
      try{const proc=ctx.createScriptProcessor(4096,2,2);
      proc.onaudioprocess=e=>{const l=e.inputBuffer.getChannelData(0);
        const r=e.inputBuffer.numberOfChannels>1?e.inputBuffer.getChannelData(1):l;
        let peak=0;for(let i=0;i<l.length;i++){const a=Math.abs(l[i]);if(a>peak)peak=a;}
        if(peak<0.0001)return;
        const out=new Float32Array(l.length*2);
        for(let i=0;i<l.length;i++){out[i*2]=l[i];out[i*2+1]=r[i];}
        const bytes=new Uint8Array(out.buffer);let bin='';
        for(let i=0;i<bytes.length;i+=8192){bin+=String.fromCharCode.apply(null,bytes.subarray(i,i+8192));}
        if(window.adiAudio)window.adiAudio(btoa(bin));};
      const mute=ctx.createGain();mute.gain.value=0;
      t={proc:proc};taps.set(ctx,t);
      origConnect.call(proc,mute);origConnect.call(mute,ctx.destination);
      setInterval(()=>{if(ctx.state==='suspended')ctx.resume().catch(()=>{});},500);
      }catch(err){if(window.adiAudio)window.adiAudio('DIAGERR:webaudio '+err);t=null;}
      return t;}
    if(window.adiAudio)window.adiAudio('DIAG:webaudio hook installed');
    AudioNode.prototype.connect=function(dest,...rest){
      const result=origConnect.call(this,dest,...rest);
        const t=tap(this.context);
        if(t&&this!==t.proc){origConnect.call(this,t.proc);}
      }}catch(err){}
      return result;};
    })()"#
}

/// Original API (capture.rs calls this): 1280x720, 30 fps cap.
pub fn run_browser(state: SharedProvider, stop: Arc<AtomicBool>, url: &str) {
    let cfg = BrowserConfig {
        url: url.to_owned(),
        ..Default::default()
    };
    run_browser_cfg(state, stop, &cfg, None);
}

/// Realtime CDP browser source with explicit config + live control.
/// Blocks until `stop` is set; reconnects (with backoff) if the
/// browser process dies, so a crashed widget recovers on its own.
#[allow(dead_code)] // hooked into capture.rs by parent
pub fn run_browser_cfg(
    state: SharedProvider,
    stop: Arc<AtomicBool>,
    cfg: &BrowserConfig,
    control: Option<SharedBrowserControl>,
) {
    let url = cfg.url.trim().to_owned();
    if url.is_empty() {
        let mut st = state.lock().unwrap();
        st.error = Some("Enter a Browser Source URL in Properties.".into());
        st.running = false;
        return;
    }
    if !url_ok(&url) {
        let mut st = state.lock().unwrap();
        st.error = Some("Browser Source URL must start with http://, https:// or file://".into());
        st.running = false;
        return;
    }
    let candidates = browser_candidates();
    if candidates.is_empty() {
        let mut st = state.lock().unwrap();
        st.error = Some(
            "Browser Source needs Microsoft Edge or Chrome (Edge is preinstalled on Windows 11); not found."
                .into(),
        );
        st.running = false;
        return;
    };
    {
        let mut st = state.lock().unwrap();
        st.running = true;
        st.error = None;
        st.status = Some("Menyalakan browser kepala (Edge)…".into());
        st.width = cfg.width;
        st.height = cfg.height;
    }
    let mut failures: u32 = 0;
    let mut candidate_idx: usize = 0;
    let mut current_url = url;
    let mut size = (cfg.width.max(16), cfg.height.max(16));
    while !stop.load(Ordering::SeqCst) {
        let frames_before = state.lock().unwrap().frames_received;
        let browser = candidates[candidate_idx % candidates.len()].clone();
        match run_session(
            &state,
            &stop,
            &browser,
            failures,
            cfg,
            &mut current_url,
            &mut size,
            control.as_ref(),
        ) {
            Ok(()) => break, // stop requested, clean exit
            Err(e) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                // A session that actually produced frames was
                // healthy: reset escalation so a later crash starts
                // from the normal launch again.
                if state.lock().unwrap().frames_received > frames_before {
                    failures = 0;
                    candidate_idx = 0;
                }
                let startup = is_startup_failure(&e);
                {
                    let mut st = state.lock().unwrap();
                    st.error = Some(format!(
                        "Browser Source disconnected ({e}); reconnecting automatically…"
                    ));
                    st.fps = 0.0;
                }
                // Startup death (exit 0, no DevTools port): do not
                // repeat the identical launch -- rotate to the next
                // installed browser and escalate flags next try.
                if startup {
                    candidate_idx = next_candidate(candidate_idx, candidates.len());
                }
                let wait = recovery_backoff(failures);
                failures = failures.saturating_add(1);
                // interruptible backoff
                let until = Instant::now() + wait;
                while Instant::now() < until && !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }
    let mut st = state.lock().unwrap();
    st.running = false;
    st.fps = 0.0;
}

static SESSION_SEQ: AtomicU64 = AtomicU64::new(0);

/// One browser process + CDP session. Ok(()) = stopped on request.
fn run_session(
    state: &SharedProvider,
    stop: &Arc<AtomicBool>,
    browser: &str,
    attempt: u32,
    cfg: &BrowserConfig,
    current_url: &mut String,
    size: &mut (u32, u32),
    control: Option<&SharedBrowserControl>,
) -> Result<(), String> {
    let seq = SESSION_SEQ.fetch_add(1, Ordering::SeqCst);
    // Truly unique profile per attempt: a leftover browser process
    // still holding the previous profile makes the next launch hand
    // off to it and exit 0 without a DevTools port (the 1.0.47
    // "Menunggu Pak Guru AI..." forever failure). Pid+seq alone
    // repeats across app restarts, so add a nanosecond stamp.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let profile = std::env::temp_dir().join(format!(
        "adistudio-browser-{}-{}-{}",
        std::process::id(),
        seq,
        stamp
    ));
    std::fs::create_dir_all(&profile)
        .map_err(|e| format!("could not create browser profile dir: {e}"))?;

    let mut cmd = std::process::Command::new(browser);
    cmd.args([
        "--headless=new",
        "--remote-debugging-address=127.0.0.1",
        "--remote-debugging-port=0",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--hide-scrollbars",
        "--autoplay-policy=no-user-gesture-required",
        "--force-device-scale-factor=1",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
    ])
    .arg(format!("--user-data-dir={}", profile.display()))
    .arg(format!("--window-size={},{}", size.0, size.1));
    #[cfg(not(windows))]
    {
        // Software rendering on Linux/headless; on Windows let Edge
        // use the GPU rasterizer (much faster screencast at 720p+).
        // WebGL pages (Adi AI head) render black with --disable-gpu;
        // SwiftShader software GL paints them correctly.
        cmd.arg("--enable-unsafe-swiftshader");
        cmd.arg("--use-angle=swiftshader");
        cmd.arg("--disable-dev-shm-usage");
        // Chromium refuses to run sandboxed as root (containers/CI).
        if is_root() {
            cmd.arg("--no-sandbox");
        }
    }
    for flag in recovery_flags(attempt) {
        cmd.arg(flag);
    }
    // Capture stderr instead of discarding it: when the browser
    // dies at startup its own last words are the diagnosis, and
    // they now ride along in the error shown on the stage.
    let stderr_log = profile.join("stderr.log");
    let stderr_file = std::fs::File::create(&stderr_log).ok();
    cmd.arg("about:blank")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(match stderr_file {
            Some(f) => std::process::Stdio::from(f),
            None => std::process::Stdio::null(),
        });
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start browser ({browser}): {e}"))?;

    let result = session_inner(
        state,
        stop,
        cfg,
        current_url,
        size,
        control,
        &profile,
        &mut child,
    );

    // Clean kill: ask nicely via CDP already done inside on stop;
    // force-kill whatever remains and reap it.
    let _ = child.kill();
    let _ = child.wait();
    let result = match result {
        Err(e) if is_startup_failure(&e) => {
            let tail = std::fs::read_to_string(&stderr_log)
                .ok()
                .map(|t| {
                    let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
                    lines[lines.len().saturating_sub(2)..].join(" | ")
                })
                .filter(|t| !t.is_empty())
                .map(|t| {
                    let mut t = t;
                    if t.len() > 280 {
                        t.truncate(280);
                    }
                    format!(" [{t}]")
                })
                .unwrap_or_default();
            Err(format!("{e}{tail}"))
        }
        other => other,
    };
    for _ in 0..10 {
        if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    result
}

#[cfg(not(windows))]
fn is_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1).map(|v| v == "0"))
        })
        .unwrap_or(false)
}

/// Decode one screencast frame (base64 JPEG/PNG) into the
/// provider state. Scratch buffer reused across frames.
fn publish_screencast(
    state: &SharedProvider,
    data: &str,
    scratch: &mut Vec<u8>,
    frames: &mut u32,
    fps_since: &mut Instant,
) -> bool {
    if base64_decode_into(data, scratch).is_none() {
        return false;
    }
    let Ok(img) = image::load_from_memory(scratch) else {
        return false;
    };
    let rgba = img.into_rgba8(); // 1.0.39: no extra copy
    let (w, h) = (rgba.width(), rgba.height());
    *frames += 1;
    let mut st = state.lock().unwrap();
    st.width = w;
    st.height = h;
    st.frame = Some(Arc::new(Frame {
        width: w,
        height: h,
        rgba: rgba.into_raw(),
    }));
    st.error = None;
    st.status = None;
    st.frames_received += 1;
    st.last_frame = Some(Instant::now());
    if fps_since.elapsed() >= Duration::from_secs(1) {
        st.fps = *frames as f32 / fps_since.elapsed().as_secs_f32();
        *frames = 0;
        *fps_since = Instant::now();
    }
    true
}

/// Ack a screencast frame, paced on an absolute grid when
/// capped (sleep overshoot absorbed by the next ack instead of
/// drifting the stage below its cap / jittering the mouth).
fn ack_screencast(
    cdp: &mut Cdp,
    session_id: serde_json::Value,
    pacer: &mut crate::engine::FramePacer,
    epoch: Instant,
    interval: Duration,
) -> Result<(), String> {
    if interval > Duration::ZERO {
        let wait = pacer.pace_from_last(Instant::now().duration_since(epoch), interval);
        if wait > Duration::ZERO {
            crate::engine::wait_until(Instant::now() + wait, Duration::ZERO);
        }
    }
    cdp.send(
        "Page.screencastFrameAck",
        serde_json::json!({ "sessionId": session_id }),
    )?;
    Ok(())
}

fn session_inner(
    state: &SharedProvider,
    stop: &Arc<AtomicBool>,
    cfg: &BrowserConfig,
    current_url: &mut String,
    size: &mut (u32, u32),
    control: Option<&SharedBrowserControl>,
    profile: &std::path::Path,
    child: &mut std::process::Child,
) -> Result<(), String> {
    // DevToolsActivePort: "<port>\n/devtools/browser/<id>\n"
    let port_file = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(20);
    let port: u16 = loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("browser exited during startup ({status})"));
        }
        if let Ok(text) = std::fs::read_to_string(&port_file) {
            if let Some(p) = text
                .lines()
                .next()
                .and_then(|l| l.trim().parse::<u16>().ok())
            {
                break p;
            }
        }
        if Instant::now() > deadline {
            return Err("browser did not open its DevTools port in 20s".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    // Find the page target's WebSocket URL.
    let ws_url = {
        let mut found = None;
        for _ in 0..40 {
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            if let Ok(body) = http_get(port, "/json/list") {
                if let Ok(targets) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(arr) = targets.as_array() {
                        for t in arr {
                            if t.get("type").and_then(|v| v.as_str()) == Some("page") {
                                if let Some(u) =
                                    t.get("webSocketDebuggerUrl").and_then(|v| v.as_str())
                                {
                                    found = Some(u.to_owned());
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        found.ok_or("no page target in browser DevTools list")?
    };

    if std::env::var_os("ADISTUDIO_BROWSER_DEBUG").is_some() {
        eprintln!("[browser-debug] devtools port={port} ws={ws_url}");
    }
    let mut cdp = Cdp::connect(&ws_url)?;
    cdp.call("Page.enable", serde_json::json!({}))?;
    let _ = cdp.call("Runtime.enable", serde_json::json!({}));
    let _ = cdp.call(
        "Runtime.addBinding",
        serde_json::json!({ "name": "adiAudio" }),
    );
    // Headless pages start unfocused/backgrounded; screencast
    // refuses ("Not attached to an active page") until activated.
    let _ = cdp.call("Page.bringToFront", serde_json::json!({}));
    let _ = cdp.call(
        "Emulation.setFocusEmulationEnabled",
        serde_json::json!({ "enabled": true }),
    );
    apply_viewport(&mut cdp, cfg, *size)?;
    // Install the WebAudio tap before any page script runs so
    // oscillator/buffer graphs are captured, not just media elements.
    match cdp.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({ "source": webaudio_hook_js() }),
    ) {
        Ok(v) => {
            if std::env::var_os("ADISTUDIO_BROWSER_DEBUG").is_some() {
                eprintln!("[browser-debug] addScript ok: {v}");
            }
        }
        Err(e) => {
            if std::env::var_os("ADISTUDIO_BROWSER_DEBUG").is_some() {
                eprintln!("[browser-debug] addScript failed: {e}");
            }
        }
    }
    cdp.call("Page.navigate", serde_json::json!({ "url": current_url }))?;
    // Wait for the navigation to commit/load before starting the
    // screencast; starting it mid-navigation fails with
    // "Not attached to an active page" on headless Chromium.
    {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            match cdp.next_message(Duration::from_millis(100))? {
                Some(msg) => {
                    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                    if method == "Page.loadEventFired" {
                        cdp.queued_events.push(msg);
                        break;
                    }
                }
                None => {
                    if Instant::now() > deadline {
                        break; // slow page: screencast anyway
                    }
                }
            }
        }
    }
    let _ = cdp.call("Page.bringToFront", serde_json::json!({}));
    // Retry: activation can lag the load event slightly.
    let mut attempt = 0;
    loop {
        match start_screencast(&mut cdp, cfg, *size) {
            Ok(()) => break,
            Err(e) => {
                attempt += 1;
                if attempt >= 10 || stop.load(Ordering::SeqCst) {
                    return Err(e);
                }
                let _ = cdp.call("Page.bringToFront", serde_json::json!({}));
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }

    // Adaptive stage pacing (1.0.37, governor-aware 1.0.52):
    // speaking/gift at full cap so the mouth chews in sync, idle
    // LISTENING ~8 fps; under CPU saturation the stage eases
    // before any LIVE frame is shed (see stage_interval).
    let stage_adaptive = cfg.live_eval.is_some();
    let frame_interval = if cfg.fps_cap > 0 {
        Duration::from_secs_f64(1.0 / cfg.fps_cap as f64)
    } else {
        Duration::ZERO
    };
    let mut ack_pacer = crate::engine::FramePacer::default();
    let session_epoch = Instant::now();
    let mut decode_scratch: Vec<u8> = Vec::new();
    let mut frames: u32 = 0;
    let mut fps_since = Instant::now();
    let mut got_frame = false;
    let mut last_live_eval = Instant::now() - Duration::from_millis(200);

    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = cdp.call("Page.close", serde_json::json!({}));
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("browser process exited ({status})"));
        }
        // Drain live controls.
        if let Some(ctl) = control {
            let (reload, resize, navigate) = {
                let mut c = ctl.lock().unwrap();
                (
                    std::mem::take(&mut c.reload),
                    c.resize.take(),
                    c.navigate.take(),
                )
            };
            if let Some((w, h)) = resize {
                *size = (w.max(16), h.max(16));
                apply_viewport(&mut cdp, cfg, *size)?;
                let _ = cdp.call("Page.stopScreencast", serde_json::json!({}));
                start_screencast(&mut cdp, cfg, *size)?;
            }
            if let Some(u) = navigate {
                if url_ok(u.trim()) {
                    *current_url = u.trim().to_owned();
                    cdp.call("Page.navigate", serde_json::json!({ "url": current_url }))?;
                } else {
                    state.lock().unwrap().error = Some(
                        "Browser Source URL must start with http://, https:// or file://".into(),
                    );
                }
            } else if reload {
                cdp.call("Page.reload", serde_json::json!({ "ignoreCache": false }))?;
            }
        }

        // One hud snapshot per iteration (it clones ~20 strings),
        // shared by the eval cadence and the ack interval below.
        let stage_active = if stage_adaptive {
            let hud_now = crate::cohost::hud();
            hud_now.speaking() || hud_now.gift_active() || hud_now.stage_active_at(Instant::now())
        } else {
            false
        };
        if let Some(eval) = cfg.live_eval {
            let eval_interval =
                live_eval_interval(stage_active, crate::engine::perf_level());
            if last_live_eval.elapsed() >= eval_interval {
                last_live_eval = Instant::now();
                let _ = cdp.send(
                    "Runtime.evaluate",
                    serde_json::json!({ "expression": eval() }),
                );
            }
        }
        let event = match cdp.next_event(Duration::from_millis(50)) {
            Ok(Some(m)) => m,
            Ok(None) => continue, // timeout tick: re-check stop/control
            Err(e) => return Err(e),
        };
        // Fast path: screencast frame sliced straight out of the
        // raw message -- no serde Value copy of the base64 frame.
        let mut msg = match event {
            CdpEvent::Raw(text) => {
                if let Some((session_id, data)) = extract_screencast(&text) {
                    let session_id = serde_json::json!(session_id);
                    // Uncapped: ack first so the browser paints the
                    // next frame while we decode this one. Capped:
                    // ack after decode + pacing, which is the cap.
                    if frame_interval == Duration::ZERO {
                        ack_screencast(
                            &mut cdp,
                            session_id.clone(),
                            &mut ack_pacer,
                            session_epoch,
                            Duration::ZERO,
                        )?;
                    }
                    if publish_screencast(
                        state,
                        data,
                        &mut decode_scratch,
                        &mut frames,
                        &mut fps_since,
                    ) {
                        got_frame = true;
                    }
                    if frame_interval > Duration::ZERO {
                        let interval = stage_interval(
                            frame_interval,
                            stage_adaptive,
                            stage_active,
                            crate::engine::perf_level(),
                        );
                        ack_screencast(
                            &mut cdp,
                            session_id,
                            &mut ack_pacer,
                            session_epoch,
                            interval,
                        )?;
                    }
                    continue;
                }
                match serde_json::from_str::<serde_json::Value>(&text) {
                    Ok(v) => v,
                    Err(e) => return Err(format!("bad CDP message: {e}")),
                }
            }
            CdpEvent::Queued(v) => v,
        };
        // 1.0.41: take params out by remove, never cloned -- a
        // screencastFrame params object carries the whole base64
        // frame, so cloning it copied the frame every tick.
        let mut params = msg
            .as_object_mut()
            .and_then(|o| o.remove("params"))
            .unwrap_or_default();
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        if std::env::var_os("ADISTUDIO_BROWSER_DEBUG").is_some() {
            eprintln!("[browser-debug] event: {method}");
        }
        match method {
            "Page.screencastFrame" => {
                // Queued-event path (frame seen during a CDP call);
                // fresh frames take the raw fast path above.
                let session_id = params
                    .as_object_mut()
                    .and_then(|o| o.remove("sessionId"))
                    .unwrap_or_default();
                if frame_interval == Duration::ZERO {
                    ack_screencast(
                        &mut cdp,
                        session_id.clone(),
                        &mut ack_pacer,
                        session_epoch,
                        Duration::ZERO,
                    )?;
                }
                if let Some(serde_json::Value::String(data)) =
                    params.as_object_mut().and_then(|o| o.remove("data"))
                {
                    if publish_screencast(
                        state,
                        &data,
                        &mut decode_scratch,
                        &mut frames,
                        &mut fps_since,
                    ) {
                        got_frame = true;
                    }
                }
                if frame_interval > Duration::ZERO {
                    let interval = stage_interval(
                        frame_interval,
                        stage_adaptive,
                        stage_active,
                        crate::engine::perf_level(),
                    );
                    ack_screencast(
                        &mut cdp,
                        session_id,
                        &mut ack_pacer,
                        session_epoch,
                        interval,
                    )?;
                }
            }
            "Page.loadEventFired" => {
                let port = ensure_audio_listener();
                if port != 0 {
                    let _ = cdp.send(
                        "Runtime.evaluate",
                        serde_json::json!({ "expression": audio_hook_js(port) }),
                    );
                }
                if !cfg.custom_css.trim().is_empty() {
                    let css = serde_json::to_string(&cfg.custom_css).unwrap_or_default();
                    let expr = format!(
                        "(()=>{{let s=document.getElementById('adistudio-css');\
                         if(!s){{s=document.createElement('style');s.id='adistudio-css';\
                         document.documentElement.appendChild(s);}}s.textContent={css};}})()"
                    );
                    let _ = cdp.send(
                        "Runtime.evaluate",
                        serde_json::json!({ "expression": expr }),
                    );
                }
            }
            "Runtime.bindingCalled" => {
                if params.get("name").and_then(|v| v.as_str()) == Some("adiAudio") {
                    if let Some(serde_json::Value::String(payload)) =
                        params.as_object_mut().and_then(|o| o.remove("payload"))
                    {
                        if payload.starts_with("DIAG") {
                            if std::env::var_os("ADISTUDIO_BROWSER_DEBUG").is_some() {
                                eprintln!("[browser-audio] {payload}");
                            }
                        } else if base64_decode_into(&payload, &mut decode_scratch).is_some() {
                            let bytes = &decode_scratch;
                            if bytes.len() >= 8 && bytes.len() % 4 == 0 {
                                let samples: Vec<f32> = bytes
                                    .chunks_exact(4)
                                    .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                                    .filter(|s| s.is_finite())
                                    .collect();
                                if let Some(sink) = AUDIO_SINK.lock().unwrap().clone() {
                                    crate::audio::push_browser_audio(&sink, &samples);
                                    BROWSER_AUDIO_PACKETS.fetch_add(1, Ordering::SeqCst);
                                }
                            }
                        }
                    }
                }
            }
            "Inspector.targetCrashed" => {
                return Err("page renderer crashed".into());
            }
            _ => {}
        }
        let _ = got_frame;
    }
}

fn apply_viewport(cdp: &mut Cdp, cfg: &BrowserConfig, size: (u32, u32)) -> Result<(), String> {
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        serde_json::json!({
            "width": size.0, "height": size.1,
            "deviceScaleFactor": 1, "mobile": false
        }),
    )?;
    if cfg.transparent {
        cdp.call(
            "Emulation.setDefaultBackgroundColorOverride",
            serde_json::json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }),
        )?;
    }
    Ok(())
}

fn start_screencast(cdp: &mut Cdp, cfg: &BrowserConfig, size: (u32, u32)) -> Result<(), String> {
    let mut params = serde_json::json!({
        "format": if cfg.transparent { "png" } else { "jpeg" },
        "maxWidth": size.0,
        "maxHeight": size.1,
        "everyNthFrame": 1
    });
    if !cfg.transparent {
        params["quality"] = serde_json::json!(cfg.jpeg_quality.clamp(1, 100));
    }
    cdp.call("Page.startScreencast", params).map(|_| ())
}

/// Minimal HTTP/1.1 GET against the local DevTools endpoint.
/// Reads exactly one response (Content-Length or chunked) instead
/// of waiting for connection close, which DevTools may not send.
pub(crate) fn http_get(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .map_err(|e| format!("DevTools HTTP connect failed: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("DevTools HTTP write failed: {e}"))?;
    let mut raw: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(header_end) = find_subslice(&raw, b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&raw[..header_end]).to_ascii_lowercase();
            let body_start = header_end + 4;
            if headers.contains("transfer-encoding: chunked") {
                let body = String::from_utf8_lossy(&raw[body_start..]).into_owned();
                if body.contains("\r\n0\r\n\r\n") || body.starts_with("0\r\n") {
                    return Ok(dechunk(&body));
                }
            } else if let Some(len) = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
            {
                if raw.len() >= body_start + len {
                    return Ok(
                        String::from_utf8_lossy(&raw[body_start..body_start + len]).into_owned()
                    );
                }
            } else if !raw.is_empty() {
                // No length and no chunking: body is whatever arrived
                // once headers are complete and a read times out/EOF.
                // Fall through to read; EOF handling below returns it.
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(e) => return Err(format!("DevTools HTTP read failed: {e}")),
        }
        if raw.len() > 4 * 1024 * 1024 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let body = text
        .split("\r\n\r\n")
        .nth(1)
        .ok_or("DevTools HTTP response had no body")?;
    if text
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return Ok(dechunk(body));
    }
    Ok(body.to_owned())
}

fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some(nl) = rest.find("\r\n") else { break };
        let Ok(len) = usize::from_str_radix(rest[..nl].trim(), 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        let start = nl + 2;
        let end = (start + len).min(rest.len());
        out.push_str(&rest[start..end]);
        rest = &rest[(end + 2).min(rest.len())..];
    }
    out
}

// ---------------------------------------------------------------------
// Minimal WebSocket client (RFC 6455) + CDP plumbing, std only.
// Client frames are masked; server frames are not. Fragmentation,
// ping/pong and 16/64-bit payload lengths are handled. Partial reads
// are buffered so read timeouts never corrupt framing.
// ---------------------------------------------------------------------

struct Ws {
    stream: TcpStream,
    buf: Vec<u8>,
    frag: Vec<u8>,
    frag_opcode: u8,
    mask_state: u64,
}

impl Ws {
    pub(crate) fn connect(ws_url: &str) -> Result<Self, String> {
        // ws://127.0.0.1:PORT/path
        let rest = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| format!("unsupported DevTools WebSocket URL: {ws_url}"))?;
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let mut stream = TcpStream::connect(hostport)
            .map_err(|e| format!("DevTools WebSocket connect failed: {e}"))?;
        stream.set_nodelay(true).ok();
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let mut key_bytes = [0u8; 16];
        let seed = (std::process::id() as u64) << 32
            | (Instant::now().elapsed().as_nanos() as u64 & 0xffff_ffff);
        let mut s = seed | 1;
        for b in key_bytes.iter_mut() {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            *b = (s >> 32) as u8;
        }
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {hostport}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            base64_encode(&key_bytes)
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("DevTools WebSocket handshake write failed: {e}"))?;
        // Read headers; keep any bytes past \r\n\r\n as frame buffer.
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                break pos + 4;
            }
            let n = stream
                .read(&mut chunk)
                .map_err(|e| format!("DevTools WebSocket handshake read failed: {e}"))?;
            if n == 0 {
                return Err("DevTools WebSocket closed during handshake".into());
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > 64 * 1024 {
                return Err("DevTools WebSocket handshake headers too large".into());
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
        if !headers.contains("101") {
            return Err(format!(
                "DevTools WebSocket upgrade refused: {}",
                headers.lines().next().unwrap_or("unknown")
            ));
        }
        buf.drain(..header_end);
        Ok(Self {
            stream,
            buf,
            frag: Vec::new(),
            frag_opcode: 0,
            mask_state: seed ^ 0x9e37_79b9_7f4a_7c15,
        })
    }

    fn next_mask(&mut self) -> [u8; 4] {
        let mut s = self.mask_state | 1;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.mask_state = s;
        (s as u32).to_le_bytes()
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mask = self.next_mask();
        let mut out = Vec::with_capacity(payload.len() + 14);
        out.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            out.push(0x80 | len as u8);
        } else if len <= 0xffff {
            out.push(0x80 | 126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        out.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            out.push(b ^ mask[i % 4]);
        }
        self.stream
            .write_all(&out)
            .map_err(|e| format!("DevTools WebSocket write failed: {e}"))
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes())
    }

    /// Try to parse one complete frame from the buffer.
    /// Ok(Some((fin, opcode, payload))) / Ok(None) = need more bytes.
    fn parse_frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, String> {
        if self.buf.len() < 2 {
            return Ok(None);
        }
        let fin = self.buf[0] & 0x80 != 0;
        let opcode = self.buf[0] & 0x0f;
        let masked = self.buf[1] & 0x80 != 0;
        let mut len = (self.buf[1] & 0x7f) as u64;
        let mut pos = 2usize;
        if len == 126 {
            if self.buf.len() < pos + 2 {
                return Ok(None);
            }
            len = u16::from_be_bytes([self.buf[pos], self.buf[pos + 1]]) as u64;
            pos += 2;
        } else if len == 127 {
            if self.buf.len() < pos + 8 {
                return Ok(None);
            }
            len = u64::from_be_bytes(self.buf[pos..pos + 8].try_into().unwrap());
            pos += 8;
        }
        if len > 64 * 1024 * 1024 {
            return Err("DevTools WebSocket frame implausibly large".into());
        }
        let mask = if masked {
            if self.buf.len() < pos + 4 {
                return Ok(None);
            }
            let m: [u8; 4] = self.buf[pos..pos + 4].try_into().unwrap();
            pos += 4;
            Some(m)
        } else {
            None
        };
        if (self.buf.len() as u64) < pos as u64 + len {
            return Ok(None);
        }
        let mut payload = self.buf[pos..pos + len as usize].to_vec();
        self.buf.drain(..pos + len as usize);
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i % 4];
            }
        }
        Ok(Some((fin, opcode, payload)))
    }

    /// Next complete text message; Ok(None) on read timeout tick.
    fn next_text(&mut self, timeout: Duration) -> Result<Option<String>, String> {
        self.stream.set_read_timeout(Some(timeout)).ok();
        loop {
            if let Some((fin, opcode, payload)) = self.parse_frame()? {
                match opcode {
                    0x8 => return Err("DevTools WebSocket closed by browser".into()),
                    0x9 => {
                        self.send_frame(0xA, &payload)?; // pong
                        continue;
                    }
                    0xA => continue, // pong
                    0x0 => {
                        // continuation
                        self.frag.extend_from_slice(&payload);
                        if fin {
                            let data = std::mem::take(&mut self.frag);
                            self.frag_opcode = 0;
                            // Zero-copy when valid UTF-8 (CDP JSON
                            // always is); lossy only as fallback.
                            return Ok(Some(
                                String::from_utf8(data)
                                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                            ));
                        }
                        continue;
                    }
                    0x1 | 0x2 => {
                        if fin {
                            return Ok(Some(
                                String::from_utf8(payload)
                                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                            ));
                        }
                        self.frag = payload;
                        self.frag_opcode = opcode;
                        continue;
                    }
                    _ => continue,
                }
            }
            let mut chunk = [0u8; 64 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("DevTools WebSocket closed by browser".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(format!("DevTools WebSocket read failed: {e}")),
            }
        }
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

pub(crate) struct Cdp {
    ws: Ws,
    next_id: u64,
    queued_events: Vec<serde_json::Value>,
}

enum CdpEvent {
    Raw(String),
    Queued(serde_json::Value),
}

impl Cdp {
    pub(crate) fn connect(ws_url: &str) -> Result<Self, String> {
        Ok(Self {
            ws: Ws::connect(ws_url)?,
            next_id: 1,
            queued_events: Vec::new(),
        })
    }

    fn send(&mut self, method: &str, params: serde_json::Value) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = serde_json::json!({ "id": id, "method": method, "params": params });
        self.ws.send_text(&msg.to_string())?;
        Ok(id)
    }

    /// Send and wait for the response; events seen meanwhile queue up.
    pub(crate) fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let id = self.send(method, params)?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match self.ws.next_text(Duration::from_millis(250))? {
                Some(text) => {
                    let mut v: serde_json::Value =
                        serde_json::from_str(&text).map_err(|e| format!("bad CDP message: {e}"))?;
                    if v.get("id").and_then(|i| i.as_u64()) == Some(id) {
                        if let Some(err) = v.get("error") {
                            return Err(format!(
                                "CDP {method} failed: {}",
                                err.get("message")
                                    .and_then(|m| m.as_str())
                                    .unwrap_or("unknown error")
                            ));
                        }
                        // 1.0.41: remove, not cloned (same as params).
                        return Ok(v
                            .as_object_mut()
                            .and_then(|o| o.remove("result"))
                            .unwrap_or_default());
                    }
                    if v.get("method").is_some() {
                        self.queued_events.push(v);
                    }
                }
                None => {
                    if Instant::now() > deadline {
                        return Err(format!("CDP {method} timed out"));
                    }
                }
            }
        }
    }

    /// Next event (queued first); Ok(None) on timeout tick.
    fn next_message(&mut self, timeout: Duration) -> Result<Option<serde_json::Value>, String> {
        match self.next_event(timeout)? {
            Some(CdpEvent::Queued(v)) => Ok(Some(v)),
            Some(CdpEvent::Raw(text)) => {
                let v: serde_json::Value =
                    serde_json::from_str(&text).map_err(|e| format!("bad CDP message: {e}"))?;
                Ok(Some(v))
            }
            None => Ok(None),
        }
    }

    /// Next event without JSON-parsing it: queued events (seen
    /// during a call) are already Values; fresh messages stay
    /// raw text so the screencast fast path can slice the
    /// base64 frame out without copying it (extract_screencast).
    fn next_event(&mut self, timeout: Duration) -> Result<Option<CdpEvent>, String> {
        if !self.queued_events.is_empty() {
            return Ok(Some(CdpEvent::Queued(self.queued_events.remove(0))));
        }
        match self.ws.next_text(timeout)? {
            Some(text) => Ok(Some(CdpEvent::Raw(text))),
            None => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------
// Base64 (RFC 4648, standard alphabet) — screencast frames + WS key.
// ---------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

const B64_TABLE: [u8; 256] = {
    let mut table = [255u8; 256];
    let mut i = 0;
    while i < 64 {
        table[B64[i] as usize] = i as u8;
        i += 1;
    }
    table
};

#[allow(dead_code)] // tests + fallback; hot path uses base64_decode_into
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    base64_decode_into(text, &mut out)?;
    Some(out)
}

/// Decode into a reused scratch buffer (screencast hot path:
/// no fresh allocation per frame). Returns None on invalid
/// input, leaving `out` cleared.
pub(crate) fn base64_decode_into(text: &str, out: &mut Vec<u8>) -> Option<()> {
    out.clear();
    out.reserve(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut nbits = 0;
    for &c in text.as_bytes() {
        if c == b'=' || c == b'\n' || c == b'\r' || c == b' ' {
            continue;
        }
        let v = B64_TABLE[c as usize];
        if v == 255 {
            out.clear();
            return None;
        }
        acc = (acc << 6) | v as u32;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    Some(())
}

/// 1.0.52 fast path: pull (sessionId, data) out of a raw
/// Page.screencastFrame CDP message without parsing it into a
/// serde_json::Value -- that parse copied the whole base64 frame
/// into a new String every tick (on top of the WS payload and
/// text copies). Base64 contains no quotes/escapes, so the data
/// value is a plain slice of the message. Returns None for any
/// other message or unexpected shape; caller falls back to the
/// full JSON parse. Pure, unit-tested.
pub(crate) fn extract_screencast(text: &str) -> Option<(u64, &str)> {
    if !text.contains("\"Page.screencastFrame\"") {
        return None;
    }
    let data_key = "\"data\":\"";
    let data_start = text.find(data_key)? + data_key.len();
    let data_end = text[data_start..].find('"')? + data_start;
    let data = &text[data_start..data_end];
    let sid_key = "\"sessionId\":";
    let sid_start = text.find(sid_key)? + sid_key.len();
    let mut session_id: u64 = 0;
    let mut any_digit = false;
    for &b in text[sid_start..].as_bytes() {
        if !b.is_ascii_digit() {
            break;
        }
        any_digit = true;
        session_id = session_id.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    if !any_digit {
        return None;
    }
    Some((session_id, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for data in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0u8, 255, 128, 64, 32, 16, 8, 4, 2, 1][..],
        ] {
            let enc = base64_encode(data);
            assert_eq!(base64_decode(&enc).unwrap(), data, "enc={enc}");
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert!(base64_decode("!!!").is_none());
    }

    #[test]
    fn stage_interval_speaking_idle_and_governor() {
        let base = Duration::from_micros(33_333); // 30 fps cap
        // Speaking: full cap normally, eased before LIVE shed.
        assert_eq!(stage_interval(base, true, true, 0), base);
        assert_eq!(stage_interval(base, true, true, 1), Duration::from_millis(42));
        assert_eq!(stage_interval(base, true, true, 2), Duration::from_millis(50));
        assert_eq!(stage_interval(base, true, true, 3), Duration::from_millis(50));
        // Idle: ~8 fps, easing further under saturation.
        assert_eq!(stage_interval(base, true, false, 0), Duration::from_millis(125));
        assert_eq!(stage_interval(base, true, false, 1), Duration::from_millis(200));
        assert_eq!(stage_interval(base, true, false, 3), Duration::from_millis(333));
        // Plain Browser Source / uncapped: untouched.
        assert_eq!(stage_interval(base, false, false, 3), base);
        assert_eq!(stage_interval(Duration::ZERO, true, true, 3), Duration::ZERO);
        // Eval cadence follows the stage.
        assert_eq!(live_eval_interval(true, 0), Duration::from_millis(33));
        assert_eq!(live_eval_interval(true, 2), Duration::from_millis(50));
        assert_eq!(live_eval_interval(false, 0), Duration::from_millis(150));
        assert_eq!(live_eval_interval(false, 1), Duration::from_millis(250));
    }

    #[test]
    fn extract_screencast_slices_without_json_parse() {
        let msg = r#"{"method":"Page.screencastFrame","params":{"data":"/9j/4AAQSkZJRg==","metadata":{"timestamp":1.5},"sessionId":42}}"#;
        assert_eq!(extract_screencast(msg), Some((42, "/9j/4AAQSkZJRg==")));
        // Field order swapped still works.
        let msg2 = r#"{"params":{"sessionId":7,"data":"aGVsbG8="},"method":"Page.screencastFrame"}"#;
        assert_eq!(extract_screencast(msg2), Some((7, "aGVsbG8=")));
        // Other methods / malformed shapes fall back to JSON parse.
        assert_eq!(extract_screencast(r#"{"method":"Page.loadEventFired","params":{}}"#), None);
        assert_eq!(extract_screencast(r#"{"method":"Page.screencastFrame","params":{}}"#), None);
        assert_eq!(extract_screencast("not json"), None);
    }

    #[test]
    fn base64_decode_into_reuses_scratch() {
        let mut scratch = Vec::with_capacity(1024);
        let cap = scratch.capacity();
        assert!(base64_decode_into("Zm9vYmFy", &mut scratch).is_some());
        assert_eq!(scratch, b"foobar");
        assert!(base64_decode_into("aGVsbG8=", &mut scratch).is_some());
        assert_eq!(scratch, b"hello");
        assert_eq!(scratch.capacity(), cap);
        assert!(base64_decode_into("!!!", &mut scratch).is_none());
        assert!(scratch.is_empty());
    }

    #[test]
    fn ws_frame_parse_lengths_and_mask() {
        // Build server-style frames (unmasked) of boundary sizes and
        // feed them through the parser via a loopback pair substitute:
        // construct Ws manually with a dummy stream from a listener.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stream = TcpStream::connect(addr).unwrap();
        let (_peer, _) = listener.accept().unwrap();
        let mut ws = Ws {
            stream,
            buf: Vec::new(),
            frag: Vec::new(),
            frag_opcode: 0,
            mask_state: 1,
        };
        for len in [0usize, 1, 125, 126, 1000, 65535, 65536] {
            let payload = vec![0xABu8; len];
            let mut frame = vec![0x81u8];
            if len < 126 {
                frame.push(len as u8);
            } else if len <= 0xffff {
                frame.push(126);
                frame.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                frame.push(127);
                frame.extend_from_slice(&(len as u64).to_be_bytes());
            }
            frame.extend_from_slice(&payload);
            // partial feed must not yield a frame early
            ws.buf.extend_from_slice(&frame[..frame.len() / 2]);
            if len > 2 {
                assert!(ws.parse_frame().unwrap().is_none(), "len {len} partial");
            }
            ws.buf.extend_from_slice(&frame[frame.len() / 2..]);
            let (fin, opcode, got) = ws.parse_frame().unwrap().unwrap();
            assert!(fin && opcode == 1 && got == payload, "len {len}");
        }
        // masked frame (as a client would send) also parses
        let mask = [1u8, 2, 3, 4];
        let payload = b"hello";
        let mut frame = vec![0x81u8, 0x80 | payload.len() as u8];
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        ws.buf.extend_from_slice(&frame);
        let (_, _, got) = ws.parse_frame().unwrap().unwrap();
        assert_eq!(got, payload);
    }

    /// Realtime proof against a real Chromium-family browser.
    /// Run: ADISTUDIO_BROWSER=/path/to/chrome cargo test -- --ignored browser_realtime
    #[test]
    #[ignore]
    fn browser_realtime_screencast() {
        let Ok(browser) = std::env::var("ADISTUDIO_BROWSER") else {
            panic!("set ADISTUDIO_BROWSER to a chromium/chrome/edge binary");
        };
        assert!(std::path::Path::new(&browser).exists(), "browser not found");
        // Animated page: full-screen hue sweep + moving box + counter.
        let dir =
            std::env::temp_dir().join(format!("adistudio-browsertest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("anim.html");
        std::fs::write(
            &page,
            "<!doctype html><meta charset=utf-8><style>html,body{margin:0;height:100%}\
             canvas{display:block}</style><canvas id=c></canvas><script>\
             const c=document.getElementById('c'),x=c.getContext('2d');let n=0;\
             function draw(){c.width=innerWidth;c.height=innerHeight;n++;\
             x.fillStyle=`hsl(${n*3%360},90%,50%)`;x.fillRect(0,0,c.width,c.height);\
             x.fillStyle='#fff';x.fillRect((n*13)%c.width,(n*7)%c.height,120,80);\
             x.fillStyle='#000';x.font='64px sans-serif';x.fillText(n,40,90);\
             requestAnimationFrame(draw);}requestAnimationFrame(draw);</script>",
        )
        .unwrap();
        let url = format!("file://{}", page.display());

        let state: SharedProvider = Arc::new(Mutex::new(Default::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let control: SharedBrowserControl = Arc::new(Mutex::new(BrowserControl::default()));
        let cfg = BrowserConfig {
            url,
            width: 640,
            height: 360,
            fps_cap: 0, // uncapped: measure raw screencast rate
            ..Default::default()
        };
        let (st2, stop2, ctl2) = (state.clone(), stop.clone(), control.clone());
        let handle = std::thread::spawn(move || {
            run_browser_cfg(st2, stop2, &cfg, Some(ctl2));
        });

        // Collect distinct frames for ~4 s after first frame.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut first_at: Option<Instant> = None;
        let mut seen: Vec<Vec<u8>> = Vec::new();
        let mut distinct = 0u32;
        let mut last_hash: u64 = 0;
        let mut dims = (0, 0);
        while Instant::now() < deadline {
            let frame = state.lock().unwrap().frame.clone();
            if let Some(f) = frame {
                if first_at.is_none() {
                    first_at = Some(Instant::now());
                }
                dims = (f.width, f.height);
                // cheap hash over sampled pixels
                let mut h: u64 = 1469598103934665603;
                for b in f.rgba.iter().step_by(997) {
                    h ^= *b as u64;
                    h = h.wrapping_mul(1099511628211);
                }
                if h != last_hash {
                    distinct += 1;
                    last_hash = h;
                    if seen.len() < 2 {
                        seen.push(f.rgba.clone());
                    }
                }
                if first_at.unwrap().elapsed() >= Duration::from_secs(4) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let err = state.lock().unwrap().error.clone();
        let fps_reported = state.lock().unwrap().fps;
        assert!(first_at.is_some(), "no frame arrived; error={err:?}");
        assert_eq!(dims, (640, 360), "frame dims");
        assert!(
            seen.len() == 2 && seen[0] != seen[1],
            "consecutive frames must differ"
        );
        let measured_fps = distinct as f64 / 4.0;
        eprintln!(
            "browser realtime: distinct_frames_in_4s={distinct} measured_fps~{measured_fps:.1} provider_fps={fps_reported:.1}"
        );
        assert!(
            distinct >= 40,
            "expected realtime frames, got {distinct} in 4s"
        );

        // Resize live via control.
        control.lock().unwrap().resize = Some((320, 240));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut resized = false;
        while Instant::now() < deadline {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                if (f.width, f.height) == (320, 240) {
                    resized = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(resized, "resize to 320x240 not reflected in frames");

        // Reload live via control; frames must keep flowing.
        control.lock().unwrap().reload = true;
        let before = state.lock().unwrap().frame.clone().unwrap().rgba.clone();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut after_reload_differs = false;
        while Instant::now() < deadline {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                if f.rgba != before {
                    after_reload_differs = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(after_reload_differs, "no new frames after reload");

        // Measure at the default 1280x720 size too.
        control.lock().unwrap().resize = Some((1280, 720));
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                if (f.width, f.height) == (1280, 720) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut distinct720 = 0u32;
        let mut last_hash720: u64 = 0;
        let t720 = Instant::now();
        while t720.elapsed() < Duration::from_secs(3) {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                let mut h: u64 = 1469598103934665603;
                for b in f.rgba.iter().step_by(9973) {
                    h ^= *b as u64;
                    h = h.wrapping_mul(1099511628211);
                }
                if h != last_hash720 {
                    distinct720 += 1;
                    last_hash720 = h;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!(
            "browser realtime 720p: distinct_frames_in_3s={distinct720} measured_fps~{:.1}",
            distinct720 as f64 / 3.0
        );
        assert!(distinct720 >= 12, "720p realtime frames: {distinct720}");

        // Clean stop: thread must finish promptly (browser killed).
        let t0 = Instant::now();
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        eprintln!("browser stop+join took {:?}", t0.elapsed());
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert!(!state.lock().unwrap().running);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Transparency proof: PNG screencast + default background override.
    #[test]
    #[ignore]
    fn browser_transparent_overlay() {
        assert!(
            std::env::var("ADISTUDIO_BROWSER").is_ok(),
            "set ADISTUDIO_BROWSER"
        );
        let dir =
            std::env::temp_dir().join(format!("adistudio-browsertest-t-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("overlay.html");
        std::fs::write(
            &page,
            "<!doctype html><style>html,body{margin:0;background:transparent}\
             #b{position:absolute;left:100px;top:80px;width:200px;height:120px;background:#f00}\
             </style><div id=b></div><script>setInterval(()=>{},1000)</script>",
        )
        .unwrap();
        let state: SharedProvider = Arc::new(Mutex::new(Default::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = BrowserConfig {
            url: format!("file://{}", page.display()),
            width: 640,
            height: 360,
            fps_cap: 10,
            transparent: true,
            custom_css: "#b{background:#00f !important}".into(),
            ..Default::default()
        };
        let (st2, stop2) = (state.clone(), stop.clone());
        let handle = std::thread::spawn(move || run_browser_cfg(st2, stop2, &cfg, None));
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut corner_alpha = None;
        let mut box_px = None;
        while Instant::now() < deadline {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                corner_alpha = Some(f.rgba[3]);
                let i = ((140 * f.width + 200) * 4) as usize;
                box_px = Some([f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]);
                // wait until injected custom CSS recolors the box
                if box_px.unwrap()[2] > 200 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        eprintln!("transparent: corner_alpha={corner_alpha:?} box={box_px:?}");
        assert_eq!(corner_alpha, Some(0), "page background must be transparent");
        let b = box_px.unwrap();
        // custom CSS recolored the red box blue and it stays opaque
        assert!(
            b[2] > 200 && b[0] < 60 && b[3] == 255,
            "blue box opaque: {b:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Proof: Ximena's own ai-host-manusia.html renders as Adi AI
    /// stage (controls hidden, mouth driven), portrait 720x1280.
    #[test]
    #[ignore]
    fn adi_ai_head_stage_renders() {
        assert!(std::env::var("ADISTUDIO_BROWSER").is_ok());
        let dir = std::env::temp_dir().join(format!("adistudio-headtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("ai-host-manusia.html");
        std::fs::write(&page, crate::cohost::head_page_html()).unwrap();
        let state: SharedProvider = Arc::new(Mutex::new(Default::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let cfg = BrowserConfig {
            url: format!("file://{}", page.display()),
            width: 540,
            height: 960,
            fps_cap: 30,
            jpeg_quality: 85,
            live_eval: Some(crate::cohost::head_live_eval),
            ..Default::default()
        };
        let (st2, stop2) = (state.clone(), stop.clone());
        let handle = std::thread::spawn(move || run_browser_cfg(st2, stop2, &cfg, None));
        // wait first frame, then count distinct frames 3s
        let deadline = Instant::now() + Duration::from_secs(30);
        while state.lock().unwrap().frame.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(state.lock().unwrap().frame.is_some(), "no head frame");
        let mut distinct = 0u32; let mut last = 0u64;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(3) {
            if let Some(f) = state.lock().unwrap().frame.clone() {
                let mut h = 1469598103934665603u64;
                for b in f.rgba.iter().step_by(9973) { h ^= *b as u64; h = h.wrapping_mul(1099511628211); }
                if h != last { distinct += 1; last = h; }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(f) = state.lock().unwrap().frame.clone() {
            if let Ok(out) = std::env::var("ADISTUDIO_HEAD_PNG") {
                let img = image::RgbaImage::from_raw(f.width, f.height, f.rgba.clone()).unwrap();
                img.save(&out).unwrap();
            }
            eprintln!("head stage {}x{} distinct_in_3s={distinct} provider_fps={:.1}", f.width, f.height, state.lock().unwrap().fps);
            assert_eq!((f.width, f.height), (540, 960));
        }
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap();
        assert!(distinct >= 3, "head not animating: {distinct}/3s");
    }

    #[test]
    fn startup_exit_zero_recovers_by_rotation_and_escalation() {
        // The 1.0.47 failure Adi filmed: Edge exits code 0 during
        // startup, no frame ever, retrying identically forever.
        assert!(is_startup_failure(
            "browser exited during startup (exit code: 0)"
        ));
        assert!(is_startup_failure(
            "browser did not open its DevTools port in 20s"
        ));
        assert!(!is_startup_failure("page renderer crashed"));
        // Edge -> Chrome -> Edge rotation, single browser stays put.
        assert_eq!(next_candidate(0, 2), 1);
        assert_eq!(next_candidate(1, 2), 0);
        assert_eq!(next_candidate(0, 1), 0);
        assert_eq!(next_candidate(0, 0), 0);
        // First retry is fast, backoff caps at 4 s (was 10 s).
        assert_eq!(recovery_backoff(0), Duration::from_millis(300));
        assert_eq!(recovery_backoff(1), Duration::from_millis(600));
        assert_eq!(recovery_backoff(99), Duration::from_millis(4_000));
        // Anti-handoff flags from the first launch; software GL and
        // no-sandbox only escalate after real failures.
        let f0 = recovery_flags(0);
        assert!(f0.contains(&"--edge-skip-compat-layer-relaunch"));
        assert!(f0.contains(&"--disable-background-mode"));
        assert!(!f0.contains(&"--no-sandbox"));
        assert!(recovery_flags(1).contains(&"--use-angle=swiftshader"));
        assert!(recovery_flags(2).contains(&"--no-sandbox"));
    }
}
