//! Adaptive performance monitor + Self-Test benchmark harness.
//!
//! Target machine class: Acer Aspire 3, Ryzen 3 3200U (2 cores /
//! 4 threads), Vega 3 iGPU. On that laptop the compose + browser
//! stage + encode + UI paths all compete for the same four threads,
//! so "is it lagging" is not enough: this module records *which*
//! resource is the bottleneck (CPU, RAM, encoder, frame time) and
//! turns that into a graded adaptive plan.
//!
//! Degradation order is deliberate and must stay this way:
//! preview first (only the operator sees it), then stage fps and
//! non-essential effects, and LIVE output quality only as the very
//! last step (level 3). Audio is never degraded by any level.
//!
//! Everything except `run_benchmarks` is pure logic with no clock
//! and no I/O (ring pushes never allocate; percentile assessment
//! copies its window, so call it at 1 Hz, not per frame), and it
//! is unit tested with synthetic samples. Callers feed the monitor:
//! `push_frame_ms` per output frame and `push_second` about once
//! per second, then ask `assessment()` / drive an
//! `AdaptiveController` with the desired level.

use crate::memguard::GuardLevel;

// ---------------------------------------------------------------------
// Ring-buffer statistics (pure)
// ---------------------------------------------------------------------

/// Fixed-capacity ring of `f32` samples. `push` never allocates
/// after construction; the oldest sample is overwritten.
#[derive(Clone, Debug)]
pub struct StatRing {
    buf: Vec<f32>,
    head: usize, // next write position
    len: usize,
}

impl StatRing {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            buf: vec![0.0; capacity],
            head: 0,
            len: 0,
        }
    }
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    pub fn push(&mut self, value: f32) {
        // NaN/inf would poison every statistic; drop them at the
        // door instead of letting one bad reading fake an overload
        // (or hide a real one).
        if !value.is_finite() {
            return;
        }
        self.buf[self.head] = value;
        self.head = (self.head + 1) % self.buf.len();
        if self.len < self.buf.len() {
            self.len += 1;
        }
    }
    /// Samples oldest-first.
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        let start = if self.len < self.buf.len() {
            0
        } else {
            self.head
        };
        (0..self.len).map(move |i| self.buf[(start + i) % self.buf.len()])
    }
    pub fn last(&self) -> Option<f32> {
        if self.len == 0 {
            None
        } else {
            Some(self.buf[(self.head + self.buf.len() - 1) % self.buf.len()])
        }
    }
    pub fn mean(&self) -> Option<f32> {
        if self.len == 0 {
            None
        } else {
            Some(self.iter().sum::<f32>() / self.len as f32)
        }
    }
    pub fn min(&self) -> Option<f32> {
        self.iter().reduce(f32::min)
    }
    pub fn max(&self) -> Option<f32> {
        self.iter().reduce(f32::max)
    }
    /// Nearest-rank percentile, `p` in 0..=100. Copies and sorts
    /// the window; call it on a 1 Hz assessment tick, not per frame.
    pub fn percentile(&self, p: f32) -> Option<f32> {
        if self.len == 0 {
            return None;
        }
        let mut v: Vec<f32> = self.iter().collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let rank = ((p.clamp(0.0, 100.0) / 100.0) * v.len() as f32).ceil() as usize;
        Some(v[rank.saturating_sub(1).min(v.len() - 1)])
    }
    pub fn p50(&self) -> Option<f32> {
        self.percentile(50.0)
    }
    pub fn p95(&self) -> Option<f32> {
        self.percentile(95.0)
    }
    pub fn p99(&self) -> Option<f32> {
        self.percentile(99.0)
    }
    /// How many samples in the window exceed `threshold`.
    pub fn count_above(&self, threshold: f32) -> usize {
        self.iter().filter(|v| *v > threshold).count()
    }
    /// Fraction of the window above `threshold` (0.0 when empty).
    pub fn ratio_above(&self, threshold: f32) -> f32 {
        if self.len == 0 {
            0.0
        } else {
            self.count_above(threshold) as f32 / self.len as f32
        }
    }
    /// The newest `n` samples, oldest-first.
    pub fn recent(&self, n: usize) -> Vec<f32> {
        let all: Vec<f32> = self.iter().collect();
        let skip = all.len().saturating_sub(n);
        all[skip..].to_vec()
    }
    /// Nearest-rank percentile over only the newest `n` samples.
    /// Adaptive decisions use this: a p95 over the full 3-minute
    /// window would keep the level raised long after the machine
    /// recovered, and would react just as slowly to new trouble.
    pub fn percentile_recent(&self, n: usize, p: f32) -> Option<f32> {
        let mut v = self.recent(n);
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let rank = ((p.clamp(0.0, 100.0) / 100.0) * v.len() as f32).ceil() as usize;
        Some(v[rank.saturating_sub(1).min(v.len() - 1)])
    }
    pub fn mean_recent(&self, n: usize) -> Option<f32> {
        let v = self.recent(n);
        if v.is_empty() {
            None
        } else {
            Some(v.iter().sum::<f32>() / v.len() as f32)
        }
    }
}

// ---------------------------------------------------------------------
// Bottleneck classification + desired adaptive level (pure)
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bottleneck {
    None,
    Cpu,
    Memory,
    Encoder,
    FrameTime,
}

impl Bottleneck {
    pub fn label(self) -> &'static str {
        match self {
            Bottleneck::None => "none",
            Bottleneck::Cpu => "CPU",
            Bottleneck::Memory => "RAM",
            Bottleneck::Encoder => "encoder",
            Bottleneck::FrameTime => "frame time",
        }
    }
}

/// Why a level was chosen, as a bitmask so reports can name the
/// exact signals instead of a bare number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reasons(u16);

impl Reasons {
    pub const CPU_HIGH: u16 = 1 << 0;
    pub const CPU_SATURATED: u16 = 1 << 1;
    pub const ENCODER_HIGH: u16 = 1 << 2;
    pub const ENCODER_OVER: u16 = 1 << 3;
    pub const FRAME_P95_OVER: u16 = 1 << 4;
    pub const FRAME_SPIKES: u16 = 1 << 5;
    pub const DROPPED_FRAMES: u16 = 1 << 6;
    pub const MEMORY_PRESSURE: u16 = 1 << 7;
    pub const MEMORY_CRITICAL: u16 = 1 << 8;

    pub fn contains(&self, bit: u16) -> bool {
        self.0 & bit != 0
    }
    fn add(&mut self, bit: u16) {
        self.0 |= bit;
    }
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }
    pub fn labels(&self) -> Vec<&'static str> {
        let table = [
            (Self::CPU_HIGH, "CPU high"),
            (Self::CPU_SATURATED, "CPU saturated"),
            (Self::ENCODER_HIGH, "encoder load high"),
            (Self::ENCODER_OVER, "encoder over frame budget"),
            (Self::FRAME_P95_OVER, "frame p95 over budget"),
            (Self::FRAME_SPIKES, "frame-time spikes"),
            (Self::DROPPED_FRAMES, "dropped frames"),
            (Self::MEMORY_PRESSURE, "RAM pressure"),
            (Self::MEMORY_CRITICAL, "RAM critical"),
        ];
        table
            .iter()
            .filter(|(bit, _)| self.contains(*bit))
            .map(|(_, label)| *label)
            .collect()
    }
}

