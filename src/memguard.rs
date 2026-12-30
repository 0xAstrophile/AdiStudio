//! Memory Guard: watch system RAM and this process's RSS, and lower
//! preview detail before a low-spec laptop starts swapping. Output
//! (record/stream) is never degraded by the guard; only the preview
//! the user looks at, exactly like the reference behaviour class.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardLevel {
    Normal,
    Reduced,
    Eco,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemSnapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub process_rss_bytes: u64,
    /// AdiStudio CPU as % of total machine capacity (Task Manager
    /// style), measured between snapshots. 0 until second snapshot.
    pub cpu_percent: f32,
}

impl MemSnapshot {
    pub fn available_ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            return 1.0;
        }
        self.available_bytes as f32 / self.total_bytes as f32
    }
    pub fn available_mb(&self) -> f64 {
        self.available_bytes as f64 / (1024.0 * 1024.0)
    }
    pub fn total_mb(&self) -> f64 {
        self.total_bytes as f64 / (1024.0 * 1024.0)
    }
    pub fn process_rss_mb(&self) -> f64 {
        self.process_rss_bytes as f64 / (1024.0 * 1024.0)
    }
    /// True when the platform actually reported system RAM. An
    /// unread snapshot (total = 0) is "unknown", never "critical":
    /// degrading the preview because a probe failed would punish
    /// the user for our measurement gap.
    pub fn ram_known(&self) -> bool {
        self.total_bytes > 0
    }
    pub fn level(&self) -> GuardLevel {
        if !self.ram_known() {
            // Only the process-size criteria can still apply.
            return level_for(u64::MAX, 1.0, self.process_rss_bytes);
        }
        level_for(
            self.available_bytes,
            self.available_ratio(),
            self.process_rss_bytes,
        )
    }
}

/// Pure policy, unit-tested: Eco when the machine is nearly out of RAM
/// or this process alone is huge; Reduced under pressure; else Normal.
pub fn level_for(available_bytes: u64, available_ratio: f32, process_rss_bytes: u64) -> GuardLevel {
    const MB: u64 = 1024 * 1024;
    if available_bytes < 512 * MB || available_ratio < 0.08 || process_rss_bytes > 1536 * MB {
        GuardLevel::Eco
    } else if available_bytes < 1536 * MB || available_ratio < 0.20 || process_rss_bytes > 900 * MB
    {
        GuardLevel::Reduced
    } else {
        GuardLevel::Normal
    }
}

/// Consecutive better snapshots required before the guard relaxes.
/// The UI snapshots roughly every 2 s, so recovery takes ~6 s of
/// sustained headroom. Worsening is always immediate (protect first);
/// only recovery is debounced, so a machine hovering on a threshold
/// cannot flap the preview scale/fps every snapshot.
pub const RECOVERY_SNAPSHOTS: u32 = 3;

/// Stateful guard with hysteresis, for the UI to hold across frames:
///
/// ```ignore
/// // once, in app state:
/// guard: memguard::GuardState::new(),
/// // on each memory snapshot (and only when the guard is enabled):
/// let level = self.guard.update(&self.mem_snapshot);
/// let scale = level.preview_scale();      // 1.0 / 0.66 / 0.4
/// let fps_cap = level.preview_fps_cap();  // 60 / 10 / 0 (= paused)
/// ```
///
/// Output (record/stream) must never use these values; they only
/// degrade the preview the user looks at.
#[derive(Clone, Copy, Debug)]
pub struct GuardState {
    level: GuardLevel,
    better_streak: u32,
}

impl Default for GuardState {
    fn default() -> Self {
        Self::new()
    }
}

