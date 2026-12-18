use super::{Format, Grid, MAX_LEAD_PERIODS};

pub(super) fn coverage(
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

pub(super) fn report(seen: &[bool], app_p95: f64, total: usize) -> (usize, usize) {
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

pub(super) fn verdict(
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
