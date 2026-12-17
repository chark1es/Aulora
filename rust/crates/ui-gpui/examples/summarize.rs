//! Reduce --trace stderr or replay a numeric CSV. Never copy arbitrary log lines.
use std::{
    collections::BTreeMap,
    io::{self, BufRead},
};

const ARCHIVE: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation";

const ANCHORED: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags";

const WITHOUT_BUILD: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags,capture_start_ns,wp_version";

const HEADER: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags,capture_start_ns,wp_version,debug_assertions";
const MAX_LEAD_PERIODS: u64 = 4;

#[derive(Clone, Copy)]
struct Presented {
    ns: u64,
    seq: u64,
    period: u64,
}

struct Grid {
    start: Option<u64>,
    target: f64,
    tolerance: f64,
    period: Option<u64>,
    previous: Option<(u64, u64)>,
    sequence: Option<(u64, u64)>,
}

impl Grid {
    fn new(target: f64, tolerance: f64) -> Self {
        assert!((1.0..=1000.).contains(&target) && (0.0..target).contains(&tolerance));
        Self {
            start: None,
            target,
            tolerance,
            period: None,
            previous: None,
            sequence: None,
        }
    }
    fn slot(&mut self, p: Presented) -> u64 {
        let hz = 1e9 / p.period as f64;
        assert!(
            (hz - self.target).abs() <= self.tolerance,
            "unexpected refresh {hz} Hz"
        );
        let period = *self.period.get_or_insert(p.period);
        assert!(period.abs_diff(p.period) <= 1, "fixed refresh required");
        let mut slot = 0;
        if let Some((ns, last)) = self.previous {
            let delta = p.ns.checked_sub(ns).expect("non-monotonic timestamp");
            slot = last + (delta + period / 2) / period;
        } else if let Some(start) = self.start {
            // Half-open slots start at capture, before any display feedback.
            slot =
                p.ns.checked_sub(start)
                    .expect("presentation before capture")
                    / period;
        }
        if p.seq != 0 {
            if let Some((seq, first)) = self.sequence {
                slot = first + p.seq.checked_sub(seq).expect("refresh counter reset");
            } else {
                self.sequence = Some((p.seq, slot));
            }
        }
        self.previous = Some((p.ns, slot));
        slot
    }
    // Fit the physical period between the first and final displayed refresh.
    // Check every timestamp against that line, including sequence-free traces.
    fn validate(&self, hits: &[(u64, u64)]) {
        let (first, phase) = hits[0];
        let (last, end) = *hits.last().unwrap();
        assert!(last > first, "no refresh span");
        let fitted = (end - phase) as f64 / (last - first) as f64;
        let nominal = self.period.unwrap() as f64;
        let residual = hits
            .iter()
            .map(|&(i, t)| ((t - phase) as f64 - fitted * (i - first) as f64).abs())
            .fold(0., f64::max);
        eprintln!("phase_ns={phase} fitted_period_ns={fitted:.3} max_residual_ns={residual:.0}");
        assert!(
            (fitted / nominal - 1.).abs() <= 0.001 && residual <= nominal * 0.25,
            "capture-error,refresh drift or ambiguous phase"
        );
    }
    fn count(&self, seconds: u64) -> usize {
        (seconds as f64 * self.target).round() as usize
    }
}

#[path = "summarize/records.rs"]
mod records;
use records::unsigned_number;
#[cfg(test)]
use records::{Record, parse_record};

#[derive(Default, PartialEq)]
enum Format {
    #[default]
    Raw,
    Current,
    WithoutBuild,
    Legacy,
    Archived,
    Anchored,
}

#[derive(Default)]
struct Capture {
    format: Format,
    render: BTreeMap<usize, f64>,
    submit: BTreeMap<usize, u64>,
    feedback: BTreeMap<usize, Option<Presented>>,
    saved: BTreeMap<usize, String>,
    version: Option<u32>,
    debug_assertions: Option<bool>,
    metadata_error: bool,
    flags: BTreeMap<usize, u32>,
    outputs: BTreeMap<usize, u32>,
    clock: Option<u32>,
    seconds: Option<u64>,
    frames: Option<usize>,
    reported_p95: Option<f64>,
}

fn render_p95(times: &mut [f64]) -> f64 {
    let rank = (95 * times.len()).div_ceil(100);
    *times.select_nth_unstable_by(rank - 1, f64::total_cmp).1
}

