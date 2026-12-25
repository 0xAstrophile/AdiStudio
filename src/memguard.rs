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
}

impl MemSnapshot {
    pub fn available_ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            return 1.0;
        }
        self.available_bytes as f32 / self.total_bytes as f32
    }
    pub fn level(&self) -> GuardLevel {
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

impl GuardLevel {
    /// Preview render scale relative to full canvas.
    pub fn preview_scale(self) -> f32 {
        match self {
            GuardLevel::Normal => 1.0,
            GuardLevel::Reduced => 0.66,
            GuardLevel::Eco => 0.4,
        }
    }
    /// Preview refresh cap (fps). Output fps is unaffected.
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
    }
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
    fn meminfo_parse() {
        let (t, a) = parse_meminfo("MemTotal:       16384000 kB\nMemAvailable:    8192000 kB\n");
        assert_eq!(t, 16384000 * 1024);
        assert_eq!(a, 8192000 * 1024);
    }
    #[test]
    fn live_snapshot_sane() {
        let s = snapshot();
        if s.total_bytes > 0 {
            assert!(s.available_bytes <= s.total_bytes);
        }
    }
}
