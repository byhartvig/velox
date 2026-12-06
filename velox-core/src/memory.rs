use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub browser_rss_bytes: u64,
    pub browser_rss_mb: f64,
    pub webkit_children_rss_bytes: u64,
    pub webkit_children_rss_mb: f64,
    pub total_rss_mb: f64,
    pub active_webviews: usize,
    pub hibernated_tabs: usize,
    pub total_tabs: usize,
}

#[cfg(target_os = "macos")]
pub fn current_process_rss_bytes() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [u32; 2],
        system_time: [u32; 2],
        policy: i32,
        suspend_count: i32,
    }

    const MACH_TASK_BASIC_INFO: u32 = 20;
    const MACH_TASK_BASIC_INFO_COUNT: u32 =
        (std::mem::size_of::<MachTaskBasicInfo>() / std::mem::size_of::<u32>()) as u32;

    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(
            target_task: u32,
            flavor: u32,
            task_info_out: *mut MachTaskBasicInfo,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let mut info = MachTaskBasicInfo::default();
    let mut count = MACH_TASK_BASIC_INFO_COUNT;
    let kr = unsafe { task_info(mach_task_self(), MACH_TASK_BASIC_INFO, &mut info, &mut count) };
    if kr == 0 {
        info.resident_size
    } else {
        0
    }
}

#[cfg(not(target_os = "macos"))]
pub fn current_process_rss_bytes() -> u64 {
    0
}

/// Estimates RSS of direct WebKit helper child processes spawned by this browser PID.
pub fn webkit_children_rss_bytes() -> u64 {
    let pid = std::process::id();
    let out = Command::new("/bin/ps")
        .args(["-o", "rss=,ppid=,comm=", "-A"])
        .output();
    let Ok(out) = out else { return 0 };
    let text = String::from_utf8_lossy(&out.stdout);
    let pid_str = pid.to_string();
    let mut kb_total: u64 = 0;
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 && parts[1] == pid_str {
            if let Ok(kb) = parts[0].parse::<u64>() {
                kb_total = kb_total.saturating_add(kb);
            }
        }
    }
    kb_total * 1024
}

pub fn collect_memory_stats(active_webviews: usize, total_tabs: usize) -> MemoryStats {
    let browser_rss_bytes = current_process_rss_bytes();
    let webkit_children_rss_bytes = webkit_children_rss_bytes();
    let browser_rss_mb = (browser_rss_bytes as f64) / (1024.0 * 1024.0);
    let webkit_children_rss_mb = (webkit_children_rss_bytes as f64) / (1024.0 * 1024.0);
    MemoryStats {
        browser_rss_bytes,
        browser_rss_mb: (browser_rss_mb * 10.0).round() / 10.0,
        webkit_children_rss_bytes,
        webkit_children_rss_mb: (webkit_children_rss_mb * 10.0).round() / 10.0,
        total_rss_mb: ((browser_rss_mb + webkit_children_rss_mb) * 10.0).round() / 10.0,
        active_webviews,
        hibernated_tabs: total_tabs.saturating_sub(active_webviews),
        total_tabs,
    }
}

#[derive(Debug, Clone)]
pub struct HibernationCandidate {
    pub tab_id: String,
    pub is_active: bool,
    pub is_live: bool,
    pub pinned: bool,
    pub idle_secs: u64,
}

/// Pure policy function choosing which tab IDs should be hibernated to keep RAM minimal.
pub fn select_tabs_to_hibernate(
    candidates: &[HibernationCandidate],
    auto_hibernate_secs: u64,
    max_active_webviews: usize,
) -> Vec<String> {
    let mut to_hibernate = Vec::new();
    let max_active = max_active_webviews.max(1);

    // 1. Any non-active live tab exceeding idle timeout
    if auto_hibernate_secs > 0 {
        for c in candidates {
            if !c.is_active && c.is_live && !c.pinned && c.idle_secs >= auto_hibernate_secs {
                to_hibernate.push(c.tab_id.clone());
            }
        }
    }

    // 2. Enforce max_active_webviews cap by hibernating oldest inactive live tabs
    let mut remaining_live: Vec<&HibernationCandidate> = candidates
        .iter()
        .filter(|c| c.is_live && !to_hibernate.contains(&c.tab_id))
        .collect();

    if remaining_live.len() > max_active {
        remaining_live.sort_by(|a, b| {
            // Active tab never hibernated; pinned tabs hibernated last; oldest idle first
            a.is_active
                .cmp(&b.is_active)
                .then(a.pinned.cmp(&b.pinned))
                .then(b.idle_secs.cmp(&a.idle_secs))
        });
        let excess = remaining_live.len() - max_active;
        for c in remaining_live.into_iter().take(excess) {
            if !c.is_active {
                to_hibernate.push(c.tab_id.clone());
            }
        }
    }

    to_hibernate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_nonzero_rss_on_macos() {
        let rss = current_process_rss_bytes();
        assert!(rss > 0);
    }

    #[test]
    fn hibernates_oldest_inactive_tabs_over_cap() {
        let tabs = vec![
            HibernationCandidate {
                tab_id: "t1".into(),
                is_active: true,
                is_live: true,
                pinned: false,
                idle_secs: 0,
            },
            HibernationCandidate {
                tab_id: "t2".into(),
                is_active: false,
                is_live: true,
                pinned: false,
                idle_secs: 45,
            },
            HibernationCandidate {
                tab_id: "t3".into(),
                is_active: false,
                is_live: true,
                pinned: false,
                idle_secs: 200,
            },
        ];
        let victims = select_tabs_to_hibernate(&tabs, 180, 2);
        assert_eq!(victims, vec!["t3".to_string()]);
    }
}

unsafe extern "C" {
    fn sysctlbyname(
        name: *const std::os::raw::c_char,
        oldp: *mut std::ffi::c_void,
        oldlenp: *mut usize,
        newp: *mut std::ffi::c_void,
        newlen: usize,
    ) -> std::os::raw::c_int;
}

/// macOS memory pressure: 1 = normal, 2 = warning, 4 = critical (0 if unknown).
pub fn memory_pressure_level() -> u32 {
    let mut level: u32 = 0;
    let mut len = std::mem::size_of::<u32>();
    let name = c"kern.memorystatus_vm_pressure_level";
    let rc = unsafe {
        sysctlbyname(name.as_ptr(), &mut level as *mut u32 as *mut std::ffi::c_void, &mut len, std::ptr::null_mut(), 0)
    };
    if rc == 0 { level } else { 0 }
}