impl Capture {
    fn duration(&self, required_seconds: Option<u64>) -> u64 {
        let seconds = self.seconds.expect("incomplete trace");
        assert!(matches!(seconds, 10 | 300));
        if let Some(required) = required_seconds
            && required != seconds
        {
            eprintln!("capture-error,expected {required}s trace, received {seconds}s");
            std::process::exit(1);
        }
        assert!(
            self.format == Format::Legacy || self.frames == Some(self.render.len()),
            "incomplete frame count"
        );
        assert!(
            !self.render.is_empty() && self.render.keys().copied().eq(0..self.render.len()),
            "missing render samples"
        );
        assert!(
            self.render.keys().eq(self.feedback.keys()),
            "missing presentation feedback"
        );
        assert!(
            self.format == Format::Legacy || self.render.keys().eq(self.submit.keys()),
            "missing submissions"
        );
        assert!(
            self.submit.values().is_sorted_by(|a, b| a < b),
            "capture-error,non-monotonic submission timestamps"
        );
        assert!(
            self.render.values().all(|ms| ms.is_finite() && *ms > 0.),
            "capture-error,invalid render duration"
        );
        seconds
    }

    fn check_intervals(&self) {
        // Trace::tick starts frame zero after Presentation::new sets the
        // epoch, but *before* reading capture-start. A preemption between
        // those reads is part of the sample. Later paints start after the
        // previous synchronous submit, even if its feedback is a discard.
        let mut previous = 0;
        for (&id, &ns) in &self.submit {
            let interval_ms = (ns - previous) as f64 / 1e6;
            // Instant is MONOTONIC. For RAW allow the preflight's remaining
            // 1 ms correction plus the same 500 ppm drift as the tail.
            let slew_ms = if self.clock == Some(4) {
                1. + interval_ms / 2_000.
            } else {
                0.
            };
            assert!(
                self.render[&id] <= interval_ms + 0.5 + slew_ms,
                "capture-error,render exceeds submission interval at frame {id}"
            );
            previous = ns;
        }
    }

    fn window_frames(&self, grid: &Grid, seconds: u64) -> usize {
        // Historical diagnostics lack a capture start and use all tagged frames.
        if self.historical() {
            return self.render.len();
        }
        let start = grid.start.expect("capture-error,missing capture start");
        // Trace::tick tags renders through a two-second tail, then allows
        // one second for callbacks. A final in-flight render can cross the cutoff.
        let duration = seconds * 1_000_000_000;
        let tail = duration + 2_000_000_000;
        let drain = tail + 1_000_000_000;
        assert!(self.submit[&0] >= start, "submission before capture");
        self.check_intervals();
        // Submissions increase in frame ID order, including discards.
        let window_frames = self
            .submit
            .values()
            .take_while(|&&ns| ns - start < duration)
            .count();
        assert!(
            window_frames > 0,
            "capture-error,no submissions in measurement window"
        );
        // Instant uses CLOCK_MONOTONIC on Linux. A compositor using
        // CLOCK_MONOTONIC_RAW can drift relative to the tagging cutoff.
        let slack = if self.clock == Some(4) {
            // Two target periods plus 500 ppm over the full tagging interval.
            (2e9 / grid.target).ceil() as u64 + tail / 2_000
        } else {
            0
        };
        let last = self.render.len() - 1;
        assert!(
            (duration..=drain).contains(&(self.submit[&last] - start))
                && (last == 0 || self.submit[&(last - 1)] - start <= tail + slack)
                && self
                    .feedback
                    .values()
                    .flatten()
                    .all(|p| p.ns.saturating_sub(start) <= drain),
            "capture-error,timestamps outside capture duration"
        );
        window_frames
    }
    fn historical(&self) -> bool {
        matches!(
            self.format,
            Format::Archived | Format::Legacy | Format::Anchored
        )
    }

    fn check_metadata(&self, allow_diagnostic: bool) {
        let mut diagnostic = self.historical() || self.metadata_error;
        assert!(
            self.clock.is_some() || (self.flags.is_empty() && self.outputs.is_empty()),
            "missing Wayland clock"
        );
        assert!(
            self.flags
                .keys()
                .chain(self.outputs.keys())
                .all(|id| self.feedback.contains_key(id)),
            "orphan Wayland metadata"
        );
        if self.clock.is_some() || self.version.is_some() {
            diagnostic |= self.version != Some(2) || !matches!(self.clock, Some(1 | 4));
            // WP_PRESENTATION_FEEDBACK_KIND bits 0..3 = vsync, hw_clock,
            // hw_completion and zero_copy. Require the first three for scanout.
            diagnostic |= self
                .feedback
                .iter()
                .any(|(id, p)| p.is_some() != self.flags.contains_key(id));
            assert!(
                self.outputs
                    .values()
                    .all(|o| Some(o) == self.outputs.values().next()),
                "output changed"
            );
            diagnostic |= self
                .flags
                .iter()
                .any(|(id, bits)| bits & 7 != 7 || self.outputs.get(id).copied().unwrap_or(0) == 0);
        }
        if diagnostic && !allow_diagnostic {
            eprintln!("capture-error,non-qualifying presentation metadata (requires --diagnostic)");
            std::process::exit(1);
        }
        if diagnostic || allow_diagnostic {
            eprintln!("DIAGNOSTIC ONLY");
        }
    }

