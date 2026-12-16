//! Reduce --trace stderr or replay a numeric CSV. Never copy arbitrary log lines.
use std::{
    collections::BTreeMap,
    io::{self, BufRead},
};

const ARCHIVE: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation";

const HEADER: &str = "frame,render_ms,submit_ns,present_ns,seq,period_ns,refresh_index,duration_s,frames,window,generation,clock_id,output,flags";

#[derive(Clone, Copy)]
struct Presented {
    ns: u64,
    seq: u64,
    period: u64,
}

struct Grid {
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
    fn validate(&self, hits: &[(u64, u64)], diagnostic: bool) {
        let phase = hits[0].1;
        let (last, end) = *hits.last().unwrap();
        assert!(last > 0, "no refresh span");
        let fitted = (end - phase) as f64 / last as f64;
        let nominal = self.period.unwrap() as f64;
        let residual = hits
            .iter()
            .map(|&(i, t)| ((t - phase) as f64 - fitted * i as f64).abs())
            .fold(0., f64::max);
        eprintln!("phase_ns={phase} fitted_period_ns={fitted:.3} max_residual_ns={residual:.0}");
        assert!(
            diagnostic || ((fitted / nominal - 1.).abs() <= 0.001 && residual <= nominal * 0.25),
            "capture-error,refresh drift or ambiguous phase"
        );
    }
    fn count(&self, seconds: u64) -> usize {
        (seconds as f64 * self.target).round() as usize
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 2, "usage: summarize TARGET_HZ TOLERANCE_HZ");
    let mut grid = Grid::new(args[0].parse().unwrap(), args[1].parse().unwrap());
    let mut render = BTreeMap::<usize, f64>::new();
    let mut submit = BTreeMap::<usize, u64>::new();
    let mut feedback = BTreeMap::<usize, Option<Presented>>::new();
    let mut saved = BTreeMap::new();
    let mut csv = false;
    let mut archived = false;
    let mut flags = BTreeMap::<usize, u32>::new();
    let mut outputs = BTreeMap::<usize, u32>::new();
    let mut clock = None;

