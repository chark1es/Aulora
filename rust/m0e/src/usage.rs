//! Memory, processor and network use, once a second.

use std::{collections::VecDeque, fs};

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessesToUpdate, System};

pub struct ProcessMeter {
    system: System,
    pid: Pid,
}

impl ProcessMeter {
    pub fn new(pid: u32) -> Self {
        let mut meter = Self {
            system: System::new(),
            pid: Pid::from_u32(pid),
        };
        meter.read();
        meter
    }

    /// Resident bytes, and percent of one core since the last read.
    pub fn read(&mut self) -> Option<(u64, f32)> {
        self.system
            .refresh_processes(ProcessesToUpdate::Some(&[self.pid]), true);
        let process = self.system.process(self.pid)?;
        Some((process.memory(), process.cpu_usage()))
    }
}

/// Bytes in and out of one network interface since it came up. Linux only,
/// which is where the server runs.
pub fn interface_bytes(name: &str) -> Option<(u64, u64)> {
    parse_interface(&fs::read_to_string("/proc/net/dev").ok()?, name)
}

fn parse_interface(table: &str, name: &str) -> Option<(u64, u64)> {
    let line = table
        .lines()
        .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .map(|field| field.parse().unwrap_or(0))
        .collect();
    Some((*fields.first()?, *fields.get(8)?))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub second: u64,
    pub memory: u64,
    pub cpu: f32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub live: bool,
    pub pictures: u64,
    pub dropped: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub seconds: u64,
    pub peak_memory: u64,
    /// From minute 5 to the end. `None` for a run too short to say.
    pub growth_after_minute_5: Option<i64>,
    pub mean_cpu: f32,
    /// The busiest 60 seconds in a row, or the whole of a shorter run.
    pub busiest_minute_cpu: f32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub peak_mbps_in: f64,
    pub peak_mbps_out: f64,
    /// Times the call stopped being live.
    pub interruptions: u32,
    pub pictures: u64,
    pub dropped: u64,
}

pub fn summarise(rows: &[Row]) -> Summary {
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Summary::default();
    };
    let mut window = VecDeque::new();
    let mut busiest = 0.0_f32;
    for row in rows {
        window.push_back(row.cpu);
        if window.len() > 60 {
            window.pop_front();
        }
        if window.len() == rows.len().min(60) {
            busiest = busiest.max(window.iter().sum::<f32>() / window.len() as f32);
        }
    }
    // Counters start over with a new connection, so only growth counts.
    let mut summary = Summary {
        seconds: last.second - first.second,
        peak_memory: rows.iter().map(|row| row.memory).max().unwrap_or(0),
        growth_after_minute_5: rows
            .iter()
            .find(|row| row.second >= 300)
            .filter(|row| last.second > row.second)
            .map(|row| last.memory as i64 - row.memory as i64),
        mean_cpu: rows.iter().map(|row| row.cpu).sum::<f32>() / rows.len() as f32,
        busiest_minute_cpu: busiest,
        pictures: last.pictures,
        dropped: last.dropped,
        ..Summary::default()
    };
    for pair in rows.windows(2) {
        let [a, b] = pair else { continue };
        let seconds = (b.second - a.second).max(1) as f64;
        let grown = |a: u64, b: u64| if b >= a { b - a } else { b };
        let (input, output) = (
            grown(a.bytes_in, b.bytes_in),
            grown(a.bytes_out, b.bytes_out),
        );
        summary.bytes_in += input;
        summary.bytes_out += output;
        let mbps = |bytes: u64| bytes as f64 * 8.0 / 1e6 / seconds;
        summary.peak_mbps_in = summary.peak_mbps_in.max(mbps(input));
        summary.peak_mbps_out = summary.peak_mbps_out.max(mbps(output));
        summary.interruptions += u32::from(a.live && !b.live);
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_counters_are_read_by_name() {
        let table = "Inter-|   Receive  |  Transmit\n\
                     face |bytes packets errs drop fifo frame compressed multicast|bytes\n\
                     lo: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n  \
                     eth0: 5 1 0 0 0 0 0 0 7 1 0 0 0 0 0 0\n";
        assert_eq!(parse_interface(table, "eth0"), Some((5, 7)));
        assert_eq!(parse_interface(table, "lo"), Some((100, 200)));
        assert_eq!(parse_interface(table, "eth"), None);
    }

    #[test]
    fn a_reconnect_neither_loses_nor_invents_traffic() {
        let row = |second, bytes_in, live| Row {
            second,
            bytes_in,
            live,
            cpu: 50.0,
            memory: 100 + second,
            ..Row::default()
        };
        let rows = [
            row(0, 1_000, true),
            row(1, 3_000, true),
            row(2, 3_000, false),
            row(3, 500, true),
        ];
        let summary = summarise(&rows);
        assert_eq!(summary.bytes_in, 2_500);
        assert_eq!(summary.interruptions, 1);
        assert_eq!(summary.mean_cpu, 50.0);
        assert_eq!(summary.growth_after_minute_5, None, "too short to say");
        assert_eq!(summary.peak_memory, 103);
        assert_eq!(summarise(&[]), Summary::default());
    }

    #[test]
    fn memory_growth_and_the_busiest_minute_come_from_long_runs() {
        let rows: Vec<_> = (0..=1_800)
            .map(|second| Row {
                second,
                memory: 1_000 + second,
                cpu: if (600..660).contains(&second) {
                    90.0
                } else {
                    10.0
                },
                live: true,
                ..Row::default()
            })
            .collect();
        let summary = summarise(&rows);
        assert_eq!(summary.growth_after_minute_5, Some(1_500));
        assert!((summary.busiest_minute_cpu - 90.0).abs() < 0.1);
    }
}