    fn percentiles(&self, window_frames: usize) -> (f64, f64) {
        let mut times: Vec<_> = self.render.values().copied().collect();
        // Select within the measured prefix before permuting the full sample.
        let gate_p95 = render_p95(&mut times[..window_frames]);
        let app_p95 = render_p95(&mut times);
        if let Some(reported) = self.reported_p95 {
            // Trace prints the summary to 0.001 ms. Allow either rounding at
            // a half unit, including floating-point error at that boundary.
            assert!(
                (reported - app_p95).abs() <= 0.0005 + f64::EPSILON * app_p95,
                "capture-error,reported p95 disagrees with render samples"
            );
        }
        (gate_p95, app_p95)
    }
    fn index(&self, grid: &mut Grid, hits: &[(u64, u64)], p: Presented) -> u64 {
        if self.format == Format::Legacy {
            // Archived CSVs used an exact rate, before period/sequence logging.
            (p.ns as f64 * grid.target / 1e9).floor() as u64
        } else if self.format == Format::Archived {
            p.ns / p.period
        } else {
            let slot = grid.slot(p);
            if self.format == Format::Anchored && p.seq == 0 && !hits.is_empty() {
                // Software callbacks need not lie on a physical grid. Show
                // nominal elapsed slots only, explicitly diagnostic.
                (p.ns - hits[0].1 + p.period / 2) / p.period
            } else {
                slot
            }
        }
    }

    fn write_row(&self, grid: &Grid, id: usize, ms: f64, fields: &str, seconds: u64) {
        let mut meta = if self.format == Format::Archived {
            String::new()
        } else {
            format!(
                ",{},{},{}",
                self.clock.map(|v| v.to_string()).unwrap_or_default(),
                self.outputs
                    .get(&id)
                    .map(u32::to_string)
                    .unwrap_or_default(),
                self.flags.get(&id).map(u32::to_string).unwrap_or_default()
            )
        };
        if self.format != Format::Archived && self.format != Format::Anchored {
            meta.push_str(&format!(
                ",{},{},{}",
                grid.start.unwrap(),
                self.version.map(|v| v.to_string()).unwrap_or_default(),
                self.debug_assertions
                    .map(|v| u8::from(v).to_string())
                    .unwrap_or_default()
            ));
        }
        println!(
            "{id},{ms},{},{fields},{seconds},{},1,1{meta}",
            self.submit[&id],
            self.render.len()
        );
    }
    fn presentations(&self, grid: &mut Grid, seconds: u64) -> Vec<(u64, u64)> {
        let mut hits: Vec<(u64, u64)> = Vec::new();
        let header = if self.format == Format::Archived {
            ARCHIVE
        } else if self.format == Format::Anchored {
            ANCHORED
        } else {
            HEADER
        };
        if self.format != Format::Legacy {
            println!("{header}");
        }
        for (&id, &ms) in &self.render {
            let mut fields = String::from(",,,");
            let mut slot = String::new();
            if let Some(p) = self.feedback[&id] {
                assert!(
                    self.format == Format::Legacy || p.ns >= self.submit[&id],
                    "presentation precedes submit {id}"
                );
                let index = self.index(grid, &hits, p);
                assert!(
                    hits.last().is_none_or(|last| last.0 <= index),
                    "non-monotonic presentation"
                );
                hits.push((index, p.ns));
                slot = index.to_string();
                fields = format!("{},{},{},{}", p.ns, p.seq, p.period, index);
            }
            if let Some(expected) = self.saved.get(&id) {
                assert_eq!(*expected, slot);
            }
            if self.format != Format::Legacy {
                self.write_row(grid, id, ms, &fields, seconds);
            }
        }
        assert!(!hits.is_empty(), "no presentations");
        hits
    }

    fn check_pause(&self, hits: &[(u64, u64)]) {
        let before = self.feedback[&119].expect("missing pre-pause frame");
        let after = self.feedback[&120].expect("missing post-pause frame");
        assert!(
            after.ns >= before.ns + 90_000_000 && self.render[&120] >= 99.,
            "missing calibration pause"
        );
        if self.format != Format::Archived {
            let before_slot = self
                .feedback
                .range(..119)
                .filter(|(_, p)| p.is_some())
                .count();
            assert!(
                hits[before_slot + 1].0 >= hits[before_slot].0 + 3,
                "missing multi-refresh gap"
            );
        }
        eprintln!(
            "Calibration pause between frames 119 and 120: {} ns",
            after.ns - before.ns
        );
    }
}

