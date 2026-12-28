//! Memory for the workers. All of them together get at most half of the machine's, and
//! 2 GiB. Where that is enough for two of the largest, two run at once. On a smaller
//! machine two share it, and a file that needs more waits until it has everything.
use super::super::hold;
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, PoisonError},
    time::Duration,
};

/// The most that one worker is given, in MiB. Nothing the engines accept should need more.
const MOST: u64 = 1024;
/// What the engines take at the least, whatever the settings say.
pub(super) const LEAST: u64 = 128;
/// A file of this part of a worker's memory is given all there is right away. An Office
/// file is unpacked, parsed and written again.
const SWELLS: u64 = 16;
const MIB: u64 = 1 << 20;

pub(super) struct Places {
    /// What a worker gets next to another one, and what it gets alone.
    share: u64,
    most: u64,
    line: Mutex<Line>,
    freed: Condvar,
}

struct Line {
    /// Of two halves.
    free: u8,
    next: u64,
    waiting: VecDeque<u64>,
}

/// Memory that a worker may use until this is dropped.
pub(super) struct Place<'a> {
    places: &'a Places,
    halves: u8,
    /// In MiB.
    pub memory: u64,
}

impl Places {
    /// `total` is for all workers together, in MiB.
    pub(super) fn new(total: u64) -> Self {
        let total = total.clamp(LEAST, 2 * MOST);
        Self {
            share: total / 2,
            most: total.min(MOST),
            line: Mutex::new(Line {
                free: 2,
                next: 0,
                waiting: VecDeque::new(),
            }),
            freed: Condvar::new(),
        }
    }

    /// Whether files of so many bytes should have everything from the start.
    pub(super) fn large(&self, bytes: usize) -> bool {
        bytes as u64 > self.share * MIB / SWELLS
    }

    /// Waits for its turn, first come, first served, so that small files can't keep a
    /// large one waiting for ever. `None` if that takes too long.
    pub(super) fn take(&self, whole: bool, patience: Duration) -> Option<Place<'_>> {
        let (halves, memory) = if whole && self.most > self.share {
            (2, self.most)
        } else {
            (1, self.share)
        };
        let mut line = hold(&self.line);
        let ticket = line.next;
        line.next += 1;
        line.waiting.push_back(ticket);
        let ready = |line: &Line| line.waiting.front() == Some(&ticket) && line.free >= halves;
        let waited = self
            .freed
            .wait_timeout_while(line, patience, |line| !ready(line));
        let mut line = waited.unwrap_or_else(PoisonError::into_inner).0;
        let ready = ready(&line);
        line.waiting.retain(|other| *other != ticket);
        if ready {
            line.free -= halves;
        }
        drop(line);
        // The next one may be ready too, or was only behind this one.
        self.freed.notify_all();
        ready.then(|| Place {
            places: self,
            halves,
            memory,
        })
    }
}

impl Place<'_> {
    /// Whether waiting would give it more.
    pub(super) fn shared(&self) -> bool {
        self.memory < self.places.most
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        hold(&self.places.line).free += self.halves;
        self.places.freed.notify_all();
    }
}

/// Half of the machine's memory in MiB, or of what its container may use. Only Linux says
/// how much that is. Elsewhere a server is for development.
pub(in crate::files) fn half() -> u64 {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    let limits = [
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ];
    let limits = limits.into_iter().filter_map(read);
    let machine = read("/proc/meminfo");
    smallest(machine.as_deref(), limits).map_or(2 * MOST, |bytes| bytes / 2 / MIB)
}

/// In bytes. A container without a limit says `max` or a number beyond any machine.
fn smallest(machine: Option<&str>, limits: impl Iterator<Item = String>) -> Option<u64> {
    let total = machine.and_then(|text| {
        let line = text.lines().find_map(|line| line.strip_prefix("MemTotal:"));
        let kib: u64 = line?.trim().strip_suffix("kB")?.trim().parse().ok()?;
        kib.checked_mul(1024)
    });
    let limits = limits.filter_map(|text| text.trim().parse::<u64>().ok());
    limits.chain(total).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::ZERO;
    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn the_smaller_of_machine_and_container_counts() {
        let machine = "MemFree:  12 kB\nMemTotal:        2048000 kB\nBuffers: 1 kB\n";
        let of = |limits: &[&str]| {
            let limits = limits.iter().map(|text| (*text).to_owned());
            smallest(Some(machine), limits)
        };
        assert_eq!(of(&[]), Some(2_097_152_000));
        assert_eq!(of(&["max\n"]), Some(2_097_152_000));
        assert_eq!(of(&["9223372036854771712\n"]), Some(2_097_152_000));
        assert_eq!(of(&["max\n", "1073741824\n"]), Some(1_073_741_824));
        assert_eq!(smallest(None, std::iter::empty()), None);
    }

    #[test]
    fn a_large_machine_runs_two_of_any_size() {
        let places = Places::new(64 * 1024);
        assert!(!places.large(60 << 20));
        let one = places.take(true, NOW).unwrap();
        let two = places.take(true, NOW).unwrap();
        assert_eq!((one.memory, two.memory), (MOST, MOST));
        assert!(!one.shared());
        assert!(places.take(false, NOW).is_none());
        drop(one);
        assert!(places.take(false, NOW).is_some());
    }

    #[test]
    fn on_a_small_machine_a_large_file_waits_for_everything() {
        let places = Places::new(1000);
        assert!(places.large(40 << 20) && !places.large(1 << 20));
        let small = places.take(false, NOW).unwrap();
        assert_eq!((small.memory, small.shared()), (500, true));
        assert!(places.take(true, NOW).is_none());
        // Whoever gave up isn't in anybody's way.
        let other = places.take(false, NOW).unwrap();
        drop((small, other));

        let small = places.take(false, NOW).unwrap();
        std::thread::scope(|scope| {
            let large = scope.spawn(|| places.take(true, LONG).map(|place| place.memory));
            while hold(&places.line).waiting.is_empty() {
                std::thread::yield_now();
            }
            // Half is free, and still nobody goes before the one that waits.
            assert!(places.take(false, NOW).is_none());
            drop(small);
            assert_eq!(large.join().unwrap(), Some(1000));
        });
        assert_eq!(hold(&places.line).free, 2);
    }
}
