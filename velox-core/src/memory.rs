use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub browser_rss_bytes: u64,
    pub browser_rss_mb: f64,
    /// Attributed WebKit RSS. The original IPC field name is kept for compatibility.
    pub webkit_children_rss_bytes: u64,
    pub webkit_children_rss_mb: f64,
    pub total_rss_mb: f64,
    /// Combined physical footprint of Velox and its attributed WebKit helpers.
    #[serde(default)]
    pub total_footprint_bytes: u64,
    pub active_webviews: usize,
    pub hibernated_tabs: usize,
    pub total_tabs: usize,
}

#[derive(Default)]
pub struct ProcessMemory {
    rss: u64,
    pub footprint: u64,
}

/// libproc can sample processes belonging to the current user without a task port.
#[cfg(target_os = "macos")]
fn process_memory(pid: i32) -> Option<ProcessMemory> {
    #[repr(C)]
    #[derive(Default)]
    struct RusageInfoV0 {
        uuid: [u8; 16],
        user_time: u64,
        system_time: u64,
        package_idle_wakeups: u64,
        interrupt_wakeups: u64,
        pageins: u64,
        wired_size: u64,
        resident_size: u64,
        physical_footprint: u64,
        process_start_time: u64,
        process_exit_time: u64,
    }

    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, info: *mut RusageInfoV0) -> i32;
    }

    const RUSAGE_INFO_V0: i32 = 0;
    let mut info = RusageInfoV0::default();
    let result = unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V0, &mut info) };
    (result == 0).then_some(ProcessMemory {
        rss: info.resident_size,
        footprint: info.physical_footprint,
    })
}

#[cfg(not(target_os = "macos"))]
fn process_memory(_pid: i32) -> Option<ProcessMemory> {
    None
}

#[derive(Default)]
pub struct MemorySample {
    browser: ProcessMemory,
    pub webkit: HashMap<i32, ProcessMemory>,
    pub pressure: u32,
}

impl MemorySample {
    pub fn collect(pids: HashSet<i32>) -> Self {
        let own_pid = std::process::id() as i32;
        Self {
            browser: process_memory(own_pid).unwrap_or_default(),
            webkit: pids
                .into_iter()
                .filter(|&pid| pid > 0 && pid != own_pid)
                .filter_map(|pid| process_memory(pid).map(|memory| (pid, memory)))
                .collect(),
            pressure: memory_pressure_level(),
        }
    }

    pub fn footprint_bytes(&self) -> u64 {
        self.browser.footprint + self.webkit.values().map(|p| p.footprint).sum::<u64>()
    }

    pub fn stats(&self, active_webviews: usize, total_tabs: usize) -> MemoryStats {
        fn mib(bytes: u64) -> f64 {
            (bytes as f64 * 10.0 / (1024.0 * 1024.0)).round() / 10.0
        }

        let webkit_rss = self.webkit.values().map(|p| p.rss).sum::<u64>();
        MemoryStats {
            browser_rss_bytes: self.browser.rss,
            browser_rss_mb: mib(self.browser.rss),
            webkit_children_rss_bytes: webkit_rss,
            webkit_children_rss_mb: mib(webkit_rss),
            total_rss_mb: mib(self.browser.rss + webkit_rss),
            total_footprint_bytes: self.footprint_bytes(),
            active_webviews,
            hibernated_tabs: total_tabs.saturating_sub(active_webviews),
            total_tabs,
        }
    }
}

#[cfg(target_os = "macos")]
fn memory_pressure_level() -> u32 {
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const std::os::raw::c_char,
            oldp: *mut std::ffi::c_void,
            oldlenp: *mut usize,
            newp: *mut std::ffi::c_void,
            newlen: usize,
        ) -> i32;
    }

    let mut level: u32 = 0;
    let mut len = std::mem::size_of::<u32>();
    let result = unsafe {
        sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&mut level as *mut u32).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if result == 0 { level } else { 0 }
}

#[cfg(not(target_os = "macos"))]
fn memory_pressure_level() -> u32 {
    0
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn reports_nonzero_footprint_for_current_process() {
        let memory = MemorySample::collect(HashSet::new());
        assert!(memory.footprint_bytes() > 0);
        assert!(memory.stats(0, 0).browser_rss_bytes > 0);
    }
}
