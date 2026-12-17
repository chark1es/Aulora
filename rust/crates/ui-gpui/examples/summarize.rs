//! Reduce --trace stderr or replay a numeric CSV. Never copy arbitrary log lines.
use std::{
    collections::BTreeMap,
    io::{self, BufRead},
};

const ARCHIVE: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation";

const ANCHORED: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags";

const HEADER: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags,capture_start_ns,wp_version";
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

// Keep in sync with RECORD_SPACE in presentmon.py. LF already ends a record.
fn record_space(c: char) -> bool {
    matches!(c,
        '\u{09}'..='\u{0d}' | '\u{1c}'..='\u{20}' | '\u{85}' | '\u{a0}' |
        '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' |
        '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

// Recognize malformed copies of reserved records even when another log
// contributes a well-formed copy. Only the exact raw syntax is accepted.
fn reserved_record(line: &str) -> bool {
    let normalized = line
        .split(record_space)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    [
        "qpc",
        "dxgi",
        "capture-error",
        "capture-start",
        "present", // Includes the presentation clock declaration.
        "wp_presentation",
        "flags",
        "output",
        "render",
        "submit",
        "discard",
        "frame,",
    ]
    .iter()
    .any(|prefix| normalized.starts_with(prefix))
        || ["10s", "10 s", "300s", "300 s"].iter().any(|prefix| {
            normalized
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '·']))
        })
        || normalized.contains("app render samples")
        || normalized.split_once(',').is_some_and(|(id, rest)| {
            let id = id.trim_matches(' ');
            rest.matches(',').count() >= 2
                && id.chars().any(char::is_numeric)
                && id.chars().all(|c| c.is_numeric() || "+-._e".contains(c))
        })
}

// Check the original spelling before conversion, including in CSV replays.
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn unsigned(s: &str) -> bool {
    digits(s) && (s == "0" || !s.starts_with('0'))
}

fn integer<T: std::str::FromStr>(s: &str) -> Option<T> {
    if !unsigned(s) {
        return None;
    }
    s.parse().ok()
}

