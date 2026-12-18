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
            Some(Record::Build(_)) => "build",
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

#[test]
fn historical_rows_keep_their_original_slot_basis() {
    let mut grid = Grid::new(60., 0.01);
    for (header, row, expected) in [
        (
            "frame,render_ms,present_ns,refresh_index",
            "0,1,50000000,3",
            3,
        ),
        (ARCHIVE, "0,1,1000,50000000,0,16666667,2,300,1,1,1", 2),
        (
            ANCHORED,
            "0,1,1000,50000000,0,16666667,0,300,1,1,1,1,2,7",
            0,
        ),
    ] {
        let mut capture = Capture::default();
        capture.read(&mut grid, 0, header);
        capture.read(&mut grid, 1, row);
        assert!(capture.historical());
        assert_eq!(
            capture.presentations(&mut grid, 300),
            [(expected, 50_000_000)]
        );
    }
}

#[test]
#[should_panic(expected = "invalid evidence row")]
fn csv_rejects_raw_records_after_header() {
    let mut grid = Grid::new(60., 0.01);
    let mut capture = Capture::default();
    capture.read(&mut grid, 0, HEADER);
    capture.read(&mut grid, 1, "capture-start,100");
}
