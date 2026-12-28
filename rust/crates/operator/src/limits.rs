//! Whether a service runs into its limits for memory and processor. The kernel counts
//! that for each container, and nobody else says it: a service that is short of
//! memory just loses a process, and one that is short of processor is only slow.

/// What to read, in this order. Only cgroup v2 has them.
pub const FILES: [&str; 4] = [
    "/sys/fs/cgroup/memory.max",
    "/sys/fs/cgroup/memory.events",
    "/sys/fs/cgroup/memory.stat",
    "/sys/fs/cgroup/cpu.stat",
];

/// Each service, and how the names of its two settings begin.
pub const SERVICES: [(&str, &str); 14] = [
    ("backup", "BACKUP"),
    ("certificate", "AULORA_PROXY"),
    ("coturn", "TURN"),
    ("livekit", "LIVEKIT"),
    ("minio", "MINIO"),
    ("operator", "AULORA_OPERATOR"),
    ("postgres", "POSTGRES"),
    ("proxy", "AULORA_PROXY"),
    ("push-relay", "PUSH_RELAY"),
    ("server", "AULORA_SERVER"),
    ("setup", "AULORA_OPERATOR"),
    ("transcriber", "TRANSCRIBER"),
    ("vault", "VAULT"),
    ("vault-copy", "VAULT"),
];

pub fn setting(service: &str) -> Option<&'static str> {
    let found = SERVICES.iter().find(|(name, _)| *name == service);
    found.map(|(_, setting)| *setting)
}

/// Since the container started, except for `used`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    limit: Option<u64>,
    /// Without what the kernel only caches and gives back by itself.
    used: u64,
    killed: u64,
    /// Tenths of a second in which it ran, and in which it had to stop early.
    periods: u64,
    waited: u64,
}

/// A minute of work. Less says nothing.
const ENOUGH: u64 = 600;

impl Usage {
    /// From the text of [`FILES`], one after another.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let limit = match lines.next()?.trim() {
            "max" => None,
            number => Some(number.parse().ok()?),
        };
        let mut usage = Self {
            limit,
            ..Self::default()
        };
        for line in lines {
            let Some((name, value)) = line.split_once(' ') else {
                continue;
            };
            let value = value.trim().parse().unwrap_or(0);
            match name {
                "anon" | "shmem" => usage.used += value,
                "oom_kill" => usage.killed = value,
                "nr_periods" => usage.periods = value,
                "nr_throttled" => usage.waited = value,
                _ => {}
            }
        }
        Some(usage)
    }

    pub fn limit(&self) -> Option<u64> {
        self.limit
    }

    /// Of this container. `None` outside of one, or with an old kernel.
    pub fn here() -> Option<Self> {
        let read = |path| std::fs::read_to_string(path).ok();
        let texts: Option<Vec<String>> = FILES.into_iter().map(read).collect();
        Self::parse(&texts?.concat())
    }

    /// What is wrong, and which setting helps. `setting` as in [`SERVICES`].
    pub fn problem(&self, setting: &str) -> Option<String> {
        let mut found = Vec::new();
        if let Some(limit) = self.limit {
            let limit_text = size(limit);
            if self.killed > 0 {
                found.push(format!(
                    "it reached its limit of {limit_text} memory and lost {} processes since it \
                     started. Raise {setting}_MEMORY_LIMIT",
                    self.killed
                ));
            } else if self.used >= limit / 100 * 85 {
                found.push(format!(
                    "it uses {} of {limit_text} memory. Raise {setting}_MEMORY_LIMIT before it \
                     loses a process",
                    size(self.used)
                ));
            }
        }
        if self.periods >= ENOUGH && self.waited * 4 > self.periods {
            found.push(format!(
                "it had to wait for the processor in {} % of the time that it worked. Raise \
                 {setting}_CPUS",
                self.waited * 100 / self.periods
            ));
        }
        (!found.is_empty()).then(|| found.join(". "))
    }

    pub fn summary(&self) -> String {
        match self.limit {
            Some(limit) => format!("{} of {} memory", size(self.used), size(limit)),
            None => format!("{} memory, without a limit", size(self.used)),
        }
    }
}

fn size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= 1024 * MIB {
        format!("{:.1} GB", bytes as f64 / (1024 * MIB) as f64)
    } else {
        format!("{} MB", bytes / MIB)
    }
}

/// What is wrong with a limit as someone wrote it, if anything.
pub fn malformed(name: &str, value: &str) -> Option<&'static str> {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if name.ends_with("_MEMORY_LIMIT") {
        let digits = value.trim_end_matches(['b', 'k', 'm', 'g', 'B', 'K', 'M', 'G']);
        let good = number(digits) && value.len() - digits.len() <= 1;
        (!good).then_some("must look like 512m or 2g, or be 0 for no limit")
    } else {
        let (whole, part) = value.split_once('.').unwrap_or((value, "0"));
        (!number(whole) || !number(part)).then_some("must be a number such as 2 or 0.5")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(limit: &str, anon: u64, killed: u64, cpu: (u64, u64)) -> String {
        format!(
            "{limit}\nlow 0\nhigh 0\nmax 12\noom 1\noom_kill {killed}\nanon {anon}\nfile \
             9000000000\nshmem 0\nanon_thp 5\nusage_usec 5\nnr_periods {}\nnr_throttled {}\n",
            cpu.0, cpu.1
        )
    }

    #[test]
    fn only_a_reached_limit_is_a_problem() {
        const GIB: u64 = 1 << 30;
        let limit = (2 * GIB).to_string();
        let of = |text: String| Usage::parse(&text).unwrap().problem("AULORA_SERVER");
        // Files that the kernel caches are no use of memory.
        assert_eq!(of(text(&limit, GIB, 0, (0, 0))), None);
        let near = of(text(&limit, GIB * 19 / 10, 0, (0, 0))).unwrap();
        assert!(near.contains("1.9 GB of 2.0 GB"), "{near}");
        assert!(near.contains("AULORA_SERVER_MEMORY_LIMIT"), "{near}");
        let lost = of(text(&limit, GIB, 3, (0, 0))).unwrap();
        assert!(lost.contains("lost 3 processes"), "{lost}");
        // Something else on the machine took the memory.
        assert_eq!(of(text("max", 9 * GIB, 3, (0, 0))), None);
        assert_eq!(of(text(&limit, GIB, 0, (100, 100))), None, "a moment");
        assert_eq!(of(text(&limit, GIB, 0, (1000, 200))), None);
        let slow = of(text(&limit, GIB, 0, (1000, 400))).unwrap();
        assert!(slow.contains("40 %") && slow.contains("AULORA_SERVER_CPUS"));
        for bad in ["", "nothing here"] {
            assert_eq!(Usage::parse(bad), None);
        }
    }

    #[test]
    fn a_limit_that_docker_refuses_is_named_before() {
        for good in ["512m", "2g", "2G", "1073741824", "0"] {
            assert_eq!(malformed("BACKUP_MEMORY_LIMIT", good), None, "{good}");
        }
        for bad in ["2gb", "2 g", "lots", "g", "-1", "1.5g"] {
            assert!(malformed("BACKUP_MEMORY_LIMIT", bad).is_some(), "{bad}");
        }
        for good in ["0", "2", "0.5"] {
            assert_eq!(malformed("BACKUP_CPUS", good), None, "{good}");
        }
        for bad in ["", "two", "1,5", ".5", "-1"] {
            assert!(malformed("BACKUP_CPUS", bad).is_some(), "{bad}");
        }
    }
}