impl GuardState {
    pub fn new() -> Self {
        Self {
            level: GuardLevel::Normal,
            better_streak: 0,
        }
    }
    pub fn level(&self) -> GuardLevel {
        self.level
    }
    pub fn preview_scale(&self) -> f32 {
        self.level.preview_scale()
    }
    pub fn preview_fps_cap(&self) -> u32 {
        self.level.preview_fps_cap()
    }
    /// Feed one snapshot; returns the (possibly unchanged) level.
    pub fn update(&mut self, snapshot: &MemSnapshot) -> GuardLevel {
        self.update_level(snapshot.level())
    }
    /// Hysteresis core, split out so it is unit-testable without
    /// fabricating memory numbers.
    pub fn update_level(&mut self, raw: GuardLevel) -> GuardLevel {
        if raw.severity() >= self.level.severity() {
            // Same or worse: apply at once, cancel any recovery.
            self.level = raw;
            self.better_streak = 0;
        } else {
            self.better_streak += 1;
            if self.better_streak >= RECOVERY_SNAPSHOTS {
                self.level = raw;
                self.better_streak = 0;
            }
        }
        self.level
    }
}

impl GuardLevel {
    /// Inverse of `severity`, for monitors that store the level
    /// numerically (see `perf::PerfMonitor`). Out-of-range values
    /// clamp to Eco: an unknown severity must not read as Normal.
    pub fn from_severity(severity: u8) -> GuardLevel {
        match severity {
            0 => GuardLevel::Normal,
            1 => GuardLevel::Reduced,
            _ => GuardLevel::Eco,
        }
    }
    /// Ordering for hysteresis: higher = more degraded.
    pub fn severity(self) -> u8 {
        match self {
            GuardLevel::Normal => 0,
            GuardLevel::Reduced => 1,
            GuardLevel::Eco => 2,
        }
    }
    /// Preview render scale relative to full canvas.
    pub fn preview_scale(self) -> f32 {
        match self {
            GuardLevel::Normal => 1.0,
            GuardLevel::Reduced => 0.66,
            GuardLevel::Eco => 0.4,
        }
    }
    /// Preview refresh cap (fps). Output fps is unaffected.
    /// `0` at Eco means "preview paused" — callers must treat it as
    /// skip-the-preview, never as a divisor or a frame duration.
    pub fn preview_fps_cap(self) -> u32 {
        match self {
            GuardLevel::Normal => 60,
            GuardLevel::Reduced => 10,
            GuardLevel::Eco => 0, // preview paused, output keeps running
        }
    }
    /// Budget for decoded-image / browser preview caches.
    pub fn cache_budget_mb(self) -> u32 {
        match self {
            GuardLevel::Normal => 256,
            GuardLevel::Reduced => 96,
            GuardLevel::Eco => 32,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            GuardLevel::Normal => "Normal",
            GuardLevel::Reduced => "Reduced preview",
            GuardLevel::Eco => "Eco preview",
        }
    }
    pub fn label_id(self) -> &'static str {
        match self {
            GuardLevel::Normal => "Normal",
            GuardLevel::Reduced => "Pratinjau dikurangi",
            GuardLevel::Eco => "Pratinjau hemat",
        }
    }
    pub fn label_for(self, language_id: bool) -> &'static str {
        if language_id {
            self.label_id()
        } else {
            self.label()
        }
    }
}

pub fn parse_meminfo(text: &str) -> (u64, u64) {
    let mut total = 0u64;
    let mut avail = 0u64;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("MemTotal:") {
            total = parse_kb(v);
        } else if let Some(v) = line.strip_prefix("MemAvailable:") {
            avail = parse_kb(v);
        }
    }
    (total, avail)
}
fn parse_kb(v: &str) -> u64 {
    v.split_whitespace()
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

pub fn snapshot() -> MemSnapshot {
    #[cfg(target_os = "linux")]
    {
        let (total, avail) = std::fs::read_to_string("/proc/meminfo")
            .map(|t| parse_meminfo(&t))
            .unwrap_or((0, 0));
        let rss = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find(|l| l.starts_with("VmRSS:"))
                    .map(|l| parse_kb(l.trim_start_matches("VmRSS:")))
            })
            .unwrap_or(0);
        MemSnapshot {
            total_bytes: total,
            available_bytes: avail,
            process_rss_bytes: rss,
            cpu_percent: cpu_percent(),
        }
    }
    #[cfg(windows)]
    {
        windows_snapshot()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        MemSnapshot::default()
    }
}