fn coverage(
    grid: &Grid,
    seconds: u64,
    hits: Vec<(u64, u64)>,
    format: &Format,
) -> (Vec<bool>, bool) {
    let mut seen = vec![false; grid.count(seconds)];
    let mut late = false;
    if !matches!(format, Format::Legacy | Format::Archived) {
        grid.validate(&hits);
        assert!(
            hits.last().unwrap().0 >= seen.len() as u64,
            "insufficient trailing feedback"
        );
        if let Some(start) = grid.start {
            let period = grid.period.unwrap();
            late = hits[0].1 - start > MAX_LEAD_PERIODS * period;
        }
    }
    for (hit, _) in hits {
        if let Some(s) = seen.get_mut(hit as usize) {
            *s = true;
        }
    }
    (seen, late)
}

fn report(seen: &[bool], app_p95: f64, total: usize) -> (usize, usize) {
    let misses = seen.iter().filter(|hit| !**hit).count();
    let lead = seen.iter().take_while(|hit| !**hit).count();
    let gaps: Vec<_> = seen[lead..].split(|hit| *hit).map(<[bool]>::len).collect();
    let longest = *gaps.iter().max().unwrap();
    eprintln!(
        "{} frames, app p95 {app_p95} ms, {misses}/{} misses, longest gap {longest}, {} gaps of two or more, {lead} lead-in misses",
        total,
        seen.len(),
        gaps.iter().filter(|&&n| n >= 2).count()
    );
    (misses, longest)
}

fn verdict(
    seconds: u64,
    gate_p95: f64,
    misses: usize,
    longest: usize,
    late: bool,
    allow_diagnostic: bool,
) {
    // Calibration deliberately stalls at frame 120. The performance limits
    // apply to five-minute traces, including replays of their saved CSVs.
    let mut failed = false;
    if seconds == 300 {
        for (breached, reason) in [
            (gate_p95 > 16.7, "render p95 exceeds 16.7 ms"),
            (misses > 90, "more than 90 missed refreshes"),
            (longest >= 2, "consecutive misses after first display"),
        ] {
            if breached {
                eprintln!("qualification-failed,{reason}");
                failed = true;
            }
        }
    }
    if late {
        eprintln!("capture-error,first display exceeds {MAX_LEAD_PERIODS} periods");
        failed = true;
    }
    if allow_diagnostic {
        std::process::exit(2);
    }
    if failed {
        std::process::exit(1);
    }
    if seconds == 300 {
        eprintln!("qualification-passed,300s");
    }
}

fn main() {
    let (options, args): (Vec<_>, Vec<_>) =
        // Parse a local calculation mode and two numeric inputs.
        // nosemgrep: rust.lang.security.args.args
        std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let mode = options.first().map(String::as_str);
    let required_seconds = match (options.len(), mode, args.len()) {
        (1, Some("--qualify"), 2) => Some(300),
        (1, Some("--calibration"), 2) => Some(10),
        (1, Some("--diagnostic"), 2) => None,
        _ => {
            eprintln!(
                "usage: summarize (--qualify | --calibration | --diagnostic) TARGET_HZ TOLERANCE_HZ"
            );
            std::process::exit(1);
        }
    };
    let allow_diagnostic = required_seconds.is_none();
    let mut grid = Grid::new(
        unsigned_number(&args[0]).unwrap(),
        unsigned_number(&args[1]).unwrap(),
    );
    let mut capture = Capture::default();
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = line.unwrap();
        capture.read(&mut grid, index, &line);
    }
    if capture.format == Format::WithoutBuild && !allow_diagnostic {
        eprintln!("capture-error,legacy CSV has no build report (requires --diagnostic)");
        std::process::exit(1);
    }
    if required_seconds == Some(300) && capture.debug_assertions != Some(false) {
        eprintln!("capture-error,qualification requires build,debug_assertions=0");
        std::process::exit(1);
    }
    let seconds = capture.duration(required_seconds);
    let window_frames = capture.window_frames(&grid, seconds);
    capture.check_metadata(allow_diagnostic);
    let (gate_p95, app_p95) = capture.percentiles(window_frames);
    let hits = capture.presentations(&mut grid, seconds);
    if seconds == 10 {
        capture.check_pause(&hits);
    }
    let (seen, late) = coverage(&grid, seconds, hits, &capture.format);
    let (misses, longest) = report(&seen, app_p95, capture.render.len());
    if grid.start.is_some() {
        eprintln!("{window_frames} measured frames, gate p95 {gate_p95} ms");
    }
    verdict(seconds, gate_p95, misses, longest, late, allow_diagnostic);
}

#[cfg(test)]
#[path = "summarize/tests.rs"]
mod tests;