    let mut legacy = false;
    let mut seconds = None;
    let mut frames = None;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.starts_with("capture-error") {
            panic!("{line}");
        }
        if let Some((duration, summary)) = line.split_once("s · ")
            && let Ok(n) = duration.parse::<u64>()
        {
            assert!(matches!(n, 10 | 300));
            assert!(seconds.replace(n).is_none());
            frames = Some(
                summary
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap(),
            );
            continue;
        }
        if line == "frame,render_ms,present_ns,refresh_index" {
            legacy = true;
            seconds = Some(300);
            eprintln!("Legacy diagnostic only. Assuming target rate and no submission timestamps.");
            continue;
        }
        if let Some(value) = line.strip_prefix("presentation clock ") {
            clock = Some(value.parse::<u32>().unwrap());
            continue;
        }
        if line == HEADER || line == ARCHIVE {
            archived = line == ARCHIVE;
            csv = true;
            continue;
        }
        let number = |s: &str| s.parse::<u64>().unwrap();
        match line.split(',').collect::<Vec<_>>().as_slice() {
            ["flags", id, bits] => assert!(
                flags
                    .insert(id.parse().unwrap(), bits.parse().unwrap())
                    .is_none()
            ),
            ["output", id, output] => {
                let output = output.parse().unwrap();
                assert_eq!(
                    *outputs.entry(id.parse().unwrap()).or_insert(output),
                    output
                );
            }
            ["render", id, ms] => assert!(
                render
                    .insert(id.parse().unwrap(), ms.parse().unwrap())
                    .is_none()
            ),
            ["submit", id, ns] => assert!(submit.insert(id.parse().unwrap(), number(ns)).is_none()),
            ["present", id, ns, seq, period] => {
                let p = Presented {
                    ns: number(ns),
                    seq: number(seq),
                    period: number(period),
                };
                assert!(feedback.insert(id.parse().unwrap(), Some(p)).is_none());
            }
            ["discard", id] => assert!(feedback.insert(id.parse().unwrap(), None).is_none()),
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
                let count = count.parse::<usize>().unwrap();
                assert_eq!(*frames.get_or_insert(count), count);
                assert_eq!(*seconds.get_or_insert(number(duration)), number(duration));
                assert!(!ns.is_empty() || (seq.is_empty() && period.is_empty() && slot.is_empty()));
                let id = id.parse().unwrap();
                match metadata {
                    [] if archived => {}
                    ["", "", ""] if !archived => {}
                    [clk, out, bits] if !archived => {
                        let value = clk.parse::<u32>().unwrap();
                        assert_eq!(*clock.get_or_insert(value), value);
                        if !bits.is_empty() {
                            flags.insert(id, bits.parse().unwrap());
                        }
                        if !out.is_empty() {
                            outputs.insert(id, out.parse().unwrap());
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
                assert!(render.insert(id, ms.parse().unwrap()).is_none());
                saved.insert(id, slot.to_string());
            }
            [id, ms, ns, slot] if legacy => {
                let id = id.parse().unwrap();
                let p = (!ns.is_empty()).then(|| Presented {
                    ns: number(ns),
                    seq: 0,
                    period: (1e9 / grid.target).round() as u64,
                });
                assert!(render.insert(id, ms.parse().unwrap()).is_none());
                assert!(feedback.insert(id, p).is_none());
                saved.insert(id, slot.to_string());
            }
            _ if csv || legacy => panic!("invalid evidence row"),
            ["render" | "submit" | "present" | "discard", ..] => panic!("malformed trace record"),
            _ => {}
        }
    }
    let seconds = seconds.expect("incomplete trace");
    assert!(matches!(seconds, 10 | 300));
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
    let mut hits: Vec<(u64, u64)> = Vec::new();
    let mut diagnostic = archived || legacy;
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
    if clock.is_some() {
        // WP_PRESENTATION_FEEDBACK_KIND bits 0..3 = vsync, hw_clock,
        // hw_completion and zero_copy. Require the first three for scanout.
        assert!(
            feedback
                .iter()
                .all(|(id, p)| p.is_some() == flags.contains_key(id)),
            "missing Wayland flags"
        );
        assert!(
            outputs.values().all(|o| Some(o) == outputs.values().next()),
            "output changed"
        );
        diagnostic |= flags
            .iter()
            .any(|(id, bits)| bits & 7 != 7 || !outputs.contains_key(id));
    }
    if diagnostic {
        eprintln!(
            "DIAGNOSTIC ONLY: archived or software-estimated feedback, missing scanout or output identity"
        );
    }
    let header = if archived { ARCHIVE } else { HEADER };
    if !legacy {
        println!("{header}");
    }
    for (&id, &ms) in &render {
        assert!(ms.is_finite() && ms >= 0.);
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
                if diagnostic && p.seq == 0 && !hits.is_empty() {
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
            let meta = if archived {
                String::new()
            } else {
                format!(
                    ",{},{},{}",
                    clock.map(|v| v.to_string()).unwrap_or_default(),
                    outputs.get(&id).map(u32::to_string).unwrap_or_default(),
                    flags.get(&id).map(u32::to_string).unwrap_or_default()
                )
            };
            println!(
                "{id},{ms:.6},{},{fields},{seconds},{},1,1{meta}",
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
    let mut times = Vec::new();
    if !legacy && !archived {
        grid.validate(&hits, diagnostic);
        assert!(
            hits.last().unwrap().0 >= seen.len() as u64,
            "insufficient trailing feedback"
        );
        let first = hits[0].1;
        let end = first + seconds * 1_000_000_000;
        // Include the render producing slot zero, then all active renders,
        // including discards. Exclude lead-in and trailing coverage samples.
        let first_id = *feedback.iter().find(|(_, p)| p.is_some()).unwrap().0;
        for (&id, &ms) in &render {
            if id >= first_id && submit[&id].saturating_sub((ms * 1e6) as u64) < end {
                times.push(ms);
            }
        }
    } else {
        times.extend(render.values().copied());
    }
    for (hit, _) in hits {
        if let Some(s) = seen.get_mut(hit as usize) {
            *s = true;
        }
    }

    times.sort_by(f64::total_cmp);
    let p95 = times[(95 * times.len()).div_ceil(100) - 1];
    let misses = seen.iter().filter(|hit| !**hit).count();
    let gaps: Vec<_> = seen.split(|hit| *hit).map(<[bool]>::len).collect();
    eprintln!(
        "{} frames, p95 {p95:.6} ms, {misses}/{} misses, longest gap {}, {} gaps of two or more",
        times.len(),
        seen.len(),
        gaps.iter().max().unwrap(),
        gaps.iter().filter(|&&n| n >= 2).count()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let mut hits = vec![];
            let period = 16_666_667;
            for i in 0..=18_000 {
                let ns = 42_000_000 + i * (period + 8333) + (i % 3) * 100_000;
                let slot = grid.slot(Presented {
                    ns,
                    period,
                    seq: if sequence { 400 + i } else { 0 },
                });
                assert_eq!(slot, i);
                hits.push((slot, ns));
            }
            grid.validate(&hits, false);
            assert_eq!(grid.count(300), 18_000);
        }
    }
    #[test]
    #[should_panic(expected = "ambiguous phase")]
    fn rejects_phase_error() {
        let mut grid = Grid::new(60., 0.01);
        grid.period = Some(16_666_667);
        grid.validate(&[(0, 0), (1, 23_000_000), (2, 33_333_334)], false);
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