/// One assessment input. `None` means "not measured" and never
/// counts as 0 or as overload: unread values must not fake either
/// health or trouble (same rule as the diagnostics samples).
#[derive(Clone, Copy, Debug)]
pub struct PerfInput {
    /// AdiStudio CPU as % of total machine capacity (Task Manager
    /// style, `memguard::MemSnapshot::cpu_percent`).
    pub cpu_pct: Option<f32>,
    /// Encode-path load as % of the frame budget
    /// (`EngineStats::encoder_load_pct`); >100 cannot hold fps.
    pub encoder_load_pct: Option<f32>,
    /// p95 output frame time over the recent window, ms.
    pub frame_p95_ms: Option<f32>,
    /// Frame budget the output is paced at, ms (33.3 at 30 fps).
    pub target_frame_ms: f32,
    /// Fraction of recent frames that spiked (see `is_spike`).
    pub spike_ratio: f32,
    /// Dropped output frames per second over the recent window.
    pub dropped_per_sec: f32,
    /// Memory Guard level from the latest RAM snapshot.
    pub memory: GuardLevel,
}

impl Default for PerfInput {
    fn default() -> Self {
        Self {
            cpu_pct: None,
            encoder_load_pct: None,
            frame_p95_ms: None,
            target_frame_ms: 1000.0 / 30.0,
            spike_ratio: 0.0,
            dropped_per_sec: 0.0,
            memory: GuardLevel::Normal,
        }
    }
}

/// A frame is a spike when it both misses the budget by a wide
/// margin *and* is long in absolute terms, so a 60 fps target does
/// not flag ordinary 20 ms frames and a 30 fps target does not flag
/// 40 ms jitter as a stall.
pub fn is_spike(frame_ms: f32, target_frame_ms: f32) -> bool {
    frame_ms.is_finite()
        && target_frame_ms > 0.0
        && frame_ms > target_frame_ms * 2.0
        && frame_ms > target_frame_ms + 8.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Desired adaptive level 0..=3 before hysteresis.
    pub level: u8,
    pub bottleneck: Bottleneck,
    pub reasons: Reasons,
}

/// Pure desired-level policy. Each signal votes a level; the
/// desired level is the highest vote, corroborated upward when two
/// independent signals are both at level >= 2 (that combination on
/// a 4-thread laptop does not recover by itself). Memory alone can
/// raise the level to 2 (preview/stage/effects) but never to 3:
/// level 3 degrades LIVE quality, and RAM pressure is fixed by
/// shedding preview/caches, not by touching the output.
pub fn desired_level(input: &PerfInput) -> Decision {
    let mut reasons = Reasons::default();
    // (level, bottleneck) votes from non-memory signals.
    let mut votes: Vec<(u8, Bottleneck)> = Vec::new();

    if let Some(cpu) = input.cpu_pct.filter(|v| v.is_finite()) {
        if cpu >= 92.0 {
            reasons.add(Reasons::CPU_SATURATED);
            votes.push((3, Bottleneck::Cpu));
        } else if cpu >= 82.0 {
            reasons.add(Reasons::CPU_SATURATED);
            votes.push((2, Bottleneck::Cpu));
        } else if cpu >= 68.0 {
            reasons.add(Reasons::CPU_HIGH);
            votes.push((1, Bottleneck::Cpu));
        }
    }
    if let Some(enc) = input.encoder_load_pct.filter(|v| v.is_finite()) {
        if enc >= 140.0 {
            reasons.add(Reasons::ENCODER_OVER);
            votes.push((3, Bottleneck::Encoder));
        } else if enc >= 108.0 {
            reasons.add(Reasons::ENCODER_OVER);
            votes.push((2, Bottleneck::Encoder));
        } else if enc >= 92.0 {
            reasons.add(Reasons::ENCODER_HIGH);
            votes.push((1, Bottleneck::Encoder));
        }
    }
    if let Some(p95) = input.frame_p95_ms.filter(|v| v.is_finite()) {
        if input.target_frame_ms > 0.0 {
            let ratio = p95 / input.target_frame_ms;
            if ratio >= 2.0 {
                reasons.add(Reasons::FRAME_P95_OVER);
                votes.push((3, Bottleneck::FrameTime));
            } else if ratio >= 1.45 {
                reasons.add(Reasons::FRAME_P95_OVER);
                votes.push((2, Bottleneck::FrameTime));
            } else if ratio >= 1.12 {
                reasons.add(Reasons::FRAME_P95_OVER);
                votes.push((1, Bottleneck::FrameTime));
            }
        }
    }
    if input.spike_ratio >= 0.25 {
        reasons.add(Reasons::FRAME_SPIKES);
        votes.push((2, Bottleneck::FrameTime));
    } else if input.spike_ratio >= 0.10 {
        reasons.add(Reasons::FRAME_SPIKES);
        votes.push((1, Bottleneck::FrameTime));
    }
    // Dropped frames are a symptom, not a bottleneck of their own:
    // they corroborate, and only name the bottleneck when nothing
    // else explains them (then frame time is the honest label).
    if input.dropped_per_sec >= 5.0 {
        reasons.add(Reasons::DROPPED_FRAMES);
        votes.push((3, Bottleneck::FrameTime));
    } else if input.dropped_per_sec >= 2.0 {
        reasons.add(Reasons::DROPPED_FRAMES);
        votes.push((2, Bottleneck::FrameTime));
    } else if input.dropped_per_sec >= 0.5 {
        reasons.add(Reasons::DROPPED_FRAMES);
        votes.push((1, Bottleneck::FrameTime));
    }

    let mem_level = match input.memory {
        GuardLevel::Normal => 0,
        GuardLevel::Reduced => {
            reasons.add(Reasons::MEMORY_PRESSURE);
            1
        }
        GuardLevel::Eco => {
            reasons.add(Reasons::MEMORY_CRITICAL);
            2
        }
    };

    let non_mem_max = votes.iter().map(|v| v.0).max().unwrap_or(0);
    let strong = votes.iter().filter(|v| v.0 >= 2).count();
    let mut level = non_mem_max.max(mem_level);
    if strong >= 2 && non_mem_max >= 2 {
        level = 3;
    }
    // Memory alone never reaches level 3 (see policy note above).
    if non_mem_max < 3 && strong < 2 {
        level = level.min(2);
    }

    // Bottleneck: strongest non-memory vote; ties break toward the
    // most actionable cause (encoder > frame time > CPU). Memory
    // is named when it is the only / dominant signal.
    let priority = |b: Bottleneck| match b {
        Bottleneck::Encoder => 3,
        Bottleneck::FrameTime => 2,
        Bottleneck::Cpu => 1,
        _ => 0,
    };
    let bottleneck = if level == 0 {
        Bottleneck::None
    } else if mem_level >= non_mem_max && mem_level > 0 {
        Bottleneck::Memory
    } else {
        votes
            .iter()
            .filter(|v| v.0 == non_mem_max)
            .max_by_key(|v| priority(v.1))
            .map(|v| v.1)
            .unwrap_or(Bottleneck::None)
    };

    Decision {
        level,
        bottleneck,
        reasons,
    }
}

