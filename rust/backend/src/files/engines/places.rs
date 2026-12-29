//! Memory for the processes that open files. All of them together get at most half of the
//! machine's, and 2 GiB. Where that is enough for two of the largest, two run at once. On a
//! smaller machine two share it, and a file that needs more waits until it has everything.
//!
//! The engines give theirs back after each request. A process that draws pages keeps its own
//! while its file is open, and gives it back early if somebody waits.
use super::super::hold;
use crate::Env;
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// The most that one worker is given, in MiB. Nothing the engines accept should need more.
const MOST: u64 = 1024;
/// What the engines take at the least, whatever the settings say.
pub(super) const LEAST: u64 = 128;
/// A file of this part of a worker's memory is given all there is right away. An Office
/// file is unpacked, parsed and written again.
const SWELLS: u64 = 16;
const MIB: u64 = 1 << 20;
/// How soon somebody who waits asks again for what isn't used.
const ASK: Duration = Duration::from_millis(500);

pub(in crate::files) struct Places {
    /// All of it, what a worker gets next to another one, and what it gets alone. In MiB.
    total: u64,
    share: u64,
    most: u64,
    line: Mutex<Line>,
    freed: Condvar,
    /// Ends processes that have memory and do nothing.
    lent: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

struct Line {
    /// In MiB.
    free: u64,
    next: u64,
    waiting: VecDeque<u64>,
}

/// Memory that a process may use until this is dropped.
pub(in crate::files) struct Place {
    places: Arc<Places>,
    /// In MiB.
    pub memory: u64,
}

impl Places {
    /// What `DOCUMENT_MEMORY_MB` says, or half of the machine's.
    pub(in crate::files) fn of(env: &Env) -> Arc<Self> {
        let said = env.get("DOCUMENT_MEMORY_MB");
        let said = said.and_then(|value| value.parse().ok());
        Self::new(said.unwrap_or_else(half))
    }

    /// `total` is for all processes together, in MiB.
    pub(in crate::files) fn new(total: u64) -> Arc<Self> {
        let total = total.clamp(LEAST, 2 * MOST);
        Arc::new(Self {
            total,
            share: total / 2,
            most: total.min(MOST),
            line: Mutex::new(Line {
                free: total,
                next: 0,
                waiting: VecDeque::new(),
            }),
            freed: Condvar::new(),
            lent: OnceLock::new(),
        })
    }

    /// Whether files of so many bytes should have everything from the start.
    pub(super) fn large(&self, bytes: usize) -> bool {
        bytes as u64 > self.share * MIB / SWELLS
    }

    /// A place for a worker. `None` if that takes too long.
    pub(super) fn take(self: &Arc<Self>, whole: bool, patience: Duration) -> Option<Place> {
        self.wait(if whole { self.most } else { self.share }, patience)
    }

    /// A place for a process that takes this much, or everything if there is less.
    pub(in crate::files) fn take_some(
        self: &Arc<Self>,
        memory: u64,
        patience: Duration,
    ) -> Option<Place> {
        self.wait(memory.min(self.total), patience)
    }

    /// `end` ends every process that has a place here and does nothing. It is called on the
    /// thread of whoever waits, and may take a moment.
    pub(in crate::files) fn lend(&self, end: Box<dyn Fn() + Send + Sync>) {
        let _ = self.lent.set(end);
    }

    /// Whether somebody waits. Whoever has a place and nothing to do then gives it back.
    pub(in crate::files) fn is_wanted(&self) -> bool {
        !hold(&self.line).waiting.is_empty()
    }

    /// Waits for its turn, first come, first served, so that small files can't keep a
    /// large one waiting for ever.
    fn wait(self: &Arc<Self>, memory: u64, patience: Duration) -> Option<Place> {
        let until = Instant::now() + patience;
        let mut line = hold(&self.line);
        let ticket = line.next;
        line.next += 1;
        line.waiting.push_back(ticket);
        let ready = |line: &Line| line.waiting.front() == Some(&ticket) && line.free >= memory;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if ready(&line) || left.is_zero() {
                break;
            }
            if let Some(end) = self.lent.get() {
                // Whoever gives something back needs this lock.
                drop(line);
                end();
                line = hold(&self.line);
            }
            let waited = self
                .freed
                .wait_timeout_while(line, left.min(ASK), |line| !ready(line));
            line = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let ready = ready(&line);
        line.waiting.retain(|other| *other != ticket);
        if ready {
            line.free -= memory;
        }
        drop(line);
        // The next one may be ready too, or was only behind this one.
        self.freed.notify_all();
        ready.then(|| Place {
            places: self.clone(),
            memory,
        })
    }
}

impl Place {
    /// Whether waiting would give it more.
    pub(super) fn shared(&self) -> bool {
        self.memory < self.places.most
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        hold(&self.places.line).free += self.memory;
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
        assert_eq!(hold(&places.line).free, 1000);
    }

    /// A small server with a page open beside the editors. Together they never have more than
    /// the setting says.
    #[test]
    fn a_page_that_nobody_looks_at_makes_room_for_an_editor() {
        let places = Places::new(1000);
        let open = Arc::new(Mutex::new(places.take_some(300, NOW)));
        assert_eq!(hold(&places.line).free, 700);
        let own = open.clone();
        places.lend(Box::new(move || drop(hold(&own).take())));
        let first = places.take(false, LONG).unwrap();
        assert!(hold(&open).is_some(), "there is room for both");
        assert!(!places.is_wanted());
        // A second editor has none beside the page, and a page none beside two editors.
        let second = places.take(false, LONG).unwrap();
        assert!(hold(&open).is_none());
        assert_eq!((first.memory, second.memory), (500, 500));
        assert!(places.take_some(300, NOW).is_none());
        drop(first);
        assert_eq!(places.take_some(300, NOW).unwrap().memory, 300);
        // One that needs more than there is gets everything.
        drop(second);
        assert_eq!(Places::new(128).take_some(300, NOW).unwrap().memory, 128);
        assert_eq!(hold(&places.line).free, 1000);
    }
}
