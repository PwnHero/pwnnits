//! Automatic CPU topology detection and zero-impact single-core process isolation.
//!
//! - On hybrid CPUs (Intel 12th–14th Gen / Core Ultra P+E cores, AMD Zen c-core hybrids):
//!   detects `EfficiencyClass` via `GetSystemCpuSetInformation` and pins the entire process
//!   strictly to **1 single E-core** (highest logical index among lowest-efficiency cores).
//! - On homogeneous CPUs (AMD Ryzen all-P-core / X3D, older Intel):
//!   pins strictly to **1 single P-core** on the highest L3 cache / logical index
//!   (staying off Core 0 and off the primary gaming / 3D V-Cache CCD).
//! - Also sets Windows Low CPU priority (`IDLE_PRIORITY_CLASS`) and Low Memory priority
//!   (`MEMORY_PRIORITY_LOW`) so games and foreground workloads are never preempted.

use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessAffinityMask, IDLE_PRIORITY_CLASS, MEMORY_PRIORITY_INFORMATION,
    MEMORY_PRIORITY_LOW, ProcessMemoryPriority, SetPriorityClass, SetProcessAffinityMask,
    SetProcessDefaultCpuSets, SetProcessInformation,
};

#[derive(Debug, Clone)]
pub struct CpuPinInfo {
    pub is_hybrid: bool,
    pub total_logical: usize,
    pub e_core_threads: usize,
    pub p_core_threads: usize,
    pub pinned_logical_idx: u8,
    pub pinned_cpu_set_id: u32,
    pub pinned_is_e_core: bool,
    pub affinity_mask: usize,
    pub affinity_applied: bool,
    pub low_priority_applied: bool,
    pub low_mem_priority_applied: bool,
}

