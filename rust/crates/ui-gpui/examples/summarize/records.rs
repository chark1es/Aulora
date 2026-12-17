use super::*;

fn number(s: &str) -> u64 {
    integer(s).expect("invalid unsigned integer")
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
        "build,",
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

pub(super) fn unsigned_number(s: &str) -> Option<f64> {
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

pub(super) enum Record {
    Diagnostic,
    Qpc,
    Dxgi,
    Summary(u64, usize, f64),
    Clock(u32),
    Version(u32),
    Build(bool),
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
pub(super) fn parse_record(line: &str) -> Option<Record> {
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
        ["build", "debug_assertions=0"] => Record::Build(false),
        ["build", "debug_assertions=1"] => Record::Build(true),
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

impl Capture {
    pub(super) fn read(&mut self, grid: &mut Grid, index: usize, line: &str) {
        // A CSV has one header followed exclusively by numeric frame rows.
        // Never merge raw declarations with metadata from a replay.
        if self.format != Format::Raw {
            assert!(
                line.starts_with(|c: char| c.is_ascii_digit()),
                "invalid evidence row"
            );
            return self.row(grid, line);
        }
        if line == "frame,render_ms,present_ns,refresh_index" {
            assert_eq!(index, 0, "unexpected legacy header");
            self.format = Format::Legacy;
            self.seconds = Some(300);
            eprintln!("Legacy diagnostic only. Assuming target rate and no submission timestamps.");
        } else if matches!(line, HEADER | ARCHIVE | ANCHORED | WITHOUT_BUILD) {
            assert_eq!(index, 0, "unexpected CSV header");
            self.format = match line {
                ARCHIVE => Format::Archived,
                ANCHORED => Format::Anchored,
                WITHOUT_BUILD => Format::WithoutBuild,
                _ => Format::Current,
            };
        } else {
            self.raw(grid, line);
        }
    }

    fn capture_error(&mut self, line: &str) {
        // Only the two producer diagnostics are recoverable in diagnostic mode.
        if [
            "capture-error,Wayland missing output,",
            "capture-error,Wayland missing vsync or hardware flags,",
        ]
        .iter()
        .any(|p| line.strip_prefix(p).and_then(integer::<usize>).is_some())
        {
            self.metadata_error = true;
            return;
        }
        eprintln!("{line}");
        std::process::exit(1);
    }

    fn raw(&mut self, grid: &mut Grid, line: &str) {
        if line.starts_with("capture-error") {
            return self.capture_error(line);
        }
        match parse_record(line) {
            Some(Record::Diagnostic | Record::Qpc | Record::Dxgi) => {}
            Some(Record::Summary(duration, count, p95)) => {
                assert!(
                    self.seconds.replace(duration).is_none(),
                    "duplicate trace summary"
                );
                self.frames = Some(count);
                self.reported_p95 = Some(p95);
            }
            Some(Record::Clock(value)) => assert!(
                self.clock.replace(value).is_none(),
                "duplicate presentation clock"
            ),
            Some(Record::Version(value)) => assert!(self.version.replace(value).is_none()),
            Some(Record::Build(debug)) => assert!(
                self.debug_assertions.replace(debug).is_none(),
                "duplicate build report"
            ),
            Some(Record::Start(ns)) => assert!(grid.start.replace(ns).is_none()),
            Some(Record::Flags(id, bits)) => assert!(self.flags.insert(id, bits).is_none()),
            Some(Record::Output(id, value)) => {
                assert!(
                    self.outputs.insert(id, value).is_none(),
                    "duplicate output ID"
                )
            }
            Some(Record::Render(id, ms)) => assert!(self.render.insert(id, ms).is_none()),
            Some(Record::Submit(id, ns)) => assert!(self.submit.insert(id, ns).is_none()),
            Some(Record::Present(id, p)) => assert!(self.feedback.insert(id, Some(p)).is_none()),
            Some(Record::Discard(id)) => assert!(self.feedback.insert(id, None).is_none()),
            None if line.starts_with("render,") => {
                panic!("malformed trace record, invalid render duration or ID")
            }
            None => panic!("malformed trace record or mixed CSV"),
        }
    }

    fn build_report(&mut self, value: &str) {
        let debug = match value {
            "0" => Some(false),
            "1" => Some(true),
            "" => None,
            _ => panic!("invalid debug_assertions"),
        };
        assert!(
            self.render.is_empty() || self.debug_assertions == debug,
            "inconsistent debug_assertions"
        );
        self.debug_assertions = debug;
    }

    fn metadata(&mut self, grid: &mut Grid, id: usize, metadata: &[&str]) {
        let metadata = if self.format == Format::Current {
            let [rest @ .., debug] = metadata else {
                panic!("invalid metadata")
            };
            self.build_report(debug);
            rest
        } else {
            metadata
        };
        let metadata = if matches!(self.format, Format::Current | Format::WithoutBuild) {
            let [rest @ .., start, wp] = metadata else {
                panic!("invalid metadata")
            };
            let ns = number(start);
            assert_eq!(*grid.start.get_or_insert(ns), ns);
            let v = (!wp.is_empty()).then(|| integer(wp).unwrap());
            assert!(
                self.render.is_empty() || self.version == v,
                "inconsistent Wayland version"
            );
            self.version = v;
            rest
        } else {
            metadata
        };
        match metadata {
            [] if self.format == Format::Archived => {}
            [clk, out, bits] if self.format != Format::Archived => {
                let value = (!clk.is_empty()).then(|| integer(clk).unwrap());
                assert!(
                    self.render.is_empty() || self.clock == value,
                    "inconsistent presentation clock"
                );
                self.clock = value;
                if !bits.is_empty() {
                    assert!(self.flags.insert(id, integer(bits).unwrap()).is_none());
                }
                if !out.is_empty() {
                    assert!(self.outputs.insert(id, integer(out).unwrap()).is_none());
                }
            }
            _ => panic!("invalid metadata"),
        }
    }
    fn row(&mut self, grid: &mut Grid, line: &str) {
        let values = line.split(',').collect::<Vec<_>>();
        if self.format == Format::Legacy {
            return self.legacy_row(grid, &values);
        }
        let [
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
        ] = values.as_slice()
        else {
            panic!("invalid evidence row")
        };
        let count = integer::<usize>(count).unwrap();
        assert_eq!(*self.frames.get_or_insert(count), count);
        assert_eq!(
            *self.seconds.get_or_insert(number(duration)),
            number(duration)
        );
        assert!(!ns.is_empty() || (seq.is_empty() && period.is_empty() && slot.is_empty()));
        let id = integer(id).unwrap();
        self.metadata(grid, id, metadata);
        let p = (!ns.is_empty()).then(|| Presented {
            ns: number(ns),
            seq: number(seq),
            period: number(period),
        });
        assert!(self.submit.insert(id, number(submission)).is_none());
        assert!(self.feedback.insert(id, p).is_none());
        assert!(
            self.render
                .insert(id, unsigned_number(ms).expect("invalid render duration"))
                .is_none()
        );
        self.saved.insert(id, slot.to_string());
    }
    fn legacy_row(&mut self, grid: &Grid, values: &[&str]) {
        let [id, ms, ns, slot] = values else {
            panic!("invalid evidence row")
        };
        let id = integer(id).unwrap();
        let p = (!ns.is_empty()).then(|| Presented {
            ns: number(ns),
            seq: 0,
            period: (1e9 / grid.target).round() as u64,
        });
        assert!(
            self.render
                .insert(id, unsigned_number(ms).expect("invalid render duration"))
                .is_none()
        );
        assert!(self.feedback.insert(id, p).is_none());
        self.saved.insert(id, slot.to_string());
    }
}