fn unsigned_number(s: &str) -> Option<f64> {
    let valid = match s.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => unsigned(s),
    };
    if !valid {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_summary(line: &str) -> Option<(u64, usize, f64)> {
    let (duration, rest) = line.split_once("s · ")?;
    let seconds = match duration {
        "10" => 10,
        "300" => 300,
        _ => return None,
    };
    let (count, p95) = rest.split_once(" app render samples · p95 ")?;
    let p95 = p95.strip_suffix(" ms")?;
    Some((seconds, integer(count)?, unsigned_number(p95)?))
}

enum Record {
    Diagnostic,
    Qpc,
    Dxgi,
    Summary(u64, usize, f64),
    Clock(u32),
    Version(u32),
    Start(u64),
    Flags(usize, u32),
    Output(usize, u32),
    Render(usize, f64),
    Submit(usize, u64),
    Present(usize, Presented),
    Discard(usize),
}

// Keep raw syntax in sync with record_kind in presentmon.py. Validate even
// Windows-only fields that are not used in the reduction.
fn parse_record(line: &str) -> Option<Record> {
    if let Some((seconds, count, p95)) = parse_summary(line) {
        return Some(Record::Summary(seconds, count, p95));
    }
    if let Some(value) = line.strip_prefix("presentation clock ") {
        return Some(Record::Clock(integer(value)?));
    }
    if let Some(value) = line.strip_prefix("wp_presentation version ") {
        return Some(Record::Version(integer(value)?));
    }
    Some(match line.split(',').collect::<Vec<_>>().as_slice() {
        ["qpc", pid, epoch, frequency, period] => {
            integer::<u32>(pid)?;
            integer::<u64>(epoch)?;
            integer::<u64>(frequency)?;
            integer::<u64>(period)?;
            Record::Qpc
        }
        ["dxgi", count, refresh, time] => {
            integer::<u32>(count)?;
            integer::<u32>(refresh)?;
            integer::<u64>(time)?;
            Record::Dxgi
        }
        ["capture-start", ns] => Record::Start(integer(ns)?),
        ["flags", id, bits] => Record::Flags(integer(id)?, integer(bits)?),
        ["output", id, output] => Record::Output(integer(id)?, integer(output)?),
        ["render", id, ms] => Record::Render(integer(id)?, unsigned_number(ms)?),
        ["submit", id, ns] => Record::Submit(integer(id)?, integer(ns)?),
        ["present", id, ns, seq, period] => Record::Present(
            integer(id)?,
            Presented {
                ns: integer(ns)?,
                seq: integer(seq)?,
                period: integer(period)?,
            },
        ),
        ["discard", id] => Record::Discard(integer(id)?),
        _ if reserved_record(line) => return None,
        _ => Record::Diagnostic,
    })
}

fn render_p95(times: &mut [f64]) -> f64 {
    let rank = (95 * times.len()).div_ceil(100);
    *times.select_nth_unstable_by(rank - 1, f64::total_cmp).1
}

fn main() {
    let (options, args): (Vec<_>, Vec<_>) =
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
    let mut render = BTreeMap::<usize, f64>::new();
    let mut submit = BTreeMap::<usize, u64>::new();
    let mut feedback = BTreeMap::<usize, Option<Presented>>::new();
    let mut saved = BTreeMap::new();
    let mut csv = false;
    let mut archived = false;
    let mut anchored = false;
    let mut version = None;
    let mut metadata_error = false;
    let mut flags = BTreeMap::<usize, u32>::new();
    let mut outputs = BTreeMap::<usize, u32>::new();
    let mut clock = None;

    let mut legacy = false;
    let mut seconds = None;
    let mut frames = None;
    let mut reported_p95 = None;
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = line.unwrap();
        // A CSV has one header followed exclusively by numeric frame rows.
        // Never merge raw declarations with metadata from a replay.
        if csv || legacy {
            assert!(
                line.starts_with(|c: char| c.is_ascii_digit()),
                "invalid evidence row"
            );
        }
        if line == "frame,render_ms,present_ns,refresh_index" {
            assert_eq!(index, 0, "unexpected legacy header");
            legacy = true;
            seconds = Some(300);
            eprintln!("Legacy diagnostic only. Assuming target rate and no submission timestamps.");
            continue;
        }
        if line == HEADER || line == ARCHIVE || line == ANCHORED {
            assert_eq!(index, 0, "unexpected CSV header");
            anchored = line == ANCHORED;
            archived = line == ARCHIVE;
            csv = true;
            continue;
        }
        if !csv && !legacy {
            if line.starts_with("capture-error") {
                // Only the two producer diagnostics are recoverable in diagnostic mode.
                if [
                    "capture-error,Wayland missing output,",
                    "capture-error,Wayland missing vsync or hardware flags,",
                ]
                .iter()
                .any(|p| line.strip_prefix(p).and_then(integer::<usize>).is_some())
                {
                    metadata_error = true;
                    continue;
                }
                eprintln!("{line}");
                std::process::exit(1);
            }
            match parse_record(&line) {
                Some(Record::Diagnostic | Record::Qpc | Record::Dxgi) => {}
                Some(Record::Summary(duration, count, p95)) => {
                    assert!(
                        seconds.replace(duration).is_none(),
                        "duplicate trace summary"
                    );
                    frames = Some(count);
                    reported_p95 = Some(p95);
                }
                Some(Record::Clock(value)) => assert!(
                    clock.replace(value).is_none(),
                    "duplicate presentation clock"
                ),
                Some(Record::Version(value)) => assert!(version.replace(value).is_none()),
                Some(Record::Start(ns)) => assert!(grid.start.replace(ns).is_none()),
                Some(Record::Flags(id, bits)) => assert!(flags.insert(id, bits).is_none()),
                Some(Record::Output(id, value)) => {
                    assert!(outputs.insert(id, value).is_none(), "duplicate output ID")
                }
                Some(Record::Render(id, ms)) => assert!(render.insert(id, ms).is_none()),
                Some(Record::Submit(id, ns)) => assert!(submit.insert(id, ns).is_none()),
                Some(Record::Present(id, p)) => assert!(feedback.insert(id, Some(p)).is_none()),
                Some(Record::Discard(id)) => assert!(feedback.insert(id, None).is_none()),
                None if line.starts_with("render,") => {
                    panic!("malformed trace record, invalid render duration or ID")
                }
                None => panic!("malformed trace record or mixed CSV"),
            }
            continue;
        }
        let number = |s: &str| integer::<u64>(s).expect("invalid unsigned integer");
        match line.split(',').collect::<Vec<_>>().as_slice() {
            [
                id,
                ms,
                submission,
                ns,
                seq,
                period,
                slot,
                duration,
                count,
                "1",
                "1",
                metadata @ ..,
            ] if csv => {
                let count = integer::<usize>(count).unwrap();
                assert_eq!(*frames.get_or_insert(count), count);
                assert_eq!(*seconds.get_or_insert(number(duration)), number(duration));
                assert!(!ns.is_empty() || (seq.is_empty() && period.is_empty() && slot.is_empty()));
                let id = integer(id).unwrap();
                let metadata = if !archived && !anchored {
                    let [.., start, wp] = metadata else {
                        panic!("invalid metadata")
                    };
                    let ns = number(start);
                    assert_eq!(*grid.start.get_or_insert(ns), ns);
                    let v = (!wp.is_empty()).then(|| integer(wp).unwrap());
                    assert!(
                        render.is_empty() || version == v,
                        "inconsistent Wayland version"
                    );
                    version = v;
                    &metadata[..metadata.len() - 2]
                } else {
                    metadata
                };
                match metadata {
                    [] if archived => {}
                    [clk, out, bits] if !archived => {
                        let value = (!clk.is_empty()).then(|| integer(clk).unwrap());
                        assert!(
                            render.is_empty() || clock == value,
                            "inconsistent presentation clock"
                        );
                        clock = value;
                        if !bits.is_empty() {
                            assert!(flags.insert(id, integer(bits).unwrap()).is_none());
                        }
                        if !out.is_empty() {
                            assert!(outputs.insert(id, integer(out).unwrap()).is_none());
                        }
                    }
                    _ => panic!("invalid metadata"),
                }
                let p = (!ns.is_empty()).then(|| Presented {
                    ns: number(ns),
                    seq: number(seq),
                    period: number(period),
                });
                assert!(submit.insert(id, number(submission)).is_none());
                assert!(feedback.insert(id, p).is_none());
                assert!(
                    render
                        .insert(id, unsigned_number(ms).expect("invalid render duration"))
                        .is_none()
                );
                saved.insert(id, slot.to_string());
            }
            [id, ms, ns, slot] if legacy => {
                let id = integer(id).unwrap();
                let p = (!ns.is_empty()).then(|| Presented {
                    ns: number(ns),
                    seq: 0,
                    period: (1e9 / grid.target).round() as u64,
                });
                assert!(
                    render
                        .insert(id, unsigned_number(ms).expect("invalid render duration"))
                        .is_none()
                );
                assert!(feedback.insert(id, p).is_none());
                saved.insert(id, slot.to_string());
            }
            _ => panic!("invalid evidence row"),
        }
    }
    let seconds = seconds.expect("incomplete trace");
    assert!(matches!(seconds, 10 | 300));
    if let Some(required) = required_seconds
        && required != seconds
    {
        eprintln!("capture-error,expected {required}s trace, received {seconds}s");
        std::process::exit(1);
    }
    assert!(
        legacy || frames == Some(render.len()),
        "incomplete frame count"
    );
    assert!(
        !render.is_empty() && render.keys().copied().eq(0..render.len()),
        "missing render samples"
    );
    assert!(
        render.keys().eq(feedback.keys()),
        "missing presentation feedback"
    );
    assert!(
        legacy || render.keys().eq(submit.keys()),
        "missing submissions"
    );
    assert!(
        submit.values().is_sorted_by(|a, b| a < b),
        "capture-error,non-monotonic submission timestamps"
    );
    assert!(
        render.values().all(|ms| ms.is_finite() && *ms > 0.),
        "capture-error,invalid render duration"
    );
    let mut hits: Vec<(u64, u64)> = Vec::new();
    let mut diagnostic = archived || legacy || anchored || metadata_error;
    // Historical diagnostics lack a capture start and use all tagged frames.
    let mut window_frames = render.len();
    if !legacy && !archived && !anchored {
        let start = grid.start.expect("capture-error,missing capture start");
        // Trace::tick tags renders through a two-second tail, then allows
        // one second for callbacks. A final in-flight render can cross the cutoff.
        let duration = seconds * 1_000_000_000;
        let tail = duration + 2_000_000_000;
        let drain = tail + 1_000_000_000;
        assert!(submit[&0] >= start, "submission before capture");
        // Trace::tick starts frame zero after Presentation::new sets the
        // epoch, but *before* reading capture-start. A preemption between
        // those reads is part of the sample. Later paints start after the
        // previous synchronous submit, even if its feedback is a discard.
        let mut previous = 0;
        for (&id, &ns) in &submit {
            let interval_ms = (ns - previous) as f64 / 1e6;
            // Instant is MONOTONIC. For RAW allow the preflight's remaining
            // 1 ms correction plus the same 500 ppm drift as the tail.
            let slew_ms = if clock == Some(4) {
                1. + interval_ms / 2_000.
            } else {
                0.
            };
            assert!(
                render[&id] <= interval_ms + 0.5 + slew_ms,
                "capture-error,render exceeds submission interval at frame {id}"
            );
            previous = ns;
        }
        // Submissions increase in frame ID order, including discards.
        window_frames = submit
            .values()
            .take_while(|&&ns| ns - start < duration)
            .count();
        assert!(
            window_frames > 0,
            "capture-error,no submissions in measurement window"
        );
        // Instant uses CLOCK_MONOTONIC on Linux. A compositor using
        // CLOCK_MONOTONIC_RAW can drift relative to the tagging cutoff.
        let slack = if clock == Some(4) {
            // Two target periods plus 500 ppm over the full tagging interval.
            (2e9 / grid.target).ceil() as u64 + tail / 2_000
        } else {
            0
        };
        let last = render.len() - 1;
        assert!(
            (duration..=drain).contains(&(submit[&last] - start))
                && (last == 0 || submit[&(last - 1)] - start <= tail + slack)
                && feedback
                    .values()
                    .flatten()
                    .all(|p| p.ns.saturating_sub(start) <= drain),
            "capture-error,timestamps outside capture duration"
        );
    }
    assert!(
        clock.is_some() || (flags.is_empty() && outputs.is_empty()),
        "missing Wayland clock"
    );
    assert!(
        flags
            .keys()
            .chain(outputs.keys())
            .all(|id| feedback.contains_key(id)),
        "orphan Wayland metadata"
    );
    if clock.is_some() || version.is_some() {
        diagnostic |= version != Some(2) || !matches!(clock, Some(1 | 4));
        // WP_PRESENTATION_FEEDBACK_KIND bits 0..3 = vsync, hw_clock,
        // hw_completion and zero_copy. Require the first three for scanout.
        diagnostic |= feedback
            .iter()
            .any(|(id, p)| p.is_some() != flags.contains_key(id));
        assert!(
            outputs.values().all(|o| Some(o) == outputs.values().next()),
            "output changed"
        );
        diagnostic |= flags
            .iter()
            .any(|(id, bits)| bits & 7 != 7 || outputs.get(id).copied().unwrap_or(0) == 0);
    }
    if diagnostic && !allow_diagnostic {
        eprintln!("capture-error,non-qualifying presentation metadata (requires --diagnostic)");
        std::process::exit(1);
    }
    if diagnostic || allow_diagnostic {
        eprintln!("DIAGNOSTIC ONLY");
    }
    let mut times: Vec<_> = render.values().copied().collect();
    // Select within the measured prefix before permuting the full sample.
    let gate_p95 = render_p95(&mut times[..window_frames]);
    let app_p95 = render_p95(&mut times);
    if let Some(reported) = reported_p95 {
        // Trace prints the summary to 0.001 ms. Allow either rounding at
        // a half unit, including floating-point error at that boundary.
        assert!(
            (reported - app_p95).abs() <= 0.0005 + f64::EPSILON * app_p95,
            "capture-error,reported p95 disagrees with render samples"
        );
    }
    let header = if archived {
        ARCHIVE
    } else if anchored {
        ANCHORED
    } else {
        HEADER
    };
    if !legacy {
        println!("{header}");
    }
    for (&id, &ms) in &render {
        let mut fields = String::from(",,,");
        let mut slot = String::new();
        if let Some(p) = feedback[&id] {
            assert!(
                legacy || p.ns >= submit[&id],
                "presentation precedes submit {id}"
            );
            let index = if legacy {
                // Archived CSVs used an exact rate, before period/sequence logging.
                (p.ns as f64 * grid.target / 1e9).floor() as u64
            } else if archived {
                p.ns / p.period
            } else {
                let slot = grid.slot(p);
                if anchored && p.seq == 0 && !hits.is_empty() {
                    // Software callbacks need not lie on a physical grid. Show
                    // nominal elapsed slots only, explicitly diagnostic.
                    (p.ns - hits[0].1 + p.period / 2) / p.period
                } else {
                    slot
                }
            };
            assert!(
                hits.last().is_none_or(|last| last.0 <= index),
                "non-monotonic presentation"
            );
            hits.push((index, p.ns));
            slot = index.to_string();
            fields = format!("{},{},{},{}", p.ns, p.seq, p.period, index);
        }
        if let Some(expected) = saved.get(&id) {
            assert_eq!(*expected, slot);
        }
        if !legacy {
            let mut meta = if archived {
                String::new()
            } else {
                format!(
                    ",{},{},{}",
                    clock.map(|v| v.to_string()).unwrap_or_default(),
                    outputs.get(&id).map(u32::to_string).unwrap_or_default(),
                    flags.get(&id).map(u32::to_string).unwrap_or_default()
                )
            };
            if !archived && !anchored {
                meta.push_str(&format!(
                    ",{},{}",
                    grid.start.unwrap(),
                    version.map(|v| v.to_string()).unwrap_or_default()
                ));
            }
            println!(
                "{id},{ms},{},{fields},{seconds},{},1,1{meta}",
                submit[&id],
                render.len()
            );
        }
    }
    assert!(!hits.is_empty(), "no presentations");
    if seconds == 10 {
        let before = feedback[&119].expect("missing pre-pause frame");
        let after = feedback[&120].expect("missing post-pause frame");
        assert!(
            after.ns >= before.ns + 90_000_000 && render[&120] >= 99.,
            "missing calibration pause"
        );
        if !archived {
            let before_slot = feedback.range(..119).filter(|(_, p)| p.is_some()).count();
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
    let mut seen = vec![false; grid.count(seconds)];
    let mut late = false;
    if !legacy && !archived {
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

    let misses = seen.iter().filter(|hit| !**hit).count();
    let lead = seen.iter().take_while(|hit| !**hit).count();
    let gaps: Vec<_> = seen[lead..].split(|hit| *hit).map(<[bool]>::len).collect();
    let longest = *gaps.iter().max().unwrap();
    eprintln!(
        "{} frames, app p95 {app_p95} ms, {misses}/{} misses, longest gap {longest}, {} gaps of two or more, {lead} lead-in misses",
        times.len(),
        seen.len(),
        gaps.iter().filter(|&&n| n >= 2).count()
    );
    if grid.start.is_some() {
        eprintln!("{window_frames} measured frames, gate p95 {gate_p95} ms");
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    // Batch all cases in one process. Split on LF alone so the test can
    // exercise literal carriage returns, including at the end of a record.
    #[test]
    #[ignore = "receives a corpus on stdin from test_qualification.py"]
    fn shared_records() {
        let corpus = io::read_to_string(io::stdin()).unwrap();
        assert!(!corpus.is_empty());
        for row in corpus.split_terminator('\n') {
            let (expected, line) = row.split_once('\t').unwrap();
            let actual = match parse_record(line) {
                None => "malformed",
                Some(Record::Diagnostic) => "diagnostic",
                Some(Record::Qpc) => "qpc",
                Some(Record::Dxgi) => "dxgi",
                Some(Record::Summary(..)) => "summary",
                Some(Record::Clock(_) | Record::Version(_)) => "metadata",
                Some(Record::Start(_)) => "capture-start",
                Some(Record::Flags(..)) => "flags",
                Some(Record::Output(..)) => "output",
                Some(Record::Render(..)) => "render",
                Some(Record::Submit(..)) => "submit",
                Some(Record::Present(..)) => "present",
                Some(Record::Discard(_)) => "discard",
            };
            assert_eq!(actual, expected, "raw record {line:?}");
        }
    }

    #[test]
    fn fixed_modes() {
        for hz in [59.94_f64, 60., 120., 144.] {
            let period = (1e9 / hz).round() as u64;
            for sequence in [false, true] {
                let mut grid = Grid::new(hz, 0.001);
                let count = (300. * hz).round() as u64;
                let mut seen = vec![false; count as usize];
                for i in (0..count).filter(|i| !matches!(i, 17 | 18)) {
                    let seq = if sequence { 500 + i } else { 0 };
                    // Jitter across a slot boundary must not hide a sequence gap.
                    let ns = if sequence && i == 19 {
                        18 * period
                    } else {
                        i * period
                    };
                    let slot = grid.slot(Presented { ns, seq, period });
                    assert_eq!(slot, i);
                    seen[slot as usize] = true;
                }
                assert_eq!(grid.count(300), seen.len());
                assert_eq!(seen.split(|s| *s).map(<[bool]>::len).max(), Some(2));
                assert_eq!(seen.iter().filter(|s| !**s).count(), 2);
            }
        }
    }
    #[test]
    fn pipeline_latency_jitter_and_drift() {
        for sequence in [false, true] {
            let mut grid = Grid::new(60., 0.01);
            grid.start = Some(1_000_000);
            let mut hits = vec![];
            let period = 16_666_667;
            for i in 0..=18_000 {
                let ns = 42_000_000 + i * (period + 8333) + (i % 3) * 100_000;
                let slot = grid.slot(Presented {
                    ns,
                    period,
                    seq: if sequence { 400 + i } else { 0 },
                });
                assert_eq!(slot, i + 2);
                hits.push((slot, ns));
            }
            grid.validate(&hits);
            assert_eq!(grid.count(300), 18_000);
        }
    }
    #[test]
    #[should_panic(expected = "ambiguous phase")]
    fn rejects_phase_error() {
        let mut grid = Grid::new(60., 0.01);
        grid.period = Some(16_666_667);
        grid.validate(&[(0, 0), (1, 23_000_000), (2, 33_333_334)]);
    }
    #[test]
    fn repeated_sequence_and_timestamp_fallback() {
        let mut grid = Grid::new(120., 0.01);
        let period = 8_333_333;
        for (i, seq, expected) in [
            (0, 0, 0),
            (1, 80, 1),
            (2, 80, 1),
            (3, 82, 3),
            (4, 0, 4),
            (8, 87, 8),
        ] {
            assert_eq!(
                grid.slot(Presented {
                    ns: i * period,
                    seq,
                    period
                }),
                expected
            );
        }
    }
    #[test]
    #[should_panic(expected = "unexpected refresh")]
    fn rejects_out_of_tolerance() {
        Grid::new(60., 0.01).slot(Presented {
            ns: 1,
            seq: 0,
            period: 16_683_350,
        });
    }
}
