//! CPU / memory / disk of the Docker host, read over SSH.
//!
//! The Engine API has no host load figures, so one small shell command reads
//! `/proc/stat`, `/proc/meminfo` and `df`. CPU usage is the busy share between
//! two `/proc/stat` samples: the previous call's sample when it is recent,
//! otherwise two samples taken 0.25 s apart in the same command.

use std::time::{Duration, Instant};

use nem_core::{FsUsage, HostStats};

/// Aggregate `cpu` line of `/proc/stat`, in clock ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

/// A sample older than this is not used as the starting point.
pub(crate) const MAX_SAMPLE_AGE: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub(crate) struct CpuSampler {
    last: Option<(CpuTimes, Instant)>,
}

impl CpuSampler {
    /// True when the next command must take two samples itself.
    pub fn needs_two_samples(&self) -> bool {
        !matches!(self.last, Some((_, at)) if at.elapsed() < MAX_SAMPLE_AGE)
    }

    /// Busy percentage since the earliest usable sample; remembers the latest.
    pub fn update(&mut self, samples: &[CpuTimes]) -> Option<f64> {
        let latest = *samples.last()?;
        let first = match (samples.len(), self.last) {
            (n, _) if n >= 2 => Some(samples[0]),
            (_, Some((prev, at))) if at.elapsed() < MAX_SAMPLE_AGE => Some(prev),
            _ => None,
        };
        self.last = Some((latest, Instant::now()));
        cpu_percent(first?, latest)
    }
}

fn cpu_percent(a: CpuTimes, b: CpuTimes) -> Option<f64> {
    let total = b.total.checked_sub(a.total)?;
    let idle = b.idle.checked_sub(a.idle)?;
    if total == 0 {
        return None;
    }
    Some(((total - idle.min(total)) as f64 * 100.0 / total as f64).clamp(0.0, 100.0))
}

/// The shell command. `docker_root` is quoted, it comes from the daemon.
pub(crate) fn command(docker_root: &str, two_samples: bool) -> String {
    let stat = "head -n1 /proc/stat";
    let cpu = if two_samples {
        format!("{stat}; sleep 0.25; {stat}")
    } else {
        stat.to_owned()
    };
    let root = if docker_root.is_empty() {
        "/".to_owned()
    } else {
        shell_quote(docker_root)
    };
    format!(
        "LC_ALL=C; {cpu}; grep -E '^(MemTotal|MemAvailable):' /proc/meminfo; \
         df -kP {root} 2>/dev/null | tail -n1"
    )
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// What one run of [`command`] printed.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Parsed {
    pub cpu: Vec<CpuTimes>,
    pub mem_total: Option<u64>,
    pub mem_available: Option<u64>,
    pub disk: Option<(String, u64, u64)>,
}

pub(crate) fn parse(out: &str) -> Parsed {
    let mut p = Parsed::default();
    for line in out.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["cpu", ticks @ ..] => {
                let t: Vec<u64> = ticks.iter().filter_map(|v| v.parse().ok()).collect();
                if t.len() >= 4 {
                    // user nice system idle iowait irq softirq steal (guest
                    // time is already counted in user/nice).
                    let total = t.iter().take(8).sum();
                    let idle = t[3] + t.get(4).copied().unwrap_or(0);
                    p.cpu.push(CpuTimes { total, idle });
                }
            }
            ["MemTotal:", kb, ..] => p.mem_total = kb.parse::<u64>().ok().map(|k| k * 1024),
            ["MemAvailable:", kb, ..] => p.mem_available = kb.parse::<u64>().ok().map(|k| k * 1024),
            // df -kP: Filesystem 1024-blocks Used Available Capacity Mounted-on
            [_fs, total, used, _avail, cap, mount @ ..] if cap.ends_with('%') => {
                if let (Ok(total), Ok(used)) = (total.parse::<u64>(), used.parse::<u64>()) {
                    p.disk = Some((mount.join(" "), total * 1024, used * 1024));
                }
            }
            _ => {}
        }
    }
    p
}

pub(crate) fn into_stats(p: Parsed, cpu_percent: Option<f64>, docker_root: &str) -> HostStats {
    HostStats {
        cpu_percent,
        mem_total: p.mem_total,
        mem_used: match (p.mem_total, p.mem_available) {
            (Some(t), Some(a)) => Some(t.saturating_sub(a)),
            _ => None,
        },
        disk: p.disk.map(|(mount, total, used)| FsUsage {
            path: docker_root.to_owned(),
            mount,
            total,
            used,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "\
cpu  100 0 50 800 50 0 0 0 0 0
cpu  160 0 70 900 70 0 0 0 0 0
MemTotal:       16384000 kB
MemAvailable:    6553600 kB
/dev/sda1 205314024 74512340 120292332  39% /
";

    #[test]
    fn parses_proc_and_df() {
        let p = parse(OUT);
        assert_eq!(p.cpu.len(), 2);
        assert_eq!(
            p.cpu[0],
            CpuTimes {
                total: 1000,
                idle: 850
            }
        );
        assert_eq!(p.mem_total, Some(16_384_000 * 1024));
        assert_eq!(p.disk.as_ref().unwrap().0, "/");

        let stats = into_stats(p, Some(50.0), "/var/lib/docker");
        assert_eq!(stats.mem_used, Some((16_384_000 - 6_553_600) * 1024));
        let disk = stats.disk.unwrap();
        assert_eq!(disk.path, "/var/lib/docker");
        assert_eq!(disk.total, 205_314_024 * 1024);
    }

    #[test]
    fn cpu_from_two_samples_then_from_previous_call() {
        let mut s = CpuSampler::default();
        assert!(s.needs_two_samples());
        let p = parse(OUT);
        // 200 ticks, 120 of them idle → 40 %.
        assert_eq!(s.update(&p.cpu), Some(40.0));
        assert!(!s.needs_two_samples());

        // Next call: one sample, compared with the remembered one.
        let next = CpuTimes {
            total: 1400,
            idle: 1120,
        };
        assert_eq!(s.update(&[next]), Some(25.0));
    }

    #[test]
    fn one_sample_and_nothing_remembered_gives_no_cpu() {
        let mut s = CpuSampler::default();
        assert_eq!(s.update(&[CpuTimes { total: 10, idle: 5 }]), None);
        assert_eq!(s.update(&[]), None);
    }

    #[test]
    fn missing_proc_gives_empty_stats() {
        let stats = into_stats(parse("grep: /proc/meminfo: No such file\n"), None, "/");
        assert_eq!(stats.mem_total, None);
        assert_eq!(stats.disk, None);
    }

    #[test]
    fn quotes_the_root_dir() {
        let cmd = command("/srv/it's docker", false);
        assert!(cmd.contains(r"df -kP '/srv/it'\''s docker'"));
        assert!(command("/var/lib/docker", true).contains("sleep 0.25"));
    }
}
