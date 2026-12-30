//! Real audio capture: microphone via cpal, desktop loopback via WASAPI
//! on Windows (monitor device via cpal on Linux when present).
//! Samples are resampled to 48 kHz stereo f32 into ring buffers with
//! live peak metering.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const SAMPLE_RATE: u32 = 48000;

/// Peak above this counts as real signal (-60 dB). Meter and
/// the "no signal" hint must agree on it.
pub const SIGNAL_THRESHOLD: f32 = 0.001;

#[derive(Default)]
pub struct Channel {
    pub ring: VecDeque<f32>, // interleaved stereo
    pub peak: f32,
    /// When `peak` was measured, so the meter can decay instead
    /// of holding a stale full-scale reading forever (WASAPI
    /// loopback delivers nothing while the desktop is silent).
    pub peak_at: Option<std::time::Instant>,
    pub device_name: String,
    pub error: Option<String>,
    pub running: bool,
    /// Last time real signal (peak > -60 dB) arrived, so the
    /// mixer can say "no signal" honestly instead of a dead
    /// meter (2026-12-26: "microphone ga jalan", no clue why).
    pub last_signal: Option<std::time::Instant>,
    pub started: Option<std::time::Instant>,
    /// Frames dropped because the ring hit its cap (honest status).
    pub dropped_frames: u64,
    /// Drains that wanted more than the ring had while content was
    /// expected (TTS underrun = audible gap).
    pub underruns: u64,
    /// TTS: wall time until which queued speech should still be
    /// playing; draining empty before this is an underrun.
    pub expected_until: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct AudioState {
    pub mic: Channel,
    pub desktop: Channel,
    pub soundboard: Channel,
    /// media file + mobile cast audio
    pub media: Channel,
    /// ReaStream DAW receiver (UDP)
    pub reastream: Channel,
    /// browser source page audio
    pub browser: Channel,
    /// TTS voice
    pub tts: Channel,
}

pub type SharedAudio = Arc<Mutex<AudioState>>;

/// Meter value for a peak measured `age_secs` ago: full for a
/// beat, then exponential decay to silence. A channel that
/// stops delivering buffers (silent desktop, dead stream) must
/// fall to zero instead of holding its last peak.
pub fn display_peak(peak: f32, age_secs: f32, gain: f32) -> f32 {
    if age_secs <= 0.25 {
        peak * gain
    } else {
        peak * gain * (-(age_secs - 0.25) * 6.0).exp()
    }
}

/// The "no signal" hint: only when the channel is running
/// cleanly, has been up a while, and no real signal arrived
/// recently. Same threshold the meter uses, so the two can
/// never contradict each other.
pub fn no_signal_hint(
    running: bool,
    has_error: bool,
    started_age_secs: Option<f32>,
    last_signal_age_secs: Option<f32>,
) -> bool {
    running
        && !has_error
        && started_age_secs.map(|a| a >= 4.0).unwrap_or(false)
        && last_signal_age_secs.map(|a| a >= 4.0).unwrap_or(true)
}

/// Backoff before reopening a failed capture stream:
/// 0.5 s doubling to a 5 s cap. One buffer underrun/overrun
/// (Ximena's mic, 2026-12-26) must not kill the mic for good.
pub fn recovery_backoff(attempt: u32) -> std::time::Duration {
    let ms = 500u64.saturating_mul(1u64 << attempt.min(4)).min(5000);
    std::time::Duration::from_millis(ms)
}

/// Buffer size for a reopen attempt: default first, then
/// progressively larger fixed buffers (underrun/overrun is
/// usually a too-small period on low-spec hardware), then
/// back to default in case the device rejects fixed sizes.
pub fn recovery_buffer_frames(attempt: u32) -> Option<u32> {
    match attempt % 4 {
        0 => None,
        1 => Some(2048),
        2 => Some(4096),
        _ => Some(8192),
    }
}

pub fn new_shared() -> SharedAudio {
    Arc::new(Mutex::new(AudioState::default()))
}

fn push_samples(ch: &mut Channel, stereo: &[f32]) {
    push_samples_cap(ch, stereo, 2)
}

/// Queued-content channels (TTS especially) must NOT use the 2 s
/// live-capture cap: a whole utterance pushed at once had its
/// beginning chopped off (Ximena 1.0.33: suara putus-putus di LIVE).
fn push_samples_cap(ch: &mut Channel, stereo: &[f32], cap_secs: usize) {
    let mut peak = 0f32;
    for s in stereo {
        peak = peak.max(s.abs());
    }
    ch.peak = peak;
    ch.peak_at = Some(std::time::Instant::now());
    if peak > SIGNAL_THRESHOLD {
        ch.last_signal = Some(std::time::Instant::now());
    }
    ch.ring.extend(stereo.iter().copied());
    let max = (SAMPLE_RATE as usize) * cap_secs * 2;
    if ch.ring.len() > max {
        // Bulk-trim the excess in one drain instead of a
        // pop_front per sample on the capture callback path.
        let excess = ch.ring.len() - max;
        ch.ring.drain(..excess);
        ch.dropped_frames += excess as u64;
    }
}

/// Final-mix ceiling: -0.18 dB. The mix bus (mic + desktop +
/// TTS + extras) previously hard-clamped at +-1.0, so loud
/// Adi AI speech over desktop audio clipped harshly; the
/// pro-chain limiter only ever covered the mic bus, and only
/// when enabled. Soft knee from 0.9*ceiling, identity below
/// it, so normal-level TTS is bit-identical to before.
pub const MIX_CEILING: f32 = 0.98;

fn limit_mix(out: &mut [f32]) {
    for s in out.iter_mut() {
        *s = crate::extras::soft_limit(*s, MIX_CEILING);
    }
}

/// Drain up to `frames` stereo frames, padding with silence. Returns
/// (samples, actual_frames_available).
pub fn drain_mixed(
    state: &SharedAudio,
    frames: usize,
    mic_gain: f32,
    mic_muted: bool,
    desktop_gain: f32,
    desktop_muted: bool,
) -> Vec<f32> {
    let mut st = state.lock().unwrap();
    let mut out = vec![0f32; frames * 2];
    for (is_mic, gain, muted) in [
        (true, mic_gain, mic_muted),
        (false, desktop_gain, desktop_muted),
    ] {
        let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
        let avail = (ch.ring.len() / 2).min(frames);
        let audible = !muted && gain != 0.0;
        for i in 0..avail * 2 {
            let s = ch.ring.pop_front().unwrap_or(0.0);
            if audible {
                out[i] += s * gain;
            }
        }
        // drop stale backlog beyond 0.5s to stay in sync
        let max = (SAMPLE_RATE as usize) / 2 * 2;
        if ch.ring.len() > max {
            let excess = ch.ring.len() - max;
            ch.ring.drain(..excess);
        }
    }
    for which in 0..5 {
        let ch = match which {
            0 => &mut st.soundboard,
            1 => &mut st.media,
            2 => &mut st.reastream,
            3 => &mut st.browser,
            _ => &mut st.tts,
        };
        let avail = (ch.ring.len() / 2).min(frames);
        if which == 4 {
            note_tts_drain(ch, frames, avail);
        }
        for i in 0..avail * 2 {
            let s = ch.ring.pop_front().unwrap_or(0.0);
            out[i] += s;
        }
    }
    limit_mix(&mut out);
    out
}

/// Queue decoded media/mobile-cast audio (48 kHz stereo) into the mix.
pub fn push_media_audio(state: &SharedAudio, stereo: &[f32]) {
    if stereo.is_empty() {
        return;
    }
    let mut st = state.lock().unwrap();
    push_samples_cap(&mut st.media, stereo, 10);
    st.media.running = true;
}

pub fn push_reastream_audio(state: &SharedAudio, stereo: &[f32]) {
    if stereo.is_empty() {
        return;
    }
    let mut st = state.lock().unwrap();
    push_samples_cap(&mut st.reastream, stereo, 10);
    st.reastream.running = true;
}

pub fn push_browser_audio(state: &SharedAudio, stereo: &[f32]) {
    if stereo.is_empty() {
        return;
    }
    let mut st = state.lock().unwrap();
    push_samples_cap(&mut st.browser, stereo, 10);
    st.browser.running = true;
}

// ---- TTS mouth-sync timeline (1.0.32) ----
// Per-33ms RMS envelope of the exact WAV being played, stamped at
// playback start. The Adi AI mouth and SPEAKING label follow this,
// never a guessed timer: voice starts -> mouth moves, voice stops
// (or pauses between words) -> mouth closes.
pub struct TtsTimeline {
    pub start: std::time::Instant,
    pub levels: Vec<f32>, // one per 33 ms frame
}
static TTS_TIMELINE: Mutex<Option<TtsTimeline>> = Mutex::new(None);

/// Mouth envelope per 33 ms frame shaped like natural chatter
/// (mengecap, 1.0.33): the real voice RMS gates and scales it, but
/// a syllable pattern opens small/large variably and CLOSES between
/// syllables, capped well below a held-open gape. Silence = exactly
/// 0, so voice stops -> mouth stops.
pub fn tts_envelope(stereo: &[f32]) -> Vec<f32> {
    let frame = (SAMPLE_RATE as usize / 30) * 2; // 33 ms stereo
    let mut out = Vec::with_capacity(stereo.len() / frame.max(2) + 1);
    let mut smooth = 0.0f32;
    let mut voiced_run = 0usize; // consecutive voiced frames
    for chunk in stereo.chunks(frame.max(2)) {
        let rms = (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
        let target = ((rms - 0.008) * 6.5).clamp(0.0, 1.0); // 1.0.37: stronger so mouth visibly chatters, cap below unchanged
        let coeff = if target > smooth { 0.65 } else { 0.45 };
        smooth += (target - smooth) * coeff;
        if target <= 0.0 {
            voiced_run = 0;
            out.push(if smooth < 0.02 { 0.0 } else { smooth * 0.25 });
            continue;
        }
        // Syllable chatter: ~5-6 syllables/s, each opens then closes.
        // Period/strength vary per syllable so it never looks flat or
        // metronomic; peak capped at 0.62 of full jaw (no mangap).
        let t = voiced_run as f32 / 30.0;
        let syllable = (t / 0.19) as u32;
        let period = 0.16 + 0.07 * (((syllable.wrapping_mul(2654435761)) >> 24) as f32 / 255.0);
        let phase = (t % period) / period;
        let chatter = (phase * std::f32::consts::PI).sin().powf(1.8);
        let strength = 0.45 + 0.55 * (((syllable.wrapping_mul(40503)) >> 16) as f32 / 255.0).min(1.0);
        voiced_run += 1;
        out.push((smooth * chatter * strength).clamp(0.0, 0.62));
    }
    out
}

/// Stamp the envelope of the utterance that is starting to play NOW.
pub fn begin_tts_playback(stereo: &[f32]) {
    *TTS_TIMELINE.lock().unwrap() = Some(TtsTimeline {
        start: std::time::Instant::now(),
        levels: tts_envelope(stereo),
    });
}

/// Actual mouth level from the playing audio; None when no TTS
/// audio is playing (never started, or finished).
pub fn tts_level_now() -> Option<f32> {
    let g = TTS_TIMELINE.lock().unwrap();
    let tl = g.as_ref()?;
    let idx = (tl.start.elapsed().as_secs_f32() * 30.0) as usize;
    tl.levels.get(idx).copied()
}
pub fn tts_is_playing() -> bool {
    tts_level_now().is_some()
}

fn note_tts_drain(ch: &mut Channel, frames: usize, avail: usize) {
    if avail < frames {
        if let Some(until) = ch.expected_until {
            // 250 ms grace for feeder pacing jitter.
            if std::time::Instant::now() + std::time::Duration::from_millis(250) < until {
                ch.underruns += 1;
            }
        }
    }
}

/// Queue TTS speech into the digital mix. 100% internal path
/// (TTS -> mixer -> AAC -> RTMP): no mic, speaker or loopback is
/// involved, so it works on a laptop with no microphone at all.
pub fn push_tts_audio(state: &SharedAudio, stereo: &[f32]) {
    if stereo.is_empty() {
        return;
    }
    let mut st = state.lock().unwrap();
    // 90 s cap: whole utterances + queue survive CPU/network stalls;
    // only a pathological backlog drops (counted, shown in panel).
    push_samples_cap(&mut st.tts, stereo, 90);
    st.tts.running = true;
    let queued_secs = st.tts.ring.len() as f64 / 2.0 / SAMPLE_RATE as f64;
    st.tts.expected_until = Some(
        std::time::Instant::now() + std::time::Duration::from_secs_f64(queued_secs),
    );
}

/// 1.0.46 clean stop: drop every buffered TTS sample so Pak Guru
/// goes silent immediately instead of draining the ring.
pub fn clear_tts_audio(state: &SharedAudio) {
    let mut st = state.lock().unwrap();
    st.tts.ring.clear();
    st.tts.expected_until = None;
}

pub fn tts_ring_secs(state: &SharedAudio) -> f32 {
    let st = state.lock().unwrap();
    st.tts.ring.len() as f32 / 2.0 / SAMPLE_RATE as f32
}

/// (underruns, dropped_frames, queued_secs) for honest panel status.
pub fn tts_stats(state: &SharedAudio) -> (u64, u64, f32) {
    let st = state.lock().unwrap();
    (
        st.tts.underruns,
        st.tts.dropped_frames,
        st.tts.ring.len() as f32 / 2.0 / SAMPLE_RATE as f32,
    )
}

/// Drain per-track PCM for multi-track recording:
/// [mix, mic, desktop, media+soundboard+extras]. The mix track is the
/// same signal that goes to stream; extra tracks are isolated buses.
/// NOTE: this consumes the rings; engine uses it instead of
/// drain_mixed when multi-track recording is on.
pub fn drain_tracks(
    state: &SharedAudio,
    frames: usize,
    mic_gain: f32,
    mic_muted: bool,
    desktop_gain: f32,
    desktop_muted: bool,
    pro: &mut crate::extras::ProChain,
) -> Vec<Vec<f32>> {
    let mut st = state.lock().unwrap();
    let take = |ch: &mut Channel, gain: f32, muted: bool, trim_backlog: bool| -> Vec<f32> {
        let mut out = vec![0f32; frames * 2];
        let avail = (ch.ring.len() / 2).min(frames);
        let audible = !muted && gain != 0.0;
        for i in 0..avail * 2 {
            let s = ch.ring.pop_front().unwrap_or(0.0);
            if audible {
                out[i] = s * gain;
            }
        }
        // Only live capture channels trim stale backlog to stay in
        // sync. Soundboard/media/TTS are queued content: trimming them
        // chopped pads longer than 0.5s to their last fragment.
        if trim_backlog {
            let max = (SAMPLE_RATE as usize) / 2 * 2;
            if ch.ring.len() > max {
                let excess = ch.ring.len() - max;
                ch.ring.drain(..excess);
            }
        }
        out
    };
    // 1.0.41: real mic frames available this drain, so the pro
    // chain can skip RNNoise when there is no mic signal at all
    // (muted / gain-zero / no mic device -- Adi AI + TTS case).
    let mic_avail = (st.mic.ring.len() / 2).min(frames);
    let mut mic = take(&mut st.mic, mic_gain, mic_muted, true);
    let mut desktop = take(&mut st.desktop, desktop_gain, desktop_muted, true);
    // 1.0.52: accumulate the five queued buses straight into
    // `extras`. The old code allocated a full frames*2 Vec per
    // bus per drain (5 allocs + a copy pass at 30 drains/s)
    // only to add it in and drop it.
    let mut extras = vec![0f32; frames * 2];
    for which in 0..5 {
        let ch = match which {
            0 => &mut st.soundboard,
            1 => &mut st.media,
            2 => &mut st.reastream,
            3 => &mut st.browser,
            _ => &mut st.tts,
        };
        let avail = (ch.ring.len() / 2).min(frames);
        if which == 4 {
            note_tts_drain(ch, frames, avail);
        }
        for slot in extras.iter_mut().take(avail * 2) {
            *slot += ch.ring.pop_front().unwrap_or(0.0);
        }
    }
    drop(st);
    // pro-audio chain on mic + ducking on desktop (real mix path).
    // Muted/gain-zero/no-real-mic-samples: skip denoise + chain
    // (mic bus is exact zeros; TTS in `extras` is untouched).
    // 1.0.52: also skip when the mic device exists and delivers
    // samples but they are digital silence (peak <= -60 dB, the
    // same SIGNAL_THRESHOLD the meter uses) -- the unmuted
    // no-physical-mic laptop otherwise ran RNNoise on silence
    // every drain. The peak scan is trivial next to one
    // RNNoise frame; sub-threshold samples are inaudible and
    // below the gate threshold anyway.
    let mic_absent = mic_muted
        || mic_gain == 0.0
        || mic_avail == 0
        || mic.iter().all(|s| s.abs() <= SIGNAL_THRESHOLD);
    let mic_peak = pro.process_mic(&mut mic, mic_absent);
    pro.duck_desktop(&mut desktop, mic_peak);
    let mut mix = vec![0f32; frames * 2];
    for i in 0..frames * 2 {
        mix[i] = mic[i] + desktop[i] + extras[i];
    }
    limit_mix(&mut mix);
    vec![mix, mic, desktop, extras]
}

/// One-shot linear resample of interleaved stereo to another rate.
pub fn resample_stereo(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate || src_rate == 0 {
        return input.to_vec();
    }
    let frames = input.len() / 2;
    let out_frames = (frames as u64 * dst_rate as u64 / src_rate as u64) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let pos = i as f64 * src_rate as f64 / dst_rate as f64;
        let idx = (pos as usize).min(frames.saturating_sub(1));
        let next = (idx + 1).min(frames.saturating_sub(1));
        let frac = (pos - idx as f64) as f32;
        for c in 0..2 {
            out.push(input[idx * 2 + c] * (1.0 - frac) + input[next * 2 + c] * frac);
        }
    }
    out
}

/// Parse a WAV file (PCM 16/24-bit or float32, mono/stereo) into
/// 48 kHz stereo f32 samples for the soundboard.
pub fn parse_wav(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Not a WAV file".into());
    }
    let mut pos = 12usize;
    let (mut format, mut channels, mut rate, mut bits) = (0u16, 0u16, 0u32, 0u16);
    let mut data: &[u8] = &[];
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &bytes[pos + 8..(pos + 8 + size).min(bytes.len())];
        match id {
            b"fmt " if body.len() >= 16 => {
                format = u16::from_le_bytes(body[0..2].try_into().unwrap());
                channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            }
            b"data" => data = body,
            _ => {}
        }
        pos += 8 + size + (size % 2);
    }
    if channels == 0 || rate == 0 || data.is_empty() {
        return Err("WAV file has no audio data".into());
    }
    let ch = channels as usize;
    let bytes_per = (bits as usize) / 8;
    if bytes_per == 0 {
        return Err("Unsupported WAV bit depth".into());
    }
    let frames = data.len() / (bytes_per * ch);
    let mut mono_stereo: Vec<[f32; 2]> = Vec::with_capacity(frames);
    for f in 0..frames {
        let mut pair = [0f32; 2];
        for c in 0..ch.min(2) {
            let off = (f * ch + c) * bytes_per;
            let v = match (format, bits) {
                (1, 16) => {
                    i16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as f32 / 32768.0
                }
                (1, 24) => {
                    let raw = (data[off] as i32)
                        | ((data[off + 1] as i32) << 8)
                        | ((data[off + 2] as i32) << 16);
                    let signed = if raw & 0x800000 != 0 {
                        raw - 0x1000000
                    } else {
                        raw
                    };
                    signed as f32 / 8388608.0
                }
                (3, 32) => f32::from_le_bytes(data[off..off + 4].try_into().unwrap()),
                _ => return Err(format!("Unsupported WAV format {format}/{bits}-bit")),
            };
            pair[c] = v;
        }
        if ch == 1 {
            pair[1] = pair[0];
        }
        mono_stereo.push(pair);
    }
    // linear resample to 48 kHz
    let out_frames = (frames as u64 * SAMPLE_RATE as u64 / rate as u64) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let src = i as f64 * rate as f64 / SAMPLE_RATE as f64;
        let idx = (src as usize).min(frames.saturating_sub(1));
        let next = (idx + 1).min(frames.saturating_sub(1));
        let frac = (src - idx as f64) as f32;
        for c in 0..2 {
            out.push(mono_stereo[idx][c] * (1.0 - frac) + mono_stereo[next][c] * frac);
        }
    }
    Ok(out)
}