// ---------------------------------------------------------------------
// Adaptive plan per level + hysteresis controller (pure)
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectsMode {
    /// All filters/effects as configured.
    Full,
    /// Skip the expensive cosmetic filters (beauty, sharpen, LUT,
    /// rounded corners/border, transitions). Chroma key stays: it
    /// is functional, not cosmetic.
    Reduced,
    /// No cosmetic effects at all; plain compose only.
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptivePlan {
    pub level: u8,
    /// Preview render scale (operator view only).
    pub preview_scale: f32,
    /// Preview refresh cap; 0 = preview paused, output unaffected.
    pub preview_fps_cap: u32,
    /// Browser stage (Adi AI) fps cap; caller applies
    /// `min(current, cap)` so a lower user setting is never raised.
    pub stage_fps_cap: u32,
    pub effects: EffectsMode,
    /// How many output-preset steps down to apply. Non-zero only
    /// at level 3: LIVE quality is the last thing degraded, and
    /// only when the cheaper sheds were not enough. 0 at the
    /// lightest preset simply means "nothing left to step to";
    /// frame shedding (engine governor) remains the fallback.
    pub live_preset_steps_down: u8,
}

pub fn plan_for_level(level: u8) -> AdaptivePlan {
    match level {
        0 => AdaptivePlan {
            level: 0,
            preview_scale: 1.0,
            preview_fps_cap: 30,
            stage_fps_cap: 24,
            effects: EffectsMode::Full,
            live_preset_steps_down: 0,
        },
        1 => AdaptivePlan {
            level: 1,
            preview_scale: 0.66,
            preview_fps_cap: 10,
            stage_fps_cap: 24,
            effects: EffectsMode::Full,
            live_preset_steps_down: 0,
        },
        2 => AdaptivePlan {
            level: 2,
            preview_scale: 0.4,
            preview_fps_cap: 5,
            stage_fps_cap: 20,
            effects: EffectsMode::Reduced,
            live_preset_steps_down: 0,
        },
        _ => AdaptivePlan {
            level: 3,
            preview_scale: 0.4,
            preview_fps_cap: 0,
            stage_fps_cap: 15,
            effects: EffectsMode::Off,
            live_preset_steps_down: 1,
        },
    }
}

impl AdaptivePlan {
    pub fn summary(&self) -> String {
        let effects = match self.effects {
            EffectsMode::Full => "full",
            EffectsMode::Reduced => "reduced",
            EffectsMode::Off => "off",
        };
        format!(
            "level {}: preview x{:.2} @{}fps, stage <={}fps, effects {}, LIVE preset steps down {}",
            self.level,
            self.preview_scale,
            self.preview_fps_cap,
            self.stage_fps_cap,
            effects,
            self.live_preset_steps_down
        )
    }
}

/// Hysteresis around `desired_level`, fed about once per second.
/// Worsening needs a short sustained streak (a single spike must
/// not degrade the LIVE), recovery needs a much longer calm streak
/// (no flapping around a threshold), and levels move one step at a
/// time — except a jump straight to 3, which is only desired when
/// the machine is already unable to hold the frame budget.
#[derive(Clone, Copy, Debug)]
pub struct AdaptiveController {
    level: u8,
    hot_streak: u32,
    cool_streak: u32,
}

/// Consecutive worse assessments before stepping up one level.
pub const WORSEN_SAMPLES: u32 = 3;
/// Consecutive better assessments before stepping down one level.
pub const RECOVER_SAMPLES: u32 = 15;

impl Default for AdaptiveController {
    fn default() -> Self {
        Self::new()
    }
}

impl AdaptiveController {
    pub fn new() -> Self {
        Self {
            level: 0,
            hot_streak: 0,
            cool_streak: 0,
        }
    }
    pub fn level(&self) -> u8 {
        self.level
    }
    pub fn plan(&self) -> AdaptivePlan {
        plan_for_level(self.level)
    }
    /// Feed one desired level (from `desired_level` / monitor
    /// assessment); returns the applied plan after hysteresis.
    pub fn update(&mut self, desired: u8) -> AdaptivePlan {
        let desired = desired.min(3);
        if desired > self.level {
            self.cool_streak = 0;
            if desired == 3 && self.level < 3 {
                // Critical: do not spend 3 s per intermediate level
                // while frames are already being lost.
                self.level = 3;
                self.hot_streak = 0;
            } else {
                self.hot_streak += 1;
                if self.hot_streak >= WORSEN_SAMPLES {
                    self.level += 1;
                    self.hot_streak = 0;
                }
            }
        } else if desired < self.level {
            self.hot_streak = 0;
            self.cool_streak += 1;
            if self.cool_streak >= RECOVER_SAMPLES {
                self.level -= 1;
                self.cool_streak = 0;
            }
        } else {
            self.hot_streak = 0;
            self.cool_streak = 0;
        }
        self.plan()
    }
}

// ---------------------------------------------------------------------
// Monitor: ring windows over frame times + 1 Hz samples (pure)
// ---------------------------------------------------------------------

/// Frame-time window: 900 frames = 30 s at 30 fps.
pub const FRAME_WINDOW: usize = 900;
/// 1 Hz sample window: 180 samples = 3 minutes.
pub const SECOND_WINDOW: usize = 180;

/// One ~1 Hz sample. Same `None` = not measured rule as
/// `PerfInput`; `dt_secs` is the real interval since the previous
/// sample so dropped-frame rate stays honest if the caller ticks
/// late.
#[derive(Clone, Copy, Debug)]
pub struct SecondSample {
    pub cpu_pct: Option<f32>,
    pub encoder_load_pct: Option<f32>,
    pub memory: GuardLevel,
    /// Output frames dropped since the previous sample.
    pub dropped_delta: u64,
    pub dt_secs: f32,
}

impl Default for SecondSample {
    fn default() -> Self {
        Self {
            cpu_pct: None,
            encoder_load_pct: None,
            memory: GuardLevel::Normal,
            dropped_delta: 0,
            dt_secs: 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Assessment {
    pub decision: Decision,
    pub frame_p50_ms: Option<f32>,
    pub frame_p95_ms: Option<f32>,
    pub frame_p99_ms: Option<f32>,
    pub frame_max_ms: Option<f32>,
    pub spike_count: usize,
    pub spike_ratio: f32,
    pub cpu_mean_pct: Option<f32>,
    pub cpu_p95_pct: Option<f32>,
    pub encoder_mean_pct: Option<f32>,
    pub encoder_p95_pct: Option<f32>,
    pub dropped_per_sec: f32,
    pub memory: GuardLevel,
    /// Seconds in the window spent at Eco (RAM critical).
    pub memory_eco_samples: usize,
    pub frame_samples: usize,
    pub second_samples: usize,
}

impl Assessment {
    /// Sustained-overload territory: desired level >= 2. The
    /// controller still applies its streak before acting.
    pub fn overloaded(&self) -> bool {
        self.decision.level >= 2
    }
    pub fn summary(&self) -> String {
        let fmt = |v: Option<f32>, unit: &str| {
            v.map(|x| format!("{x:.1}{unit}"))
                .unwrap_or_else(|| "-".into())
        };
        let reasons = self.decision.reasons.labels();
        format!(
            "bottleneck={} desired_level={} frame p50={} p95={} p99={} max={} spikes={} ({:.0}%) cpu mean={} p95={} encoder mean={} p95={} dropped={:.2}/s RAM={} reasons=[{}]",
            self.decision.bottleneck.label(),
            self.decision.level,
            fmt(self.frame_p50_ms, "ms"),
            fmt(self.frame_p95_ms, "ms"),
            fmt(self.frame_p99_ms, "ms"),
            fmt(self.frame_max_ms, "ms"),
            self.spike_count,
            self.spike_ratio * 100.0,
            fmt(self.cpu_mean_pct, "%"),
            fmt(self.cpu_p95_pct, "%"),
            fmt(self.encoder_mean_pct, "%"),
            fmt(self.encoder_p95_pct, "%"),
            self.dropped_per_sec,
            self.memory.label(),
            if reasons.is_empty() {
                "none".to_string()
            } else {
                reasons.join(", ")
            },
        )
    }
}

#[derive(Clone, Debug)]
pub struct PerfMonitor {
    frames_ms: StatRing,
    spikes: StatRing, // 1.0 = spike, 0.0 = normal, aligned with frames
    cpu_pct: StatRing,
    encoder_pct: StatRing,
    dropped_rate: StatRing,
    memory_levels: StatRing, // GuardLevel severity as f32
    target_frame_ms: f32,
}

impl Default for PerfMonitor {
    fn default() -> Self {
        Self::new(1000.0 / 30.0)
    }
}

impl PerfMonitor {
    pub fn new(target_frame_ms: f32) -> Self {
        Self {
            frames_ms: StatRing::new(FRAME_WINDOW),
            spikes: StatRing::new(FRAME_WINDOW),
            cpu_pct: StatRing::new(SECOND_WINDOW),
            encoder_pct: StatRing::new(SECOND_WINDOW),
            dropped_rate: StatRing::new(SECOND_WINDOW),
            memory_levels: StatRing::new(SECOND_WINDOW),
            target_frame_ms: if target_frame_ms > 0.0 {
                target_frame_ms
            } else {
                1000.0 / 30.0
            },
        }
    }
    pub fn set_target_frame_ms(&mut self, target_frame_ms: f32) {
        if target_frame_ms > 0.0 && target_frame_ms.is_finite() {
            self.target_frame_ms = target_frame_ms;
        }
    }
    pub fn reset(&mut self) {
        self.frames_ms.clear();
        self.spikes.clear();
        self.cpu_pct.clear();
        self.encoder_pct.clear();
        self.dropped_rate.clear();
        self.memory_levels.clear();
    }
    /// Record one output frame time; returns true when it spiked.
    pub fn push_frame_ms(&mut self, frame_ms: f32) -> bool {
        if !frame_ms.is_finite() || frame_ms < 0.0 {
            return false;
        }
        let spike = is_spike(frame_ms, self.target_frame_ms);
        self.frames_ms.push(frame_ms);
        self.spikes.push(if spike { 1.0 } else { 0.0 });
        spike
    }
    pub fn push_second(&mut self, sample: SecondSample) {
        if let Some(cpu) = sample.cpu_pct {
            self.cpu_pct.push(cpu.clamp(0.0, 100.0));
        }
        if let Some(enc) = sample.encoder_load_pct {
            self.encoder_pct.push(enc.max(0.0));
        }
        let dt = if sample.dt_secs > 0.0 && sample.dt_secs.is_finite() {
            sample.dt_secs
        } else {
            1.0
        };
        self.dropped_rate.push(sample.dropped_delta as f32 / dt);
        self.memory_levels.push(sample.memory.severity() as f32);
    }
    fn memory_level(&self) -> GuardLevel {
        match self.memory_levels.last() {
            Some(v) => GuardLevel::from_severity(v.max(0.0) as u8),
            None => GuardLevel::Normal,
        }
    }
    pub fn assessment(&self) -> Assessment {
        let spike_count = self.spikes.count_above(0.5);
        let spike_ratio = if self.spikes.is_empty() {
            0.0
        } else {
            spike_count as f32 / self.spikes.len() as f32
        };
        let dropped_per_sec = self.dropped_rate.mean().unwrap_or(0.0);
        // Decision inputs are p95s over a *recent* sub-window
        // (30 s / 300 frames), not means (a mean hides the exact
        // stalls the viewer sees as lag) and not the full window
        // (3 minutes of history would delay both reaction and
        // recovery). The Assessment fields below still report the
        // full window for the exported report.
        let recent_spikes = self.spikes.recent(300);
        let recent_spike_ratio = if recent_spikes.is_empty() {
            0.0
        } else {
            recent_spikes.iter().filter(|v| **v > 0.5).count() as f32 / recent_spikes.len() as f32
        };
        let input = PerfInput {
            cpu_pct: self.cpu_pct.percentile_recent(30, 95.0),
            encoder_load_pct: self.encoder_pct.percentile_recent(30, 95.0),
            frame_p95_ms: self.frames_ms.percentile_recent(300, 95.0),
            target_frame_ms: self.target_frame_ms,
            spike_ratio: recent_spike_ratio,
            dropped_per_sec: self.dropped_rate.mean_recent(30).unwrap_or(0.0),
            memory: self.memory_level(),
        };
        Assessment {
            decision: desired_level(&input),
            frame_p50_ms: self.frames_ms.p50(),
            frame_p95_ms: self.frames_ms.p95(),
            frame_p99_ms: self.frames_ms.p99(),
            frame_max_ms: self.frames_ms.max(),
            spike_count,
            spike_ratio,
            cpu_mean_pct: self.cpu_pct.mean(),
            cpu_p95_pct: self.cpu_pct.p95(),
            encoder_mean_pct: self.encoder_pct.mean(),
            encoder_p95_pct: self.encoder_pct.p95(),
            dropped_per_sec,
            memory: self.memory_level(),
            memory_eco_samples: self.memory_levels.count_above(1.5),
            frame_samples: self.frames_ms.len(),
            second_samples: self.dropped_rate.len(),
        }
    }
}

// ---------------------------------------------------------------------
// Live pipeline stage timings (1.0.54)
// ---------------------------------------------------------------------

/// EMA milliseconds per pipeline stage, measured live while the
/// engine runs. `0.0` means "not measured yet" (never faked):
/// compose + encode are recorded by the engine thread, upload
/// (egui texture upload of the preview frame) by the UI thread
/// via [`record_upload_ms`]. Lock-free atomics so recording a
/// sample on the hot path never contends with the UI reading it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageTimings {
    pub compose_ms: f32,
    pub encode_ms: f32,
    pub upload_ms: f32,
}

static COMPOSE_MS_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
static ENCODE_MS_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
static UPLOAD_MS_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

/// One EMA step (alpha 0.15, ~0.5 s to settle at 30 fps). A
/// zero/empty previous value seeds from the first real sample
/// instead of dragging the average up from a fake 0.
fn ema_next(prev: f32, sample_ms: f32) -> f32 {
    if !sample_ms.is_finite() || sample_ms < 0.0 {
        return prev;
    }
    if prev <= 0.0 || !prev.is_finite() {
        sample_ms
    } else {
        prev * 0.85 + sample_ms * 0.15
    }
}

fn record_ema(slot: &std::sync::atomic::AtomicU32, sample_ms: f32) {
    use std::sync::atomic::Ordering::Relaxed;
    if !sample_ms.is_finite() || sample_ms < 0.0 {
        return;
    }
    let mut cur = slot.load(Relaxed);
    loop {
        let next = ema_next(f32::from_bits(cur), sample_ms).to_bits();
        match slot.compare_exchange_weak(cur, next, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

/// Engine thread: scene compose (+ transition/alert) per output frame.
pub fn record_compose_ms(ms: f32) {
    record_ema(&COMPOSE_MS_BITS, ms);
}

/// Engine thread: NV12/YUV conversion + video encode per frame
/// (excludes audio encode and RTMP/record fan-out).
pub fn record_encode_ms(ms: f32) {
    record_ema(&ENCODE_MS_BITS, ms);
}

/// UI thread: preview texture upload per uploaded frame. The UI
/// slice owns the measurement; this is the shared sink so the
/// status bar / Self-Test can show all three stages together.
pub fn record_upload_ms(ms: f32) {
    record_ema(&UPLOAD_MS_BITS, ms);
}

pub fn stage_timings() -> StageTimings {
    use std::sync::atomic::Ordering::Relaxed;
    StageTimings {
        compose_ms: f32::from_bits(COMPOSE_MS_BITS.load(Relaxed)),
        encode_ms: f32::from_bits(ENCODE_MS_BITS.load(Relaxed)),
        upload_ms: f32::from_bits(UPLOAD_MS_BITS.load(Relaxed)),
    }
}

/// Forget all stage samples (e.g. when a new LIVE starts, so the
/// status never shows the previous session's numbers as current).
pub fn reset_stage_timings() {
    use std::sync::atomic::Ordering::Relaxed;
    COMPOSE_MS_BITS.store(0, Relaxed);
    ENCODE_MS_BITS.store(0, Relaxed);
    UPLOAD_MS_BITS.store(0, Relaxed);
}

impl StageTimings {
    /// True once at least the engine stages have real samples.
    pub fn measured(&self) -> bool {
        self.compose_ms > 0.0 || self.encode_ms > 0.0
    }
    /// One-line summary for status bar / diagnostics. Unmeasured
    /// stages say so instead of showing a fake 0.00 ms.
    pub fn summary(&self) -> String {
        let fmt = |v: f32| {
            if v > 0.0 {
                format!("{v:.2} ms")
            } else {
                "not measured yet".to_string()
            }
        };
        format!(
            "compose {}, encode {}, preview upload {} (live EMA)",
            fmt(self.compose_ms),
            fmt(self.encode_ms),
            fmt(self.upload_ms)
        )
    }
}

// ---------------------------------------------------------------------
// Benchmark harness (Self-Test)
// ---------------------------------------------------------------------

/// Portrait LIVE size: the format Ximena actually streams, and the
/// size the hardware encoder must prove itself at. Benchmarking
/// 1080p60 software encode on a Ryzen 3 only restates the known
/// answer and tells her nothing about her real pipeline.
pub const BENCH_WIDTH: u32 = 720;
pub const BENCH_HEIGHT: u32 = 1280;
/// Distinct pre-generated frames cycled through the timed loops,
/// so inter-frame coding / blitting sees real motion while frame
/// generation itself stays outside the timing.
pub const BENCH_FRAMES: usize = 8;

#[derive(Clone, Debug)]
pub struct BenchResult {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub iterations: usize,
    pub ms_per_frame: f32,
    pub fps: f32,
    /// Per-frame budget this stage should stay inside at 30 fps
    /// (stages share the 33.3 ms frame; see `run_benchmarks`).
    pub budget_ms: f32,
    pub bytes_out: usize,
    /// Folded output checksum: proves the work really ran and
    /// stops the optimizer deleting it.
    pub checksum: u64,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchVerdict {
    Pass,
    Warn,
    Fail,
}

impl BenchResult {
    pub fn verdict(&self) -> BenchVerdict {
        if self.ms_per_frame <= self.budget_ms {
            BenchVerdict::Pass
        } else if self.ms_per_frame <= self.budget_ms * 2.0 {
            BenchVerdict::Warn
        } else {
            BenchVerdict::Fail
        }
    }
    pub fn summary(&self) -> String {
        format!(
            "{} {}x{}: {:.2} ms/frame ({:.0} fps) over {} iterations, budget {:.1} ms, {} bytes out - {}",
            self.name,
            self.width,
            self.height,
            self.ms_per_frame,
            self.fps,
            self.iterations,
            self.budget_ms,
            self.bytes_out,
            self.detail
        )
    }
}

fn bench_result(
    name: &'static str,
    iterations: usize,
    elapsed: std::time::Duration,
    budget_ms: f32,
    bytes_out: usize,
    checksum: u64,
    detail: String,
) -> BenchResult {
    let ms = elapsed.as_secs_f64() * 1000.0 / iterations.max(1) as f64;
    BenchResult {
        name,
        width: BENCH_WIDTH,
        height: BENCH_HEIGHT,
        iterations,
        ms_per_frame: ms as f32,
        fps: if ms > 0.0 { (1000.0 / ms) as f32 } else { 0.0 },
        budget_ms,
        bytes_out,
        checksum,
        detail,
    }
}

/// Synthetic moving frame with gradient + block detail (real work
/// for blit/YUV/encoder/JPEG, unlike a solid colour). Generation
/// is deliberately outside every timed loop.
fn synthetic_frame(seed: usize) -> crate::compose::Frame {
    let (w, h) = (BENCH_WIDTH, BENCH_HEIGHT);
    let mut f = crate::compose::Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            f.rgba[i] = (((x * 255 / w) as usize + seed * 23) & 0xff) as u8;
            f.rgba[i + 1] = (((y * 255 / h) as usize + seed * 11) & 0xff) as u8;
            f.rgba[i + 2] = ((x + y) as usize + seed * 37 & 0xff) as u8;
            f.rgba[i + 3] = 255;
        }
    }
    // Moving bright block, like a face/stage element crossing.
    let bx = (seed * 71) % (w as usize - 160);
    let by = 200 + (seed * 53) % 600;
    for y in by..by + 160 {
        for x in bx..bx + 160 {
            let i = (y * w as usize + x) * 4;
            f.rgba[i] = 235;
            f.rgba[i + 1] = 190;
            f.rgba[i + 2] = 120;
        }
    }
    f
}

/// Run the four pipeline-stage benchmarks at 720x1280. All frames,
/// the JPEG payload, the scene and the encoder are created before
/// timing starts; each stage gets untimed warmup iterations so
/// first-touch page faults / encoder keyframe setup do not land
/// in the measurement. Budgets are shares of the 33.3 ms 30 fps
/// frame: compose 12 + YUV 6 leaves the encoder its share, JPEG
/// decode (browser stage screencast) must stay under half a frame.
pub fn run_benchmarks() -> Vec<BenchResult> {
    use std::time::Instant;
    let frames: Vec<crate::compose::Frame> = (0..BENCH_FRAMES).map(synthetic_frame).collect();
    let mut out = Vec::new();

    // --- Compose: full-canvas capture blit + colour bar + text,
    // the shape of a real LIVE scene. ---
    {
        let mut capture = std::collections::HashMap::new();
        capture.insert(1u64, std::sync::Arc::new(frames[0].clone()));
        let mut bg = crate::model::Source::new(1, crate::model::SourceKind::DisplayCapture, 1);
        bg.x = 0.0;
        bg.y = 0.0;
        bg.w = 1.0;
        bg.h = 1.0;
        let mut bar = crate::model::Source::new(2, crate::model::SourceKind::Color, 2);
        bar.x = 0.0;
        bar.y = 0.88;
        bar.w = 1.0;
        bar.h = 0.12;
        let text = crate::model::Source::new(3, crate::model::SourceKind::Text, 3);
        let scene = crate::model::Scene {
            name: "bench".into(),
            sources: vec![bg, bar, text],
        };
        let mut images = crate::compose::ImageCache::new();
        // 1.0.54: bench the engine's real path -- render into a
        // reused scratch frame, not the allocating render_scene
        // (which added a multi-MB alloc+zero the LIVE never pays).
        let mut scratch = crate::compose::Frame::default();
        for _ in 0..3 {
            crate::compose::render_scene_in_into(
                &scene,
                std::slice::from_ref(&scene),
                BENCH_WIDTH,
                BENCH_HEIGHT,
                &capture,
                &mut images,
                6,
                &mut scratch,
            );
            std::hint::black_box(&scratch.rgba);
        }
        let iterations = 30;
        let mut checksum = 0u64;
        let t = Instant::now();
        for _ in 0..iterations {
            crate::compose::render_scene_in_into(
                &scene,
                std::slice::from_ref(&scene),
                BENCH_WIDTH,
                BENCH_HEIGHT,
                &capture,
                &mut images,
                6,
                &mut scratch,
            );
            checksum = checksum.wrapping_add(scratch.rgba[12345] as u64);
            std::hint::black_box(&scratch.rgba);
        }
        out.push(bench_result(
            "Benchmark compose",
            iterations,
            t.elapsed(),
            12.0,
            0,
            checksum,
            "full-canvas capture blit + colour bar + text overlay into reused scratch (engine path), frames pre-generated, 3 warmup excluded".into(),
        ));
    }

    // --- YUV420 conversion (software-encode input path), buffers
    // reused exactly like `encode::Encoders` does. ---
    {
        let (mut y, mut u, mut v) = (Vec::new(), Vec::new(), Vec::new());
        for f in &frames {
            crate::compose::rgba_to_yuv420_into(f, &mut y, &mut u, &mut v);
        }
        let iterations = 60;
        let mut checksum = 0u64;
        let t = Instant::now();
        for i in 0..iterations {
            crate::compose::rgba_to_yuv420_into(&frames[i % BENCH_FRAMES], &mut y, &mut u, &mut v);
            checksum = checksum.wrapping_add(y[999] as u64 + u[111] as u64);
            std::hint::black_box(&y);
        }
        out.push(bench_result(
            "Benchmark YUV420 conversion",
            iterations,
            t.elapsed(),
            6.0,
            y.len() + u.len() + v.len(),
            checksum,
            "RGBA->YUV420 into reused buffers, frames pre-generated, warmup excluded".into(),
        ));
    }

    // --- Software encode (OpenH264): the fallback path and the
    // honest floor when AMF is unavailable. Includes the YUV
    // conversion inside `encode_video`, like the real pipeline. ---
    {
        let iterations = 30;
        match crate::encode::Encoders::new(BENCH_WIDTH, BENCH_HEIGHT, 30, 2500, 128) {
            Ok(mut enc) => {
                for i in 0..3 {
                    let _ = enc.encode_video(&frames[i % BENCH_FRAMES], (i as u64) * 33, i == 0);
                }
                let mut bytes = 0usize;
                let mut checksum = 0u64;
                let mut error = String::new();
                let t = Instant::now();
                for i in 0..iterations {
                    match enc.encode_video(&frames[i % BENCH_FRAMES], 100 + (i as u64) * 33, false)
                    {
                        Ok(v) => {
                            bytes += v.iter().map(|e| e.avcc.len()).sum::<usize>();
                            checksum = checksum.wrapping_add(bytes as u64);
                        }
                        Err(e) => {
                            error = e;
                            break;
                        }
                    }
                }
                let detail = if error.is_empty() {
                    "OpenH264 software 2500 kbps incl. YUV conversion, moving frames pre-generated, encoder init + 3 warmup (incl. keyframe) excluded; hardware AMF replaces this stage when present".into()
                } else {
                    format!("encode failed during benchmark: {error}")
                };
                out.push(bench_result(
                    "Benchmark software encode",
                    iterations,
                    t.elapsed(),
                    1000.0 / 30.0,
                    bytes,
                    checksum,
                    detail,
                ));
            }
            Err(e) => out.push(BenchResult {
                name: "Benchmark software encode",
                width: BENCH_WIDTH,
                height: BENCH_HEIGHT,
                iterations: 0,
                ms_per_frame: f32::INFINITY,
                fps: 0.0,
                budget_ms: 1000.0 / 30.0,
                bytes_out: 0,
                checksum: 0,
                detail: format!("encoder init failed: {e}"),
            }),
        }
    }

    // --- JPEG decode: browser stage screencast frames arrive as
    // JPEG and are decoded on this CPU. Payload encoded once,
    // outside the timing. ---
    {
        let mut jpg = Vec::new();
        let encoded = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 80)
            .encode_image(
                &image::RgbaImage::from_raw(BENCH_WIDTH, BENCH_HEIGHT, frames[0].rgba.clone())
                    .expect("synthetic frame is exactly BENCH_WIDTH x BENCH_HEIGHT"),
            )
            .is_ok();
        if encoded && !jpg.is_empty() {
            for _ in 0..3 {
                if let Ok(img) = image::load_from_memory(&jpg) {
                    std::hint::black_box(img.to_rgba8());
                }
            }
            let iterations = 30;
            let mut checksum = 0u64;
            let t = Instant::now();
            for _ in 0..iterations {
                match image::load_from_memory(&jpg) {
                    Ok(img) => {
                        let rgba = img.to_rgba8();
                        checksum = checksum.wrapping_add(rgba.as_raw()[54321] as u64);
                        std::hint::black_box(&rgba);
                    }
                    Err(_) => break,
                }
            }
            out.push(bench_result(
                "Benchmark JPEG decode",
                iterations,
                t.elapsed(),
                1000.0 / 60.0,
                jpg.len(),
                checksum,
                "720x1280 JPEG q80 decode to RGBA (browser stage screencast path), synthetic detailed frame (harder than a typical stage frame), payload pre-encoded, 3 warmup excluded".into(),
            ));
        } else {
            out.push(BenchResult {
                name: "Benchmark JPEG decode",
                width: BENCH_WIDTH,
                height: BENCH_HEIGHT,
                iterations: 0,
                ms_per_frame: f32::INFINITY,
                fps: 0.0,
                budget_ms: 1000.0 / 60.0,
                bytes_out: 0,
                checksum: 0,
                detail: "could not create the synthetic JPEG payload".into(),
            });
        }
    }

    // --- Preview publish (1.0.54): the engine hands its composed
    // frame to the UI as an Arc swap, so the LIVE preview costs
    // no second compose and no frame clone. This bench proves
    // the publish itself is ~free next to the old clone path
    // (a 720x1280 clone is ~0.15 ms on the build server and
    // several times that on the Ryzen 3). ---
    {
        let shared: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<crate::compose::Frame>>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let frame = std::sync::Arc::new(frames[0].clone());
        let iterations = 3000;
        let mut checksum = 0u64;
        let t = Instant::now();
        for i in 0..iterations {
            let mut slot = shared.lock().unwrap();
            *slot = Some(frame.clone());
            checksum = checksum.wrapping_add(i as u64 & 1);
            std::hint::black_box(&*slot);
        }
        out.push(bench_result(
            "Benchmark preview publish (Arc)",
            iterations,
            t.elapsed(),
            1.0,
            0,
            checksum,
            "engine -> UI latest-frame Arc swap under a mutex; no compose, no frame clone (UI downscales/uploads from the shared frame)".into(),
        ));
    }

    out
}

/// Estimated CPU cost of one output frame on the software path
/// (compose + YUV is already inside software encode, so it is not
/// double-counted: compose + encode). `None` when a stage failed.
pub fn software_frame_cost_ms(results: &[BenchResult]) -> Option<f32> {
    let get = |name: &str| {
        results
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.ms_per_frame)
            .filter(|v| v.is_finite())
    };
    Some(get("Benchmark compose")? + get("Benchmark software encode")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> PerfInput {
        PerfInput::default()
    }

    #[test]
    fn stat_ring_wraps_and_percentiles_are_nearest_rank() {
        let mut r = StatRing::new(5);
        assert!(r.is_empty());
        assert_eq!(r.mean(), None);
        assert_eq!(r.p95(), None);
        for v in [10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0] {
            r.push(v);
        }
        // Oldest two overwritten; window is 30..=70 oldest-first.
        assert_eq!(r.len(), 5);
        assert_eq!(
            r.iter().collect::<Vec<_>>(),
            vec![30.0, 40.0, 50.0, 60.0, 70.0]
        );
        assert_eq!(r.last(), Some(70.0));
        assert_eq!(r.mean(), Some(50.0));
        assert_eq!(r.min(), Some(30.0));
        assert_eq!(r.max(), Some(70.0));
        assert_eq!(r.p50(), Some(50.0));
        assert_eq!(r.p95(), Some(70.0));
        assert_eq!(r.count_above(50.0), 2);
        assert!((r.ratio_above(50.0) - 0.4).abs() < 0.001);
        // NaN/inf never enter the window.
        r.push(f32::NAN);
        r.push(f32::INFINITY);
        assert_eq!(r.len(), 5);
        assert_eq!(r.max(), Some(70.0));
        r.clear();
        assert!(r.is_empty());
        assert_eq!(r.last(), None);
    }

    #[test]
    fn spike_needs_relative_and_absolute_margin() {
        let target = 1000.0 / 30.0;
        assert!(!is_spike(33.0, target));
        assert!(!is_spike(45.0, target), "jitter is not a spike");
        assert!(is_spike(80.0, target));
        // 60 fps target: 20 ms is over budget but not a stall.
        assert!(!is_spike(20.0, 1000.0 / 60.0));
        assert!(is_spike(50.0, 1000.0 / 60.0));
        assert!(!is_spike(f32::NAN, target));
    }

    #[test]
    fn healthy_and_unmeasured_inputs_stay_level_0() {
        let d = desired_level(&input());
        assert_eq!(d.level, 0);
        assert_eq!(d.bottleneck, Bottleneck::None);
        assert!(d.reasons.is_empty());
        let healthy = PerfInput {
            cpu_pct: Some(40.0),
            encoder_load_pct: Some(55.0),
            frame_p95_ms: Some(30.0),
            spike_ratio: 0.02,
            dropped_per_sec: 0.1,
            ..input()
        };
        assert_eq!(desired_level(&healthy).level, 0);
    }

    #[test]
    fn each_signal_votes_and_names_its_bottleneck() {
        let cpu = PerfInput {
            cpu_pct: Some(75.0),
            ..input()
        };
        let d = desired_level(&cpu);
        assert_eq!((d.level, d.bottleneck), (1, Bottleneck::Cpu));
        assert!(d.reasons.contains(Reasons::CPU_HIGH));

        let enc = PerfInput {
            encoder_load_pct: Some(120.0),
            ..input()
        };
        let d = desired_level(&enc);
        assert_eq!((d.level, d.bottleneck), (2, Bottleneck::Encoder));
        assert!(d.reasons.contains(Reasons::ENCODER_OVER));

        let frame = PerfInput {
            frame_p95_ms: Some(55.0),
            ..input()
        };
        let d = desired_level(&frame);
        assert_eq!((d.level, d.bottleneck), (2, Bottleneck::FrameTime));

        let mem = PerfInput {
            memory: GuardLevel::Reduced,
            ..input()
        };
        let d = desired_level(&mem);
        assert_eq!((d.level, d.bottleneck), (1, Bottleneck::Memory));
        assert!(d.reasons.labels().contains(&"RAM pressure"));
    }

    #[test]
    fn memory_alone_never_degrades_live_quality() {
        // Eco RAM + mild CPU: preview/stage/effects shed (level 2),
        // LIVE preset untouched.
        let d = desired_level(&PerfInput {
            memory: GuardLevel::Eco,
            cpu_pct: Some(70.0),
            ..input()
        });
        assert_eq!(d.level, 2);
        assert_eq!(plan_for_level(d.level).live_preset_steps_down, 0);
        // But Eco plus a genuinely over-budget encoder is critical.
        let d = desired_level(&PerfInput {
            memory: GuardLevel::Eco,
            encoder_load_pct: Some(150.0),
            ..input()
        });
        assert_eq!(d.level, 3);
    }

    #[test]
    fn two_strong_signals_corroborate_to_level_3() {
        // Neither signal alone is level 3; together on 4 threads
        // they do not recover without shedding.
        let d = desired_level(&PerfInput {
            cpu_pct: Some(85.0),
            encoder_load_pct: Some(115.0),
            ..input()
        });
        assert_eq!(d.level, 3);
        assert_eq!(
            d.bottleneck,
            Bottleneck::Encoder,
            "ties name the actionable cause"
        );
        // One strong + one mild stays at 2.
        let d = desired_level(&PerfInput {
            cpu_pct: Some(85.0),
            encoder_load_pct: Some(95.0),
            ..input()
        });
        assert_eq!(d.level, 2);
    }

    #[test]
    fn plan_degrades_preview_stage_effects_before_live() {
        let plans: Vec<AdaptivePlan> = (0..=3).map(plan_for_level).collect();
        for pair in plans.windows(2) {
            assert!(pair[1].preview_scale <= pair[0].preview_scale);
            assert!(pair[1].preview_fps_cap <= pair[0].preview_fps_cap);
            assert!(pair[1].stage_fps_cap <= pair[0].stage_fps_cap);
        }
        // LIVE quality is untouched until the last level.
        assert!(plans[..3].iter().all(|p| p.live_preset_steps_down == 0));
        assert_eq!(plans[3].live_preset_steps_down, 1);
        assert_eq!(plans[0].effects, EffectsMode::Full);
        assert_eq!(plans[2].effects, EffectsMode::Reduced);
        assert_eq!(plans[3].effects, EffectsMode::Off);
        assert!(plans[3].summary().contains("level 3"));
        // Out-of-range levels clamp to the strongest plan.
        assert_eq!(plan_for_level(9).level, 3);
    }

    #[test]
    fn controller_hysteresis_no_flap_slow_recovery() {
        let mut c = AdaptiveController::new();
        // A single bad second does nothing.
        assert_eq!(c.update(1).level, 0);
        assert_eq!(c.update(0).level, 0);
        // Sustained pressure steps up one level at a time.
        for _ in 0..WORSEN_SAMPLES {
            c.update(2);
        }
        assert_eq!(c.level(), 1);
        for _ in 0..WORSEN_SAMPLES {
            c.update(2);
        }
        assert_eq!(c.level(), 2);
        // Hovering desired 1/2 never flaps the applied level.
        for _ in 0..30 {
            assert_eq!(c.update(1).level, 2);
            assert_eq!(c.update(2).level, 2);
        }
        // Recovery needs the full calm streak, one step at a time.
        for _ in 0..RECOVER_SAMPLES - 1 {
            assert_eq!(c.update(0).level, 2);
        }
        assert_eq!(c.update(0).level, 1);
        for _ in 0..RECOVER_SAMPLES {
            c.update(0);
        }
        assert_eq!(c.level(), 0);
    }

    #[test]
    fn controller_jumps_to_critical_but_recovers_stepwise() {
        let mut c = AdaptiveController::new();
        assert_eq!(c.update(3).level, 3, "critical applies at once");
        assert_eq!(c.plan().live_preset_steps_down, 1);
        for _ in 0..RECOVER_SAMPLES {
            c.update(0);
        }
        assert_eq!(c.level(), 2, "recovery still steps down gradually");
    }

    #[test]
    fn monitor_detects_spikes_overload_and_memory_pressure() {
        let mut m = PerfMonitor::default();
        // Healthy minute: 30 fps frames, light load.
        for _ in 0..300 {
            assert!(!m.push_frame_ms(30.0));
        }
        for _ in 0..10 {
            m.push_second(SecondSample {
                cpu_pct: Some(45.0),
                encoder_load_pct: Some(60.0),
                ..Default::default()
            });
        }
        let a = m.assessment();
        assert_eq!(a.decision.level, 0);
        assert_eq!(a.spike_count, 0);
        assert!(!a.overloaded());

        // Overload: every frame stalls, encoder over budget,
        // drops accumulate, RAM critical.
        m.reset();
        for _ in 0..300 {
            m.push_frame_ms(90.0);
        }
        for _ in 0..10 {
            m.push_second(SecondSample {
                cpu_pct: Some(90.0),
                encoder_load_pct: Some(130.0),
                memory: GuardLevel::Eco,
                dropped_delta: 3,
                dt_secs: 1.0,
            });
        }
        let a = m.assessment();
        assert_eq!(a.spike_count, 300);
        assert!((a.spike_ratio - 1.0).abs() < 0.001);
        assert_eq!(a.frame_p95_ms, Some(90.0));
        assert_eq!(a.memory, GuardLevel::Eco);
        assert_eq!(a.memory_eco_samples, 10);
        assert!((a.dropped_per_sec - 3.0).abs() < 0.001);
        assert_eq!(a.decision.level, 3);
        assert!(a.overloaded());
        let s = a.summary();
        assert!(s.contains("desired_level=3"), "{s}");
        assert!(s.contains("RAM critical"), "{s}");
    }

    #[test]
    fn monitor_decision_uses_recent_window_so_recovery_is_seen() {
        let mut m = PerfMonitor::default();
        // Long overload fills most of the 3-minute window...
        for _ in 0..150 {
            m.push_second(SecondSample {
                cpu_pct: Some(95.0),
                encoder_load_pct: Some(130.0),
                dropped_delta: 3,
                ..Default::default()
            });
        }
        assert_eq!(m.assessment().decision.level, 3);
        // ...then 30 calm seconds: the full-window p95 is still
        // ugly (and still reported), but the decision must already
        // see the recovery instead of holding level 3 for minutes.
        for _ in 0..30 {
            m.push_second(SecondSample {
                cpu_pct: Some(40.0),
                encoder_load_pct: Some(55.0),
                ..Default::default()
            });
        }
        let a = m.assessment();
        assert_eq!(a.decision.level, 0, "{}", a.summary());
        assert!(a.cpu_p95_pct.unwrap() > 90.0, "full window still reported");
    }

    #[test]
    fn monitor_unmeasured_values_are_dash_not_zero() {
        let m = PerfMonitor::default();
        let a = m.assessment();
        assert_eq!(a.decision.level, 0);
        assert_eq!(a.cpu_mean_pct, None);
        assert!(a.summary().contains("cpu mean=-"), "{}", a.summary());
    }

    #[test]
    fn stage_timing_ema_seeds_and_smooths() {
        // First real sample seeds (no drag from a fake 0).
        assert_eq!(ema_next(0.0, 10.0), 10.0);
        // Then alpha 0.15 smoothing toward new samples.
        let v = ema_next(10.0, 20.0);
        assert!((v - 11.5).abs() < 0.001, "{v}");
        // Junk samples never poison the EMA.
        assert_eq!(ema_next(10.0, f32::NAN), 10.0);
        assert_eq!(ema_next(10.0, -5.0), 10.0);
        // Unmeasured summary is honest, not 0.00 ms.
        let s = StageTimings::default().summary();
        assert!(s.contains("not measured yet"), "{s}");
        assert!(!StageTimings::default().measured());
        let t = StageTimings {
            compose_ms: 3.0,
            encode_ms: 5.0,
            upload_ms: 0.0,
        };
        assert!(t.measured());
        assert!(t.summary().contains("compose 3.00 ms"), "{}", t.summary());
    }

    #[test]
    fn bench_verdict_bands() {
        let mk = |ms: f32| BenchResult {
            name: "x",
            width: BENCH_WIDTH,
            height: BENCH_HEIGHT,
            iterations: 10,
            ms_per_frame: ms,
            fps: 1000.0 / ms,
            budget_ms: 10.0,
            bytes_out: 0,
            checksum: 0,
            detail: String::new(),
        };
        assert_eq!(mk(9.0).verdict(), BenchVerdict::Pass);
        assert_eq!(mk(15.0).verdict(), BenchVerdict::Warn);
        assert_eq!(mk(25.0).verdict(), BenchVerdict::Fail);
        assert_eq!(mk(f32::INFINITY).verdict(), BenchVerdict::Fail);
        assert!(mk(9.0).summary().contains("720x1280"));
    }

    #[test]
    fn software_frame_cost_does_not_double_count_yuv() {
        let mk = |name: &'static str, ms: f32| BenchResult {
            name,
            width: BENCH_WIDTH,
            height: BENCH_HEIGHT,
            iterations: 10,
            ms_per_frame: ms,
            fps: 0.0,
            budget_ms: 10.0,
            bytes_out: 0,
            checksum: 0,
            detail: String::new(),
        };
        let results = vec![
            mk("Benchmark compose", 5.0),
            mk("Benchmark YUV420 conversion", 3.0),
            mk("Benchmark software encode", 20.0),
        ];
        // YUV is already inside encode_video: 5 + 20, not 5 + 3 + 20.
        assert_eq!(software_frame_cost_ms(&results), Some(25.0));
        assert_eq!(software_frame_cost_ms(&results[..2]), None);
    }

    /// Real harness smoke test: every stage produces a finite,
    /// positive measurement at portrait size. Ignored by default
    /// because it burns seconds of CPU; run explicitly with
    /// `cargo test bench_harness -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_harness_runs_all_stages() {
        let results = run_benchmarks();
        assert_eq!(results.len(), 4);
        for r in &results {
            println!("{}", r.summary());
            assert!(
                r.ms_per_frame.is_finite() && r.ms_per_frame > 0.0,
                "{}",
                r.summary()
            );
            assert!(r.iterations >= 30);
        }
        let cost = software_frame_cost_ms(&results).expect("compose+encode measured");
        println!("software frame cost {cost:.2} ms vs 33.3 ms budget");
        assert!(cost > 0.0);
    }
}
