//! Memory, processor and network use, once a second.

use std::{
    collections::{HashMap, VecDeque},
    fs,
    time::Instant,
};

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

/// The processor time of the threads that encode video. libvpx's helpers carry
/// the name of the thread that started them. Linux only.
pub struct EncoderMeter {
    ticks: HashMap<String, u64>,
    read_at: Instant,
}

impl EncoderMeter {
    pub fn new() -> Self {
        let mut meter = Self {
            ticks: HashMap::new(),
            read_at: Instant::now(),
        };
        meter.read();
        meter
    }

    /// Percent of one core since the last read. `None` without such a thread.
    pub fn read(&mut self) -> Option<f32> {
        let now = Instant::now();
        let seconds = now.duration_since(self.read_at).as_secs_f32();
        self.read_at = now;
        let mut ticks = HashMap::new();
        for task in fs::read_dir("/proc/self/task").ok()?.flatten() {
            if let Ok(stat) = fs::read_to_string(task.path().join("stat"))
                && let Some(spent) = encoder_ticks(&stat)
            {
                ticks.insert(task.file_name().to_string_lossy().into_owned(), spent);
            }
        }
        let spent: u64 = ticks
            .iter()
            .map(|(id, now)| now.saturating_sub(self.ticks.get(id).copied().unwrap_or(0)))
            .sum();
        self.ticks = ticks;
        // The kernel counts a hundred ticks a second for programs.
        (!self.ticks.is_empty() && seconds > 0.0).then(|| spent as f32 / seconds)
    }
}

/// User and system time of one line of `/proc/<pid>/task/<tid>/stat`, if it is
/// a "VideoEncoderQueue" thread. Names are cut after 15 letters.
fn encoder_ticks(stat: &str) -> Option<u64> {
    let (name, rest) = stat.split_once('(')?.1.rsplit_once(')')?;
    if !name.starts_with("VideoEncoder") {
        return None;
    }
    let mut fields = rest.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some(user + system)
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
    /// The part of `cpu` that encodes video, where that can be told.
    pub encoder_cpu: Option<f32>,
    /// When the three counters below were read, in milliseconds. They change
    /// less often than once a second. 0 means not yet.
    pub counted_at: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// What the encoder made for the size that this case judges.
    pub layer_bytes: u64,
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
    pub mean_encoder_cpu: Option<f32>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// How long `bytes_in` and `bytes_out` took.
    pub counted_seconds: f64,
    /// Between two readings, which are three seconds apart.
    pub peak_mbps_in: f64,
    pub peak_mbps_out: f64,
    /// The rate of the judged size after [`WARM_UP`]. `None` if the run was too
    /// short to tell.
    pub layer_mbps: Option<f64>,
    /// Times the call stopped being live.
    pub interruptions: u32,
    pub pictures: u64,
    pub dropped: u64,
}

/// Seconds until the encoder should have found its rate.
pub const WARM_UP: u64 = 10;

impl Summary {
    pub fn mbps_in(&self) -> f64 {
        mbps(self.bytes_in, self.counted_seconds)
    }
    pub fn mbps_out(&self) -> f64 {
        mbps(self.bytes_out, self.counted_seconds)
    }
}

fn mbps(bytes: u64, seconds: f64) -> f64 {
    if seconds > 0.0 {
        bytes as f64 * 8.0 / 1e6 / seconds
    } else {
        0.0
    }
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
    let encoder: Vec<_> = rows.iter().filter_map(|row| row.encoder_cpu).collect();
    if !encoder.is_empty() {
        summary.mean_encoder_cpu = Some(encoder.iter().sum::<f32>() / encoder.len() as f32);
    }
    for pair in rows.windows(2) {
        summary.interruptions += u32::from(pair[0].live && !pair[1].live);
    }
    // Several rows can show the same reading.
    let mut readings: Vec<_> = rows.iter().filter(|row| row.counted_at > 0).collect();
    readings.dedup_by_key(|row| row.counted_at);
    let (mut layer_bytes, mut layer_seconds) = (0, 0.0);
    for pair in readings.windows(2) {
        let [a, b] = pair else { continue };
        let seconds = b.counted_at.saturating_sub(a.counted_at) as f64 / 1_000.0;
        let grown = |a: u64, b: u64| if b >= a { b - a } else { b };
        let (input, output) = (
            grown(a.bytes_in, b.bytes_in),
            grown(a.bytes_out, b.bytes_out),
        );
        summary.bytes_in += input;
        summary.bytes_out += output;
        summary.counted_seconds += seconds;
        summary.peak_mbps_in = summary.peak_mbps_in.max(mbps(input, seconds));
        summary.peak_mbps_out = summary.peak_mbps_out.max(mbps(output, seconds));
        if a.second >= first.second + WARM_UP {
            // A size that isn't sent any more reads 0 and must not add itself
            // again when it returns.
            if a.layer_bytes > 0 && b.layer_bytes > 0 {
                layer_bytes += grown(a.layer_bytes, b.layer_bytes);
            }
            layer_seconds += seconds;
        }
    }
    if layer_seconds >= 5.0 {
        summary.layer_mbps = Some(mbps(layer_bytes, layer_seconds));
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
            counted_at: (second + 1) * 1_000,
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
    fn rates_come_from_when_the_counters_were_read() {
        // A new reading every three seconds, at 1 Mbps, and one size at half that.
        let rows: Vec<_> = (0..=30)
            .map(|second| {
                let reading = second / 3 * 3;
                Row {
                    second,
                    counted_at: 5_000 + reading * 1_000,
                    bytes_in: reading * 125_000,
                    layer_bytes: 1 + reading * 62_500,
                    encoder_cpu: Some(20.0),
                    ..Row::default()
                }
            })
            .collect();
        let summary = summarise(&rows);
        assert!((summary.mbps_in() - 1.0).abs() < 0.001);
        assert!((summary.peak_mbps_in - 1.0).abs() < 0.001, "no burst");
        assert!((summary.layer_mbps.unwrap() - 0.5).abs() < 0.001);
        assert_eq!(summary.mean_encoder_cpu, Some(20.0));
        assert_eq!(summarise(&rows[..12]).layer_mbps, None, "too short to say");
    }

    #[test]
    fn only_encoder_threads_are_counted() {
        let line = |name| format!("12 ({name}) S 1 1 1 0 -1 4194304 5 0 0 0 30 12 0 0 20 0 9 0");
        assert_eq!(encoder_ticks(&line("VideoEncoderQue")), Some(42));
        assert_eq!(encoder_ticks(&line("aulora (voice)")), None);
        assert_eq!(encoder_ticks(""), None);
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