/// Load a WAV file and queue it on the soundboard channel (mixed into
/// recording/stream output). Returns the clip duration in seconds.
pub fn play_soundboard(state: &SharedAudio, path: &str, volume: f32) -> Result<f32, String> {
    if path.trim().is_empty() {
        return Err("Set a WAV file path for this pad first".into());
    }
    let samples = if let Some(name) = path.strip_prefix("builtin:") {
        synth_builtin_pad(name).ok_or_else(|| format!("Unknown built-in pad {name}"))?
    } else {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read {path}: {e}"))?;
        parse_wav(&bytes)?
    };
    let secs = samples.len() as f32 / 2.0 / SAMPLE_RATE as f32;
    let scaled: Vec<f32> = samples.iter().map(|s| s * volume.clamp(0.0, 2.0)).collect();
    let mut st = state.lock().unwrap();
    st.soundboard.ring.clear();
    // cap at 60 seconds to bound memory
    let cap = SAMPLE_RATE as usize * 60 * 2;
    st.soundboard.ring.extend(scaled.into_iter().take(cap));
    Ok(secs)
}

pub fn stop_soundboard(state: &SharedAudio) {
    state.lock().unwrap().soundboard.ring.clear();
}

pub fn list_input_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let mut names = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for d in devices {
            if let Ok(desc) = d.description() {
                let name = desc.name().to_string();
                names.push(name);
            }
        }
    }
    names
}

