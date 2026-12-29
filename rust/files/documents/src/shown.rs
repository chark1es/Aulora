//! What formatting, splitting and joining must make of a paragraph as a model
//! shows it: its text, what of it is locked, and its stretches of one look.

use crate::{TextFormat, TextLink, TextRun, text::Locked};
use std::ops::Range;

#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<TextRun>,
    /// Only a Word document's are read.
    pub links: Vec<TextLink>,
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

/// How a link's text looks once it leads nowhere any more.
fn plain(format: &TextFormat) -> TextFormat {
    TextFormat {
        underline: None,
        color: None,
        ..format.clone()
    }
}

/// A run cut at both ends of a range, with another look inside.
fn pieces(
    run: &TextRun,
    range: &Range<usize>,
    inside: impl Fn(&TextFormat) -> TextFormat,
) -> [TextRun; 3] {
    let start = range.start.clamp(run.start, run.end);
    let end = range.end.clamp(run.start, run.end);
    let piece = |start, end, format| TextRun { start, end, format };
    [
        piece(run.start, start, run.format.clone()),
        piece(start, end, inside(&run.format)),
        piece(end, run.end, run.format.clone()),
    ]
}

impl Shown {
    pub fn format(&mut self, range: &Range<usize>, set: &TextFormat, clear: bool) {
        let inside = |format: &TextFormat| over(format, set, clear);
        let cut = self.runs.iter().flat_map(|run| pieces(run, range, inside));
        self.runs = joined(cut);
    }

    /// A part leads to an address, or with "" the links that it touches lead nowhere any more
    /// and lose the look of one.
    pub fn link(&mut self, range: &Range<usize>, target: &str, look: &TextFormat) {
        let touches = |link: &TextLink| link.start < range.end && range.start < link.end;
        if target.is_empty() {
            // In order, and none in another.
            let gone = self.links.extract_if(.., |link| touches(link));
            let gone: Vec<Range<usize>> = gone.map(|link| link.start..link.end).collect();
            let cut = self.runs.iter().flat_map(|run| {
                let from = gone.partition_point(|link| link.end <= run.start);
                let inside = gone[from..].iter();
                let inside = inside.take_while(|link| link.start < run.end);
                let (mut parts, mut rest) = (Vec::new(), run.clone());
                for link in inside {
                    let [before, within, after] = pieces(&rest, link, plain);
                    parts.extend([before, within]);
                    rest = after;
                }
                parts.push(rest);
                parts
            });
            self.runs = joined(cut);
        } else if let Some(link) = self.links.iter_mut().find(|link| touches(link)) {
            link.target = target.to_owned();
        } else {
            let at = self.links.partition_point(|link| link.end <= range.start);
            let link = TextLink {
                start: range.start,
                end: range.end,
                target: target.to_owned(),
            };
            self.links.insert(at, link);
            self.format(range, look, false);
        }
    }

    /// Keeps what stands before `at` and returns the rest.
    pub fn split(&mut self, at: usize) -> Self {
        let mut after = Self {
            text: self.text.chars().skip(at).collect(),
            locked: self.locked.clone(),
            runs: self.runs.clone(),
            links: self.links.clone(),
        };
        self.text = self.text.chars().take(at).collect();
        let back = |n: usize| n.saturating_sub(at);
        for run in &mut after.runs {
            (run.start, run.end) = (back(run.start), back(run.end));
        }
        for locked in &mut after.locked {
            (locked.start, locked.end) = (back(locked.start), back(locked.end));
        }
        for link in &mut after.links {
            (link.start, link.end) = (back(link.start), back(link.end));
        }
        for run in &mut self.runs {
            (run.start, run.end) = (run.start.min(at), run.end.min(at));
        }
        for link in &mut self.links {
            (link.start, link.end) = (link.start.min(at), link.end.min(at));
        }
        for locked in &mut self.locked {
            (locked.start, locked.end) = (locked.start.min(at), locked.end.min(at));
        }
        for part in [self, &mut after] {
            part.runs.retain(|r| r.start < r.end);
            part.locked.retain(|l| l.start < l.end);
            part.links.retain(|l| l.start < l.end);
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
        self.links
            .extend(next.links.into_iter().map(|link| TextLink {
                start: link.start + by,
                end: link.end + by,
                target: link.target,
            }));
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