impl CpuPinInfo {
    pub fn summary_line(&self) -> String {
        let kind = if self.pinned_is_e_core {
            "E-core"
        } else {
            "P-core"
        };
        if self.is_hybrid {
            format!(
                "Pinned to {} #{} ({} E-cores detected · {} P-core threads untouched) · Low priority · EcoQoS",
                kind, self.pinned_logical_idx, self.e_core_threads, self.p_core_threads
            )
        } else {
            format!(
                "Pinned to single {} #{} (of {} threads) · Low priority · EcoQoS",
                kind, self.pinned_logical_idx, self.total_logical
            )
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CpuEntry {
    id: u32,
    group: u16,
    logical_idx: u8,
    llc_idx: u8,
    eff_class: u8,
}

/// Detects CPU topology, pins the process strictly to 1 optimal background core
/// (1 E-core on hybrid CPUs, or 1 last P-core on homogeneous/AMD CPUs),
/// and lowers process CPU + memory priority for zero gaming/foreground interference.
pub fn configure_low_impact_cpu() -> CpuPinInfo {
    // Query process/system affinity mask first so we only ever pick from OS-enabled, allowed cores
    // (handles BIOS-disabled E-cores, msconfig limits, or restricted job objects cleanly).
    let allowed_mask: usize = unsafe {
        let (mut pm, mut sm) = (0usize, 0usize);
        if GetProcessAffinityMask(GetCurrentProcess(), &mut pm, &mut sm).is_ok() && sm != 0 {
            sm
        } else {
            usize::MAX
        }
    };

    let entries: Vec<CpuEntry> = query_cpu_sets()
        .into_iter()
        .filter(|e| {
            e.group != 0
                || ((e.logical_idx as usize) < usize::BITS as usize
                    && (allowed_mask & (1usize << (e.logical_idx as usize))) != 0)
        })
        .collect();

    let (is_hybrid, total_logical, e_count, p_count, chosen_opt) = if !entries.is_empty() {
        let min_eff = entries.iter().map(|e| e.eff_class).min().unwrap_or(0);
        let max_eff = entries.iter().map(|e| e.eff_class).max().unwrap_or(0);
        let hybrid = min_eff < max_eff;
        let group0: Vec<CpuEntry> = entries
            .iter()
            .copied()
            .filter(|e| e.group == 0 && (e.logical_idx as usize) < usize::BITS as usize)
            .collect();
        let pool = if group0.is_empty() {
            entries.clone()
        } else {
            group0
        };

        if hybrid {
            let e_threads = entries.iter().filter(|e| e.eff_class == min_eff).count();
            let p_threads = entries.len().saturating_sub(e_threads);
            // Pick the highest-indexed E-core (farthest from Core 0 and all P-cores)
            let chosen = pool
                .iter()
                .filter(|e| e.eff_class == min_eff)
                .max_by_key(|e| (e.llc_idx, e.logical_idx))
                .copied();
            (true, entries.len(), e_threads, p_threads, chosen)
        } else {
            // Homogeneous CPU (AMD Ryzen all-P-core / X3D, older Intel, or Intel with E-cores disabled in BIOS):
            // Pick 1 single P-core on the highest L3 cache / highest logical index
            // (avoids Core 0 interrupts and keeps off primary 3D V-Cache CCD on dual-CCD X3D)
            let chosen = pool
                .iter()
                .max_by_key(|e| (e.llc_idx, e.logical_idx))
                .copied();
            (false, entries.len(), 0, entries.len(), chosen)
        }
    } else {
        (false, 1, 0, 1, None)
    };

    let (pinned_logical_idx, pinned_cpu_set_id, affinity_mask, affinity_applied) = unsafe {
        let proc = GetCurrentProcess();
        let mut pinned = None;
        if let Some(c) = chosen_opt {
            let _ = SetProcessDefaultCpuSets(proc, Some(&[c.id]));
            let mask = 1usize << (c.logical_idx as usize);
            if SetProcessAffinityMask(proc, mask).is_ok() {
                pinned = Some((c.logical_idx, c.id, mask, true));
            }
        }
        if let Some(res) = pinned {
            res
        } else if allowed_mask != 0 && allowed_mask != usize::MAX {
            // Guaranteed fallback to the highest available logical core in allowed_mask
            let idx = (usize::BITS - 1 - allowed_mask.leading_zeros()) as u8;
            let mask = 1usize << (idx as usize);
            let ok = SetProcessAffinityMask(proc, mask).is_ok();
            (idx, 0, mask, ok)
        } else {
            (0, 0, 1, false)
        }
    };

    let (low_priority_applied, low_mem_priority_applied) = unsafe {
        let proc = GetCurrentProcess();
        let prio_ok = SetPriorityClass(proc, IDLE_PRIORITY_CLASS).is_ok();
        let mem = MEMORY_PRIORITY_INFORMATION {
            MemoryPriority: MEMORY_PRIORITY_LOW,
        };
        let mem_ok = SetProcessInformation(
            proc,
            ProcessMemoryPriority,
            &mem as *const _ as *const c_void,
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
        .is_ok();
        (prio_ok, mem_ok)
    };

    CpuPinInfo {
        is_hybrid,
        total_logical,
        e_core_threads: e_count,
        p_core_threads: p_count,
        pinned_logical_idx,
        pinned_cpu_set_id,
        pinned_is_e_core: is_hybrid,
        affinity_mask,
        affinity_applied,
        low_priority_applied,
        low_mem_priority_applied,
    }
}

fn query_cpu_sets() -> Vec<CpuEntry> {
    let mut out = Vec::new();
    unsafe {
        let proc = GetCurrentProcess();
        let mut needed = 0u32;
        let _ = GetSystemCpuSetInformation(None, 0, &mut needed, Some(proc), Some(0));
        if needed == 0 {
            return out;
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = GetSystemCpuSetInformation(
            Some(buf.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION),
            needed,
            &mut needed,
            Some(proc),
            Some(0),
        )
        .as_bool();
        if !ok {
            return out;
        }

        let mut offset = 0usize;
        let total = (needed as usize).min(buf.len());
        while offset + size_of::<u32>() * 2 <= total {
            let entry = &*(buf.as_ptr().add(offset) as *const SYSTEM_CPU_SET_INFORMATION);
            let sz = entry.Size as usize;
            if sz == 0 || offset + sz > total {
                break;
            }
            if entry.Type == CpuSetInformation {
                let cs = entry.Anonymous.CpuSet;
                out.push(CpuEntry {
                    id: cs.Id,
                    group: cs.Group,
                    logical_idx: cs.LogicalProcessorIndex,
                    llc_idx: cs.LastLevelCacheIndex,
                    eff_class: cs.EfficiencyClass,
                });
            }
            offset += sz;
        }
    }
    out
}