pub fn default_input_name() -> Option<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    cpal::default_host()
        .default_input_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()))
}

struct Resampler {
    src_rate: u32,
    pos: f64,
    last: [f32; 2],
    /// Reused scratch (1.0.52): the capture callback used to
    /// allocate a converted Vec, a stereo Vec and an output
    /// Vec on EVERY cpal callback. All three buffers now live
    /// here / in the callback closure and reach steady-state
    /// capacity after the first callbacks.
    stereo: Vec<[f32; 2]>,
    scratch_in: Vec<f32>,
}
impl Resampler {
    fn new(src_rate: u32) -> Self {
        Self {
            src_rate,
            pos: 0.0,
            last: [0.0, 0.0],
            stereo: Vec::new(),
            scratch_in: Vec::new(),
        }
    }
    /// input interleaved with `channels`, output stereo 48k
    /// into the caller's reused buffer (cleared first).
    fn process_into(&mut self, input: &[f32], channels: usize, out: &mut Vec<f32>) {
        out.clear();
        if channels == 0 {
            return;
        }
        let frames = input.len() / channels;
        self.stereo.clear();
        self.stereo.push(self.last);
        for i in 0..frames {
            let l = input[i * channels];
            let r = if channels > 1 {
                input[i * channels + 1]
            } else {
                l
            };
            self.stereo.push([l, r]);
        }
        if let Some(last) = self.stereo.last() {
            self.last = *last;
        }
        let step = self.src_rate as f64 / SAMPLE_RATE as f64;
        let mut p = self.pos;
        while (p as usize) + 1 < self.stereo.len() {
            let idx = p as usize;
            let frac = (p - idx as f64) as f32;
            for c in 0..2 {
                out.push(
                    self.stereo[idx][c] * (1.0 - frac) + self.stereo[idx + 1][c] * frac,
                );
            }
            p += step;
        }
        self.pos = p - (self.stereo.len() - 1) as f64;
        if self.pos < 0.0 {
            self.pos = 0.0;
        }
    }
    /// Typed capture samples (i16/u16/f32) converted through
    /// the reused scratch, no per-callback allocation.
    fn process_typed<T: Copy>(
        &mut self,
        data: &[T],
        channels: usize,
        conv: impl Fn(T) -> f32,
        out: &mut Vec<f32>,
    ) {
        let mut scratch = std::mem::take(&mut self.scratch_in);
        scratch.clear();
        scratch.extend(data.iter().map(|s| conv(*s)));
        self.process_into(&scratch, channels, out);
        self.scratch_in = scratch;
    }
    #[cfg(test)]
    fn process(&mut self, input: &[f32], channels: usize) -> Vec<f32> {
        let mut out = Vec::new();
        self.process_into(input, channels, &mut out);
        out
    }
}

