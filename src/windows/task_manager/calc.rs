// Adapted from PixelPerch (MIT), copyright 2026 Rover1218. See LICENSE.
//! Pure calculations for the task manager.

use std::collections::HashMap;

use super::SortBy;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize, serde::Deserialize)]
pub struct ProcId {
    pub pid: u32,
    pub create_time: u64,
}

#[derive(Clone, Debug)]
pub struct ProcRaw {
    pub id: ProcId,
    pub image: String,
    pub parent_pid: u32,
    pub cpu_100ns: u64,
    pub private_ws: u64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AppRow {
    /// Lowercase image name for sorting.
    pub key: String,
    pub display: String,
    pub exe_path: Option<String>,
    pub procs: Vec<ProcId>,
    /// 0..100, share of the whole machine.
    pub cpu: f32,
    pub mem: u64,
    pub protected: bool,
    /// At least one process runs elevated (we can't end it without admin).
    pub admin: bool,
}

/// Share of the whole machine (0..100) a process used between two samples.
pub fn cpu_percent(prev: u64, cur: u64, elapsed_100ns: u64, cpus: u32) -> f32 {
    if cur < prev || elapsed_100ns == 0 || cpus == 0 {
        return 0.0;
    }
    let pct = (cur - prev) as f64 * 100.0 / (elapsed_100ns as f64 * cpus as f64);
    pct.min(100.0) as f32
}

/// Groups related processes with the same image. CPU uses the previous sample's
/// counters (a process absent from `prev` contributes 0 on its first sample).
pub fn group(
    prev: &HashMap<ProcId, u64>,
    cur: &[ProcRaw],
    elapsed_100ns: u64,
    cpus: u32,
) -> Vec<AppRow> {
    let processes: HashMap<_, _> = cur.iter().map(|p| (p.id.pid, p)).collect();
    let mut by_key: HashMap<ProcId, AppRow> = HashMap::new();
    for p in cur {
        let key = p.image.to_lowercase();
        // The compression store contributes to system RAM, not the Processes list.
        if matches!(key.as_str(), "" | "memory compression" | "memcompression") {
            continue;
        }
        // Group same-image descendants, keeping independent instances and
        // service hosts separate. A reused parent PID cannot be newer than its child.
        let mut root = p;
        for _ in 0..cur.len() {
            let Some(parent) = processes.get(&root.parent_pid) else {
                break;
            };
            if parent.id.create_time > root.id.create_time
                || parent.id == root.id
                || !parent.image.eq_ignore_ascii_case(&p.image)
            {
                break;
            }
            root = parent;
        }
        let cpu = prev.get(&p.id).map_or(0.0, |&before| {
            cpu_percent(before, p.cpu_100ns, elapsed_100ns, cpus)
        });
        let protected =
            is_protected(&key) || p.id.pid == std::process::id() || p.id.pid == 0 || p.id.pid == 4;
        let row = by_key.entry(root.id).or_insert_with(|| AppRow {
            display: display_fallback(&p.image),
            key,
            exe_path: None,
            procs: Vec::new(),
            cpu: 0.0,
            mem: 0,
            protected: false,
            admin: false,
        });
        row.procs.push(p.id);
        row.cpu = (row.cpu + cpu).min(100.0);
        row.mem += p.private_ws;
        row.protected |= protected;
    }
    by_key.into_values().collect()
}

/// The image name without a trailing `.exe`, used until a FileDescription is known.
pub fn display_fallback(image: &str) -> String {
    let lower = image.to_ascii_lowercase();
    match lower.strip_suffix(".exe") {
        Some(_) => image[..image.len() - 4].to_string(),
        None => image.to_string(),
    }
}

pub fn sorted(mut rows: Vec<AppRow>, sort: SortBy) -> Vec<AppRow> {
    rows.sort_by(|a, b| {
        let primary = match sort {
            SortBy::Cpu => b.cpu.total_cmp(&a.cpu),
            SortBy::Memory => std::cmp::Ordering::Equal,
        };
        primary
            .then(b.mem.cmp(&a.mem))
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| {
                a.procs
                    .first()
                    .map(|p| p.pid)
                    .cmp(&b.procs.first().map(|p| p.pid))
            })
    });
    rows
}