#[cfg(windows)]
fn windows_snapshot() -> MemSnapshot {
    // GlobalMemoryStatusEx via the windows crate; process RSS via
    // GetProcessMemoryInfo (already-linked psapi through windows crate
    // feature Win32_System_ProcessStatus, added in Cargo.toml).
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let (total, avail) = unsafe {
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            (status.ullTotalPhys, status.ullAvailPhys)
        } else {
            (0, 0)
        }
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let rss = unsafe {
        if GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .is_ok()
        {
            counters.WorkingSetSize as u64
        } else {
            0
        }
    };
    MemSnapshot {
        total_bytes: total,
        available_bytes: avail,
        process_rss_bytes: rss,
        cpu_percent: cpu_percent(),
    }
}

/// Process CPU time in milliseconds (user+kernel), platform source.
fn process_cpu_ms() -> u64 {
    #[cfg(target_os = "linux")]
    {
        // /proc/self/stat fields 14/15 (utime/stime, clock ticks).
        if let Ok(stat) = std::fs::read_to_string("/proc/self/stat") {
            if let Some(rest) = stat.rsplit(") ").next() {
                let f: Vec<&str> = rest.split_whitespace().collect();
                // rest starts at field 3, so utime=idx 11, stime=12.
                if f.len() > 12 {
                    let ticks: u64 = f[11].parse().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
                    return ticks * 10; // USER_HZ=100 on Linux x86_64
                }
            }
        }
        0
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let ok = unsafe {
            GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_ok()
        };
        if ok {
            let to_ms = |t: FILETIME| {
                (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) / 10_000
            };
            return to_ms(k) + to_ms(u);
        }
        0
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        0
    }
}

