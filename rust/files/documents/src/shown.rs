//! What formatting, splitting and joining must make of a paragraph as a model
//! shows it: its text, what of it is locked, and its stretches of one look.

use crate::{TextFormat, TextRun, text::Locked};
use std::ops::Range;

#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<TextRun>,
}

/// Stretches side by side that say the same are one.
fn joined(runs: impl Iterator<Item = TextRun>) -> Vec<TextRun> {
    let mut found: Vec<TextRun> = Vec::new();
    for run in runs.filter(|r| r.start < r.end) {
        match found.last_mut().filter(|last| last.format == run.format) {
            Some(last) => last.end = run.end,
            None => found.push(run),
        }
    }
    found
}

fn over(format: &TextFormat, set: &TextFormat, clear: bool) -> TextFormat {
    let had = if clear {
        TextFormat::default()
    } else {
        format.clone()
    };
    let color = set.color.as_ref().map(|c| c.to_ascii_uppercase());
    TextFormat {
        bold: set.bold.or(had.bold),
        italic: set.italic.or(had.italic),
        underline: set.underline.or(had.underline),
        strike: set.strike.or(had.strike),
        size: set.size.or(had.size),
        color: color.or(had.color),
        font: set.font.clone().or(had.font),
    }
}

impl Shown {
    pub fn format(&mut self, range: &Range<usize>, set: &TextFormat, clear: bool) {
        let cut = |run: &TextRun| {
            let start = range.start.clamp(run.start, run.end);
            let end = range.end.clamp(run.start, run.end);
            let piece = |start, end, format: &TextFormat| TextRun {
                start,
                end,
                format: format.clone(),
            };
            let inside = if start < end {
                over(&run.format, set, clear)
            } else {
                run.format.clone()
            };
            [
                piece(run.start, start, &run.format),
                piece(start, end, &inside),
                piece(end, run.end, &run.format),
            ]
        };
        self.runs = joined(self.runs.iter().flat_map(cut));
    }

    /// Keeps what stands before `at` and returns the rest.
    pub fn split(&mut self, at: usize) -> Self {
        let mut after = Self {
            text: self.text.chars().skip(at).collect(),
            locked: self.locked.clone(),
            runs: self.runs.clone(),
        };
        self.text = self.text.chars().take(at).collect();
        let back = |n: usize| n.saturating_sub(at);
        for run in &mut after.runs {
            (run.start, run.end) = (back(run.start), back(run.end));
        }
        for locked in &mut after.locked {
            (locked.start, locked.end) = (back(locked.start), back(locked.end));
        }
        for run in &mut self.runs {
            (run.start, run.end) = (run.start.min(at), run.end.min(at));
        }
        for locked in &mut self.locked {
            (locked.start, locked.end) = (locked.start.min(at), locked.end.min(at));
        }
        for part in [self, &mut after] {
            part.runs.retain(|r| r.start < r.end);
            part.locked.retain(|l| l.start < l.end);
        }
        after
    }

    pub fn join(&mut self, next: Self) {
        let by = self.text.chars().count();
        self.text += &next.text;
        let moved = next.runs.into_iter().map(|run| TextRun {
            start: run.start + by,
            end: run.end + by,
            format: run.format,
        });
        let runs = std::mem::take(&mut self.runs);
        self.runs = joined(runs.into_iter().chain(moved));
        for locked in next.locked {
            let (start, end) = (locked.start + by, locked.end + by);
            match self.locked.last_mut() {
                Some(last) if last.end == start && last.reason == locked.reason => last.end = end,
                _ => self.locked.push(Locked {
                    start,
                    end,
                    reason: locked.reason,
                }),
            }
        }
    }
}