const PROTECTED: [&str; 16] = [
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "memcompression",
    "memory compression",
    "dwm.exe",
    "fontdrvhost.exe",
    "wi-notch.exe",
    "hexnotch.exe",
    "explorer.exe",
    "svchost.exe",
];

pub fn is_protected(image: &str) -> bool {
    let lower = image.to_lowercase();
    PROTECTED.contains(&lower.as_str())
}

/// Engine instance name -> its engine type (`..._engtype_3D` -> `3D`).
fn engine_type(instance: &str) -> Option<&str> {
    instance.rsplit_once("_engtype_").map(|(_, t)| t)
}

/// GPU % as Task Manager shows it: utilisation summed per engine type,
/// then the busiest type. None when there are no engine counters.
pub fn gpu_percent(instances: &[(String, f64)]) -> Option<f32> {
    if instances.is_empty() {
        return None;
    }
    let mut per_type: HashMap<&str, f64> = HashMap::new();
    for (name, v) in instances {
        if let Some(t) = engine_type(name) {
            *per_type.entry(t).or_default() += v;
        }
    }
    let busiest = per_type.values().copied().fold(0.0, f64::max);
    Some(busiest.min(100.0) as f32)
}

/// Rank adapters by total active engine time, including work in other processes.
pub fn luid_activity(instances: &[(String, f64)], luid_low: u32) -> f64 {
    instances
        .iter()
        .filter_map(|(name, v)| {
            if *v <= 0. || !v.is_finite() {
                return None;
            }
            let (_, luid) = name.split_once("_luid_")?;
            let low = luid.split('_').nth(1)?;
            let id = u32::from_str_radix(
                low.strip_prefix("0x").or_else(|| low.strip_prefix("0X"))?,
                16,
            )
            .ok()?;
            (id == luid_low).then_some(*v)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, ct: u64, image: &str, cpu: u64, mem: u64) -> ProcRaw {
        ProcRaw {
            id: ProcId {
                pid,
                create_time: ct,
            },
            image: image.into(),
            parent_pid: 0,
            cpu_100ns: cpu,
            private_ws: mem,
        }
    }

    #[test]
    fn cpu_percent_normalises_by_cpus() {
        assert_eq!(cpu_percent(0, 10_000_000, 10_000_000, 4), 25.0);
    }

    #[test]
    fn cpu_percent_zero_on_counter_reset() {
        assert_eq!(cpu_percent(500, 100, 10_000_000, 4), 0.0);
        assert_eq!(cpu_percent(0, 100, 0, 4), 0.0);
        assert_eq!(cpu_percent(0, 99_000_000, 10_000_000, 1), 100.0);
    }

    #[test]
    fn group_sums_chrome_processes() {
        let prev = HashMap::from([
            (
                ProcId {
                    pid: 1,
                    create_time: 1,
                },
                0,
            ),
            (
                ProcId {
                    pid: 2,
                    create_time: 1,
                },
                0,
            ),
        ]);
        let cur = [
            raw(1, 1, "chrome.exe", 5_000_000, 100),
            ProcRaw {
                parent_pid: 1,
                ..raw(2, 1, "Chrome.exe", 5_000_000, 50)
            },
        ];
        let rows = group(&prev, &cur, 10_000_000, 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].key.as_str(), rows[0].mem, rows[0].procs.len()),
            ("chrome.exe", 150, 2)
        );
        assert_eq!(rows[0].cpu, 50.0);
    }

    #[test]
    fn process_list_excludes_compression_before_ranking() {
        let cur = [
            raw(8, 1, "Memory Compression", 0, 9000),
            raw(9, 1, "MemCompression", 0, 8000),
            raw(10, 1, "Secure System", 0, 100),
            raw(11, 1, "game.exe", 0, 700),
        ];
        let rows = sorted(group(&HashMap::new(), &cur, 1, 1), SortBy::Memory);
        assert_eq!(rows[0].key, "game.exe");
        assert_eq!(rows[1].key, "secure system");
    }

    #[test]
    fn independent_instances_and_reused_parent_ids_stay_separate() {
        let cur = [
            raw(8, 10, "app.exe", 0, 10),
            raw(9, 1, "app.exe", 0, 20),
            ProcRaw {
                parent_pid: 8,
                ..raw(10, 2, "app.exe", 0, 30)
            },
        ];
        assert_eq!(group(&HashMap::new(), &cur, 1, 1).len(), 3);
    }

    #[test]
    fn new_process_contributes_zero_cpu_first_sample() {
        let rows = group(
            &HashMap::new(),
            &[raw(9, 1, "new.exe", 9_000_000, 1)],
            10_000_000,
            1,
        );
        assert_eq!(rows[0].cpu, 0.0);
    }

    #[test]
    fn proc_id_distinguishes_reused_pid() {
        let prev = HashMap::from([(
            ProcId {
                pid: 7,
                create_time: 1,
            },
            1_000,
        )]);
        let rows = group(&prev, &[raw(7, 2, "a.exe", 9_000_000, 1)], 10_000_000, 1);
        assert_eq!(
            rows[0].cpu, 0.0,
            "a new process with a reused pid starts from zero"
        );
    }

    fn row(key: &str, cpu: f32, mem: u64) -> AppRow {
        AppRow {
            key: key.into(),
            display: key.into(),
            exe_path: None,
            procs: vec![],
            cpu,
            mem,
            protected: false,
            admin: false,
        }
    }

    #[test]
    fn list_sorts_by_memory_with_ties_by_name() {
        let rows = vec![row("b", 1.0, 10), row("a", 2.0, 10), row("c", 0.0, 99)];
        let top: Vec<_> = sorted(rows, SortBy::Memory)
            .into_iter()
            .map(|r| r.key)
            .collect();
        assert_eq!(top, ["c", "a", "b"]);
    }

    #[test]
    fn list_sorts_by_cpu_then_memory() {
        let rows = vec![row("x", 5.0, 1), row("y", 5.0, 9), row("z", 9.0, 0)];
        let top: Vec<_> = sorted(rows, SortBy::Cpu)
            .into_iter()
            .map(|r| r.key)
            .collect();
        assert_eq!(top, ["z", "y", "x"]);
    }

    #[test]
    fn protected_is_case_insensitive() {
        assert!(is_protected("CSRSS.EXE"));
        assert!(is_protected("WI-NOTCH.exe"));
        assert!(is_protected("HexNotch.exe"));
        assert!(is_protected("Memory Compression"));
        assert!(!is_protected("chrome.exe"));
    }

    #[test]
    fn gpu_percent_takes_the_busiest_engine_type() {
        let inst = [
            (
                "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_string(),
                20.0,
            ),
            (
                "pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_string(),
                15.0,
            ),
            (
                "pid_3_luid_0x0_0x1_phys_0_eng_5_engtype_VideoDecode".to_string(),
                30.0,
            ),
        ];
        assert_eq!(gpu_percent(&inst), Some(35.0));
        assert_eq!(gpu_percent(&[]), None);
    }

    #[test]
    fn luid_activity_reads_engine_instances_for_that_adapter() {
        let inst = [
            (
                "pid_1_luid_0x00000000_0x0000D5A1_phys_0_eng_0_engtype_3D".to_string(),
                0.0,
            ),
            (
                "pid_2_luid_0x00000000_0x00011ABC_phys_0_eng_0_engtype_3D".to_string(),
                4.0,
            ),
        ];
        assert_eq!(luid_activity(&inst, 0xD5A1), 0.);
        assert_eq!(luid_activity(&inst, 0x11ABC), 4.);
    }
}