/// CPU % of total capacity between snapshot() calls (Task Manager
/// semantics: 100% = every core busy).
fn cpu_percent() -> f32 {
    use std::sync::Mutex;
    static LAST: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    let now = std::time::Instant::now();
    let cpu = process_cpu_ms();
    let mut last = LAST.lock().unwrap();
    let pct = match *last {
        Some((t, prev)) if cpu >= prev => {
            let wall = now.duration_since(t).as_millis() as f64;
            let cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1) as f64;
            if wall > 50.0 {
                ((cpu - prev) as f64 / wall / cores * 100.0) as f32
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    *last = Some((now, cpu));
    pct.clamp(0.0, 100.0)
}

pub fn describe(s: &MemSnapshot) -> String {
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    format!(
        "RAM {:.0}/{:.0} MB free, AdiStudio {:.0} MB, guard {}",
        mb(s.available_bytes),
        mb(s.total_bytes),
        mb(s.process_rss_bytes),
        s.level().label()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const MB: u64 = 1024 * 1024;
    #[test]
    fn policy_levels() {
        assert_eq!(level_for(4096 * MB, 0.5, 200 * MB), GuardLevel::Normal);
        assert_eq!(level_for(1024 * MB, 0.15, 200 * MB), GuardLevel::Reduced);
        assert_eq!(level_for(256 * MB, 0.03, 200 * MB), GuardLevel::Eco);
        assert_eq!(level_for(8192 * MB, 0.9, 2000 * MB), GuardLevel::Eco);
        assert!(GuardLevel::Eco.preview_scale() < GuardLevel::Reduced.preview_scale());
        assert!(GuardLevel::Eco.preview_fps_cap() < GuardLevel::Normal.preview_fps_cap());
    }
    #[test]
    fn hysteresis_worsens_immediately_recovers_slowly() {
        let mut g = GuardState::new();
        assert_eq!(g.level(), GuardLevel::Normal);
        // Worsening applies on the very first bad snapshot.
        assert_eq!(g.update_level(GuardLevel::Eco), GuardLevel::Eco);
        assert_eq!(g.preview_fps_cap(), 0);
        // One or two good snapshots are not enough to relax.
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Eco);
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Eco);
        // Third consecutive good snapshot recovers.
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Normal);
        assert_eq!(g.preview_scale(), 1.0);
    }
    #[test]
    fn hysteresis_no_oscillation_on_threshold() {
        let mut g = GuardState::new();
        assert_eq!(g.update_level(GuardLevel::Reduced), GuardLevel::Reduced);
        // Hovering on the threshold: raw level flaps every snapshot.
        // The applied level must stay Reduced the whole time.
        for _ in 0..20 {
            assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Reduced);
            assert_eq!(g.update_level(GuardLevel::Reduced), GuardLevel::Reduced);
        }
        // A bad snapshot mid-recovery resets the streak.
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Reduced);
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Reduced);
        assert_eq!(g.update_level(GuardLevel::Eco), GuardLevel::Eco);
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Eco);
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Eco);
        assert_eq!(g.update_level(GuardLevel::Normal), GuardLevel::Normal);
        // Partial recovery (Eco -> Reduced) uses the same streak.
        assert_eq!(g.update_level(GuardLevel::Eco), GuardLevel::Eco);
        for _ in 0..RECOVERY_SNAPSHOTS - 1 {
            assert_eq!(g.update_level(GuardLevel::Reduced), GuardLevel::Eco);
        }
        assert_eq!(g.update_level(GuardLevel::Reduced), GuardLevel::Reduced);
    }
    #[test]
    fn guard_state_from_snapshots_and_labels() {
        let mut g = GuardState::default();
        let tight = MemSnapshot {
            total_bytes: 4096 * MB,
            available_bytes: 256 * MB,
            process_rss_bytes: 200 * MB,
            cpu_percent: 0.0,
        };
        assert_eq!(g.update(&tight), GuardLevel::Eco);
        assert!(g.preview_scale() < GuardLevel::Reduced.preview_scale());
        assert_eq!(GuardLevel::Eco.label_for(true), "Pratinjau hemat");
        assert_eq!(GuardLevel::Eco.label_for(false), "Eco preview");
        assert!(GuardLevel::Eco.severity() > GuardLevel::Reduced.severity());
        assert!(GuardLevel::Reduced.severity() > GuardLevel::Normal.severity());
    }
    #[test]
    fn meminfo_parse() {
        let (t, a) = parse_meminfo("MemTotal:       16384000 kB\nMemAvailable:    8192000 kB\n");
        assert_eq!(t, 16384000 * 1024);
        assert_eq!(a, 8192000 * 1024);
    }
    #[test]
    fn unknown_ram_is_not_critical_but_huge_process_still_is() {
        // Probe failure (total = 0) must not read as Eco.
        let unknown = MemSnapshot::default();
        assert!(!unknown.ram_known());
        assert_eq!(unknown.level(), GuardLevel::Normal);
        // A genuinely huge process still trips the guard even when
        // system RAM could not be read.
        let huge = MemSnapshot {
            process_rss_bytes: 2000 * MB,
            ..Default::default()
        };
        assert_eq!(huge.level(), GuardLevel::Eco);
        assert_eq!(GuardLevel::from_severity(0), GuardLevel::Normal);
        assert_eq!(GuardLevel::from_severity(1), GuardLevel::Reduced);
        assert_eq!(GuardLevel::from_severity(2), GuardLevel::Eco);
        assert_eq!(GuardLevel::from_severity(9), GuardLevel::Eco);
        for level in [GuardLevel::Normal, GuardLevel::Reduced, GuardLevel::Eco] {
            assert_eq!(GuardLevel::from_severity(level.severity()), level);
        }
    }
    #[test]
    fn live_snapshot_sane() {
        let s = snapshot();
        if s.total_bytes > 0 {
            assert!(s.available_bytes <= s.total_bytes);
        }
    }
}