pub struct AudioCapture {
    stop: Arc<AtomicBool>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl AudioCapture {
    pub fn start(state: SharedAudio, mic_device: &str, desktop_device: &str) -> Self {
        Self::start_with_app(state, mic_device, desktop_device, 0)
    }
    pub fn start_with_app(
        state: SharedAudio,
        mic_device: &str,
        desktop_device: &str,
        app_pid: u32,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::new();
        // microphone via cpal
        {
            let state = state.clone();
            let stop = stop.clone();
            let want = mic_device.to_owned();
            handles.push(std::thread::spawn(move || {
                run_cpal_input(state, stop, &want, true);
            }));
        }
        // desktop
        #[cfg(windows)]
        {
            let state = state.clone();
            let stop = stop.clone();
            handles.push(std::thread::spawn(move || {
                run_wasapi_loopback(state, stop, app_pid);
            }));
            let _ = desktop_device;
        }
        #[cfg(not(windows))]
        {
            let state = state.clone();
            let stop = stop.clone();
            let want = desktop_device.to_owned();
            handles.push(std::thread::spawn(move || {
                run_cpal_input(state, stop, &want, false);
            }));
        }
        Self { stop, handles }
    }
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

/// Capture thread with automatic stream recovery. A cpal
/// stream error (buffer underrun/overrun on Ximena's mic,
/// 2026-12-26; device busy/unplugged; privacy permission)
/// used to kill the channel permanently. Now the stream is
/// reopened with backoff and progressively larger buffers
/// until `stop`, and the mixer shows the error + recovery
/// state honestly instead of a dead meter.
fn run_cpal_input(state: SharedAudio, stop: Arc<AtomicBool>, want: &str, is_mic: bool) {
    let mut attempt: u32 = 0;
    while !stop.load(Ordering::SeqCst) {
        let ran_for = run_cpal_once(&state, &stop, want, is_mic, attempt);
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match ran_for {
            // Unsupported sample format will never fix itself.
            None => break,
            Some(dur) => {
                // A stream that ran healthily resets the backoff.
                if dur >= std::time::Duration::from_secs(10) {
                    attempt = 0;
                }
                attempt += 1;
                let wait = recovery_backoff(attempt - 1);
                {
                    let mut st = state.lock().unwrap();
                    let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
                    ch.running = true;
                    ch.peak = 0.0;
                    let base = ch
                        .error
                        .clone()
                        .unwrap_or_else(|| "Audio stream berhenti.".into());
                    ch.error = Some(format!(
                        "{base} Memulihkan otomatis (percobaan {attempt})…"
                    ));
                }
                let deadline = std::time::Instant::now() + wait;
                while !stop.load(Ordering::SeqCst)
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    let mut st = state.lock().unwrap();
    let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
    ch.running = false;
    ch.peak = 0.0;
}

/// One stream lifetime. Returns how long it ran, or None for a
/// permanent failure (unsupported format) that retrying
/// cannot fix.
fn run_cpal_once(
    state: &SharedAudio,
    stop: &Arc<AtomicBool>,
    want: &str,
    is_mic: bool,
    attempt: u32,
) -> Option<std::time::Duration> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let started = std::time::Instant::now();
    let host = cpal::default_host();
    let device = if want.is_empty() {
        if is_mic {
            host.default_input_device()
        } else {
            // Linux: look for a monitor source
            host.input_devices().ok().and_then(|mut ds| {
                ds.find(|d| {
                    d.description()
                        .map(|desc| desc.name().to_lowercase().contains("monitor"))
                        .unwrap_or(false)
                })
            })
        }
    } else {
        host.input_devices().ok().and_then(|mut ds| {
            ds.find(|d| {
                d.description()
                    .map(|desc| desc.name() == want)
                    .unwrap_or(false)
            })
        })
    };
    let Some(device) = device else {
        let mut st = state.lock().unwrap();
        let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
        ch.error = Some(if is_mic {
            "mic_not_found".into()
        } else {
            "desktop_not_found".into()
        });
        ch.running = false;
        return Some(started.elapsed());
    };
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Unknown".into());
    let config = match device.default_input_config() {
        Ok(c) => c,
        Err(e) => {
            let mut st = state.lock().unwrap();
            let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
            ch.error = Some("mic_config_error".into()); let _ = e;
            return Some(started.elapsed());
        }
    };
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let sample_format = config.sample_format();
    let mut stream_config: cpal::StreamConfig = config.config();
    if let Some(frames) = recovery_buffer_frames(attempt) {
        stream_config.buffer_size = cpal::BufferSize::Fixed(frames);
    }
    {
        let mut st = state.lock().unwrap();
        let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
        ch.device_name = name;
        ch.error = None;
        ch.running = true;
        ch.started = Some(std::time::Instant::now());
        ch.last_signal = None;
    }
    let resampler = Arc::new(Mutex::new(Resampler::new(rate)));
    // Stream errors (underrun/overrun, privacy permission,
    // device unplugged/busy) must reach the mixer UI and
    // trigger a reopen, not just stderr and a dead channel.
    let failed = Arc::new(AtomicBool::new(false));
    let err_state = state.clone();
    let err_failed = failed.clone();
    let err_fn = move |e| {
        err_failed.store(true, Ordering::SeqCst);
        let mut st = err_state.lock().unwrap();
        let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
        let _ = e;
        ch.error = Some("mic_stream_error".into());
        ch.peak = 0.0;
    };
    macro_rules! build {
        ($t:ty, $conv:expr) => {{
            let state = state.clone();
            let resampler = resampler.clone();
            // Reused across callbacks (1.0.52): zero steady-
            // state allocation in the capture callback.
            let mut out_buf: Vec<f32> = Vec::new();
            device.build_input_stream(
                stream_config.clone(),
                move |data: &[$t], _: &cpal::InputCallbackInfo| {
                    resampler
                        .lock()
                        .unwrap()
                        .process_typed(data, channels, $conv, &mut out_buf);
                    let mut st = state.lock().unwrap();
                    let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
                    push_samples(ch, &out_buf);
                },
                err_fn,
                None,
            )
        }};
    }
    let stream = match sample_format {
        cpal::SampleFormat::F32 => build!(f32, |s: f32| s),
        cpal::SampleFormat::I16 => build!(i16, |s: i16| s as f32 / 32768.0),
        cpal::SampleFormat::U16 => build!(u16, |s: u16| (s as f32 - 32768.0) / 32768.0),
        other => {
            let mut st = state.lock().unwrap();
            let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
            ch.error = Some(format!("Unsupported audio format {other:?}"));
            ch.running = false;
            return None;
        }
    };
    match stream {
        Ok(stream) => {
            if let Err(e) = stream.play() {
                let mut st = state.lock().unwrap();
                let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
                ch.error = Some("mic_stream_error".into()); let _ = e;
                return Some(started.elapsed());
            }
            while !stop.load(Ordering::SeqCst) && !failed.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            drop(stream);
        }
        Err(e) => {
            let mut st = state.lock().unwrap();
            let ch = if is_mic { &mut st.mic } else { &mut st.desktop };
            ch.error = Some("mic_not_found".into()); let _ = e;
        }
    }
    Some(started.elapsed())
}

#[cfg(windows)]
fn run_wasapi_loopback(state: SharedAudio, stop: Arc<AtomicBool>, app_pid: u32) {
    #[cfg(not(windows))]
    let _ = app_pid;
    // Implemented in capture_windows.rs via the wasapi crate.
    crate::capture_windows::wasapi_loopback(state, stop, app_pid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soundboard_long_pad_not_trimmed_in_drain_tracks() {
        // Regression: 0.5s backlog trim chopped long pads.
        let state = new_shared();
        let frames = 48000 * 2; // 2 seconds ramp
        let ramp: Vec<f32> = (0..frames)
            .flat_map(|i| [i as f32 / frames as f32, 0.0])
            .collect();
        {
            let mut st = state.lock().unwrap();
            push_samples(&mut st.soundboard, &ramp);
        }
        let mut pro = crate::extras::ProChain::new(crate::extras::ProAudio::default());
        let mut heard = Vec::new();
        for _ in 0..60 {
            let tracks = drain_tracks(&state, 1600, 1.0, false, 1.0, false, &mut pro);
            heard.extend(tracks[3].iter().step_by(2).copied());
        }
        assert_eq!(heard.len(), frames);
        assert!(
            heard[1600] > 0.01 && heard[1600] < 0.05,
            "jumped: {}",
            heard[1600]
        );
        assert!(heard[frames - 1] > 0.99);
    }

    #[test]
    fn muted_or_absent_mic_skips_denoise_and_tts_unchanged() {
        // 1.0.41: mic muted (loud samples queued) or absent
        // (empty ring, unmuted) -> mic track exact zeros, and
        // the TTS/extras bus + mix are bit-identical either way.
        let tts: Vec<f32> = (0..1600)
            .flat_map(|i| {
                let v = (i as f32 / 1600.0) * 0.8 - 0.4;
                [v, -v]
            })
            .collect();
        let run = |with_mic: bool, mic_muted: bool| {
            let state = new_shared();
            if with_mic {
                let mut st = state.lock().unwrap();
                push_samples(&mut st.mic, &vec![0.9f32; 1600 * 2]);
            }
            push_tts_audio(&state, &tts);
            let mut pro =
                crate::extras::ProChain::new(crate::extras::ProAudio::default());
            drain_tracks(&state, 1600, 1.0, mic_muted, 1.0, true, &mut pro)
        };
        let muted = run(true, true);
        let absent = run(false, false);
        for tracks in [&muted, &absent] {
            assert!(tracks[1].iter().all(|v| *v == 0.0), "mic not zero");
            assert_eq!(tracks[3], tts, "TTS/extras changed");
            assert_eq!(tracks[0], tts, "mix != TTS alone");
        }
        assert_eq!(muted, absent);
    }

    #[test]
    fn silent_mic_device_skips_processing_tts_unchanged() {
        // 1.0.52: mic device present, unmuted, but delivering
        // digital silence (peak <= -60 dB) must behave exactly
        // like muted/absent: mic track exact zeros (no RNNoise
        // on silence), TTS bus + mix bit-identical.
        let tts: Vec<f32> = (0..1600)
            .flat_map(|i| {
                let v = (i as f32 / 1600.0) * 0.8 - 0.4;
                [v, -v]
            })
            .collect();
        let state = new_shared();
        {
            let mut st = state.lock().unwrap();
            push_samples(&mut st.mic, &vec![0.0005f32; 1600 * 2]);
        }
        push_tts_audio(&state, &tts);
        let mut pro = crate::extras::ProChain::new(crate::extras::ProAudio::default());
        let tracks = drain_tracks(&state, 1600, 1.0, false, 1.0, true, &mut pro);
        assert!(tracks[1].iter().all(|v| *v == 0.0), "silent mic not zero");
        assert_eq!(tracks[3], tts, "TTS/extras changed");
        assert_eq!(tracks[0], tts, "mix != TTS alone");
    }

    #[test]
    fn mix_bus_soft_limited_not_hard_clipped() {
        // Loud TTS (0.9) + loud desktop (0.9) = 1.8 pre-limit:
        // mix must stay under the ceiling, stay positive and
        // monotonic in input, never flat-top at exactly 1.0.
        let run = |level: f32| {
            let state = new_shared();
            {
                let mut st = state.lock().unwrap();
                push_samples(&mut st.desktop, &vec![level; 1600 * 2]);
            }
            push_tts_audio(&state, &vec![level; 1600 * 2]);
            let mut pro =
                crate::extras::ProChain::new(crate::extras::ProAudio::default());
            drain_tracks(&state, 1600, 0.0, true, 1.0, false, &mut pro)[0][0]
        };
        let (a, b, c) = (run(0.3), run(0.45), run(0.9));
        assert!((a - 0.6).abs() < 1e-6, "below knee identity: {a}");
        assert!(b > 0.882 && b <= MIX_CEILING, "knee region: {b}");
        assert!(c > b && c <= MIX_CEILING && c < 1.0, "limited: {c}");
        // drain_mixed path limits too, NaN cannot pass through.
        let state = new_shared();
        push_tts_audio(&state, &[2.0, f32::NAN, -2.0, 0.5]);
        let out = drain_mixed(&state, 2, 0.0, true, 0.0, true);
        assert!(out[0] <= MIX_CEILING && out[0] > 0.9, "{out:?}");
        assert_eq!(out[1], 0.0);
        assert!(out[2] >= -MIX_CEILING && out[2] < -0.9, "{out:?}");
        assert_eq!(out[3], 0.5);
    }

    #[test]
    fn resampler_reuses_buffers_no_per_callback_alloc() {
        let mut r = Resampler::new(44100);
        let input = vec![0.5f32; 1024 * 2];
        let mut out: Vec<f32> = Vec::new();
        r.process_into(&input, 2, &mut out);
        let (ptr, cap) = (out.as_ptr(), out.capacity());
        let stereo_cap = r.stereo.capacity();
        for _ in 0..50 {
            r.process_into(&input, 2, &mut out);
        }
        assert_eq!(out.as_ptr(), ptr, "output buffer reallocated");
        assert_eq!(out.capacity(), cap);
        assert_eq!(r.stereo.capacity(), stereo_cap);
        // Typed path (i16 capture) reuses its scratch too.
        let data = vec![16384i16; 1024 * 2];
        r.process_typed(&data, 2, |s: i16| s as f32 / 32768.0, &mut out);
        let scratch_cap = r.scratch_in.capacity();
        assert!(scratch_cap >= data.len());
        r.process_typed(&data, 2, |s: i16| s as f32 / 32768.0, &mut out);
        assert_eq!(r.scratch_in.capacity(), scratch_cap);
        assert!(out.iter().all(|v| (*v - 0.5).abs() < 0.01), "{:?}", &out[..4]);
    }

    #[test]
    fn meter_decays_and_hint_agrees_with_signal() {
        // Fresh peak shows; stale peak decays to silence.
        assert!((display_peak(0.5, 0.1, 1.0) - 0.5).abs() < 0.001);
        assert!(display_peak(0.5, 2.0, 1.0) < 0.001);
        assert_eq!(display_peak(0.0, 0.0, 2.0), 0.0);
        // Signal 1 s ago: no hint (meter may still show decay).
        assert!(!no_signal_hint(true, false, Some(30.0), Some(1.0)));
        // No signal ever, up 30 s: hint.
        assert!(no_signal_hint(true, false, Some(30.0), None));
        // Just started: no hint yet.
        assert!(!no_signal_hint(true, false, Some(1.0), None));
        // Error state shows the error, not the hint.
        assert!(!no_signal_hint(true, true, Some(30.0), None));
        // Desktop loopback path: push_samples-equivalent signal
        // tracking means a loud buffer clears the hint.
        let state = new_shared();
        {
            let mut st = state.lock().unwrap();
            st.desktop.running = true;
            st.desktop.started =
                Some(std::time::Instant::now() - std::time::Duration::from_secs(30));
            push_samples(&mut st.desktop, &[0.25, -0.25]);
            assert!(st.desktop.last_signal.is_some());
            assert!(st.desktop.peak_at.is_some());
        }
    }

    #[test]
    fn stream_recovery_backoff_and_buffers() {
        assert_eq!(recovery_backoff(0).as_millis(), 500);
        assert_eq!(recovery_backoff(1).as_millis(), 1000);
        assert_eq!(recovery_backoff(2).as_millis(), 2000);
        assert_eq!(recovery_backoff(10).as_millis(), 5000);
        // Default, then larger buffers, cycling back to default
        // in case the device rejects fixed sizes.
        assert_eq!(recovery_buffer_frames(0), None);
        assert_eq!(recovery_buffer_frames(1), Some(2048));
        assert_eq!(recovery_buffer_frames(2), Some(4096));
        assert_eq!(recovery_buffer_frames(3), Some(8192));
        assert_eq!(recovery_buffer_frames(4), None);
    }

    #[test]
    fn resampler_44100_to_48000() {
        let mut r = Resampler::new(44100);
        let input = vec![0.5f32; 44100 * 2];
        let out = r.process(&input, 2);
        // ~48000 stereo frames
        assert!(
            (out.len() / 2).abs_diff(48000) < 100,
            "got {}",
            out.len() / 2
        );
    }

    #[test]
    fn mix_gain_and_mute() {
        let state = new_shared();
        {
            let mut st = state.lock().unwrap();
            push_samples(&mut st.mic, &[0.5, 0.5, 0.5, 0.5]);
            push_samples(&mut st.desktop, &[0.25, 0.25, 0.25, 0.25]);
        }
        let out = drain_mixed(&state, 2, 1.0, false, 1.0, false);
        assert_eq!(out, vec![0.75, 0.75, 0.75, 0.75]);
        {
            let mut st = state.lock().unwrap();
            push_samples(&mut st.mic, &[0.5, 0.5]);
        }
        let out = drain_mixed(&state, 1, 1.0, true, 1.0, false);
        assert_eq!(out, vec![0.0, 0.0]);
    }

    #[test]
    fn soundboard_wav_parse_and_mix() {
        // build a tiny 48 kHz stereo PCM16 WAV, 480 frames of 0.5
        let mut wav: Vec<u8> = Vec::new();
        let data_len = 480 * 2 * 2;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&(48000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data_len as u32).to_le_bytes());
        for _ in 0..480 * 2 {
            wav.extend_from_slice(&16384i16.to_le_bytes());
        }
        let samples = parse_wav(&wav).expect("parse wav");
        assert_eq!(samples.len(), 960);
        assert!((samples[0] - 0.5).abs() < 0.001);
        let state = new_shared();
        {
            let mut st = state.lock().unwrap();
            st.soundboard.ring.extend(samples.iter().copied());
        }
        let out = drain_mixed(&state, 2, 1.0, true, 1.0, true);
        assert!((out[0] - 0.5).abs() < 0.001, "soundboard in mix: {out:?}");
        stop_soundboard(&state);
        let out = drain_mixed(&state, 2, 1.0, true, 1.0, true);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0]);
    }
}

// ================= Built-in soundboard pads (own synthesis, CC0) =================
pub const BUILTIN_PADS: &[&str] = &[
    "Ding",
    "Pop",
    "Whoosh",
    "Applause",
    "Drum Roll",
    "Buzzer",
    "Victory",
    "Alert",
    "Cricket",
    "Rimshot",
    "Sad Trombone",
    "Air Horn",
];

/// Synthesize one built-in pad as stereo f32 PCM at SAMPLE_RATE.
/// Every sound is generated from oscillators/noise here; no samples.
pub fn synth_builtin_pad(name: &str) -> Option<Vec<f32>> {
    let sr = SAMPLE_RATE as f32;
    let mut mono: Vec<f32> = Vec::new();
    let tone = |mono: &mut Vec<f32>, freq: f32, secs: f32, decay: f32, square: bool| {
        let n = (sr * secs) as usize;
        for i in 0..n {
            let t = i as f32 / sr;
            let env = (-decay * t).exp();
            let v = if square {
                if (2.0 * std::f32::consts::PI * freq * t).sin() >= 0.0 {
                    0.6
                } else {
                    -0.6
                }
            } else {
                (2.0 * std::f32::consts::PI * freq * t).sin()
            };
            mono.push(v * env * 0.8);
        }
    };
    let mut noise_state = 0x12345678u32;
    let mut noise = move || {
        noise_state ^= noise_state << 13;
        noise_state ^= noise_state >> 17;
        noise_state ^= noise_state << 5;
        (noise_state as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    match name {
        "Ding" => {
            tone(&mut mono, 1318.0, 0.7, 6.0, false);
        }
        "Pop" => {
            tone(&mut mono, 520.0, 0.12, 30.0, false);
        }
        "Whoosh" => {
            let n = (sr * 0.6) as usize;
            let mut lp = 0.0f32;
            for i in 0..n {
                let a = 0.02 + 0.3 * (i as f32 / n as f32);
                lp += (noise() - lp) * a;
                mono.push(lp * (i as f32 / n as f32 * std::f32::consts::PI).sin() * 0.9);
            }
        }
        "Applause" => {
            for burst in 0..24 {
                let gap = (sr * (0.03 + (burst % 5) as f32 * 0.012)) as usize;
                mono.extend(std::iter::repeat(0.0).take(gap));
                for _ in 0..(sr * 0.03) as usize {
                    mono.push(noise() * 0.5);
                }
            }
        }
        "Drum Roll" => {
            for hit in 0..40 {
                let gap = (sr * (0.09 - hit as f32 * 0.0015)) as usize;
                tone(&mut mono, 180.0, 0.03, 60.0, false);
                mono.extend(std::iter::repeat(0.0).take(gap));
            }
        }
        "Buzzer" => {
            tone(&mut mono, 160.0, 0.8, 0.5, true);
        }
        "Victory" => {
            for f in [523.0, 659.0, 784.0, 1046.0] {
                tone(&mut mono, f, 0.22, 3.0, false);
            }
        }
        "Alert" => {
            for _ in 0..3 {
                tone(&mut mono, 880.0, 0.15, 2.0, false);
                mono.extend(std::iter::repeat(0.0).take((sr * 0.08) as usize));
            }
        }
        "Cricket" => {
            for _ in 0..6 {
                tone(&mut mono, 4200.0, 0.05, 20.0, false);
                mono.extend(std::iter::repeat(0.0).take((sr * 0.09) as usize));
            }
        }
        "Rimshot" => {
            tone(&mut mono, 220.0, 0.08, 40.0, false);
            tone(&mut mono, 220.0, 0.08, 40.0, false);
            for _ in 0..(sr * 0.25) as usize {
                mono.push(noise() * 0.4);
            }
        }
        "Sad Trombone" => {
            for f in [466.0, 440.0, 415.0, 392.0] {
                tone(&mut mono, f, 0.35, 1.5, false);
            }
        }
        "Air Horn" => {
            let n = (sr * 0.9) as usize;
            for i in 0..n {
                let t = i as f32 / sr;
                let v = (2.0 * std::f32::consts::PI * 370.0 * t).sin()
                    + (2.0 * std::f32::consts::PI * 466.0 * t).sin();
                mono.push(v * 0.35 * (1.0 - i as f32 / n as f32 * 0.4));
            }
        }
        _ => return None,
    }
    // stereo interleave
    let mut out = Vec::with_capacity(mono.len() * 2);
    for s in mono {
        out.push(s);
        out.push(s);
    }
    Some(out)
}

#[cfg(test)]
mod builtin_pad_tests {
    use super::*;
    #[test]
    fn twelve_pads_all_audible() {
        assert_eq!(BUILTIN_PADS.len(), 12);
        for name in BUILTIN_PADS {
            let pcm = synth_builtin_pad(name).unwrap_or_else(|| panic!("pad {name}"));
            assert!(pcm.len() > 4800, "{name} too short");
            let peak = pcm.iter().fold(0f32, |a, s| a.max(s.abs()));
            assert!(peak > 0.1 && peak <= 1.0, "{name} peak {peak}");
        }
        assert!(synth_builtin_pad("nope").is_none());
    }
}

#[cfg(test)]
mod tts_sync_tests {
    use super::*;
    #[test]
    fn mouth_envelope_starts_and_stops_with_voice() {
        // 0.3 s silence, 0.6 s loud tone, 0.6 s silence (stereo 48k).
        let mut s = vec![0.0f32; 48_000 * 2 * 3 / 10];
        for i in 0..48_000 * 6 / 10 {
            let v = (i as f32 * 0.11).sin() * 0.5;
            s.push(v); s.push(v);
        }
        s.extend(vec![0.0f32; 48_000 * 2 * 6 / 10]);
        let env = tts_envelope(&s);
        assert!(env[..6].iter().all(|l| *l == 0.0), "mouth closed before voice: {:?}", &env[..6]);
        assert!(env[12..24].iter().any(|l| *l > 0.2), "mouth opens with voice");
        assert!(*env.last().unwrap() == 0.0, "mouth closed after voice stops");
        // Timeline lookup: playing now, finished after duration.
        begin_tts_playback(&s);
        assert!(tts_is_playing());
        assert!(tts_level_now().is_some());
    }

    #[test]
    fn mouth_chatters_not_held_open() {
        let mut s = Vec::new();
        for i in 0..48_000 * 2 {
            let v = (i as f32 * 0.11).sin() * 0.6;
            s.push(v); s.push(v);
        }
        let env = tts_envelope(&s);
        assert!(env.iter().all(|l| *l <= 0.62), "never a wide gape");
        let closed = env.iter().filter(|l| **l < 0.08).count();
        assert!(closed >= 8, "closes between syllables, closed={closed}");
        assert!(env.iter().filter(|l| **l > 0.1 && **l < 0.35).count() >= 5);
        // 1.0.37: quiet speech still visibly moves the mouth
        // (Ximena: mingkem terus). RMS ~0.07 tone must open > 0.15.
        let mut quiet = Vec::new();
        for i in 0..48_000 {
            let v = (i as f32 * 0.11).sin() * 0.1;
            quiet.push(v); quiet.push(v);
        }
        let qenv = tts_envelope(&quiet);
        assert!(qenv.iter().any(|l| *l > 0.15), "quiet voice opens mouth: {:?}", &qenv[..20]);
    }
}

#[cfg(test)]
mod tts_queue_tests {
    use super::*;
    #[test]
    fn long_tts_utterance_not_chopped_and_no_underrun_when_buffered() {
        // Regression 1.0.34: 6 s utterance pushed at once used to
        // keep only the last 2 s (ring cap) -> suara putus-putus.
        let state = new_shared();
        let frames = SAMPLE_RATE as usize * 6;
        let ramp: Vec<f32> = (0..frames)
            .flat_map(|i| [i as f32 / frames as f32, 0.0])
            .collect();
        push_tts_audio(&state, &ramp);
        assert!(tts_ring_secs(&state) > 5.9);
        // Drain like the engine at 30 fps with a simulated CPU stall
        // (one 1.5 s catch-up drain): every sample arrives in order,
        // zero underruns while buffered.
        let mut heard = Vec::new();
        let mut pro = crate::extras::ProChain::new(crate::extras::ProAudio::default());
        for tick in 0..200 {
            let n = if tick == 30 { SAMPLE_RATE as usize * 3 / 2 } else { 1600 };
            let tracks = drain_tracks(&state, n, 0.0, true, 0.0, true, &mut pro);
            heard.extend(tracks[3].iter().step_by(2).copied());
            if heard.len() >= frames { break; }
        }
        assert!(heard[0] < 0.001, "beginning chopped: {}", heard[0]);
        assert!(heard[frames - 1] > 0.99);
        let (under, dropped, _) = tts_stats(&state);
        assert_eq!(dropped, 0);
        assert_eq!(under, 0, "buffered speech must not underrun");
    }
    #[test]
    fn underrun_counted_honestly_when_ring_empty_mid_speech() {
        let state = new_shared();
        push_tts_audio(&state, &vec![0.5f32; SAMPLE_RATE as usize * 2]); // 1 s
        {
            let mut st = state.lock().unwrap();
            st.tts.ring.clear(); // simulate lost audio
            st.tts.expected_until =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        }
        let mut pro = crate::extras::ProChain::new(crate::extras::ProAudio::default());
        let _ = drain_tracks(&state, 1600, 0.0, true, 0.0, true, &mut pro);
        assert_eq!(tts_stats(&state).0, 1);
    }
}
