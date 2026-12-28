//! One card on a board, as a phone draws it in its column.

use aulora_account::Lists;
use aulora_api::board::{Board, CardSummary, Priority};
use aulora_boards::{NewCard, Open};
use aulora_client_board::tracked_ms;

use super::words::{due, duration, many, priority};

pub const UNREADABLE: &str = "A card that can’t be read";

/// Before the name of a label, in its color. The name says the same, so nobody needs the color.
const DOT: char = '●';

/// `#rrggbb` as a number.
fn rgb(color: &str) -> Option<u32> {
    let digits = color.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    u32::from_str_radix(digits, 16).ok()
}

/// What stands below the title of a card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub text: String,
    /// Where a dot stands, in UTF-16 units, and its color as `0xrrggbb`. Each is one unit long.
    pub dots: Vec<(usize, u32)>,
}

/// The picture beside a small fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Priority,
    Due,
    Checklist,
    Files,
    Links,
    Notes,
    Time,
}

/// How much a fact stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Quiet,
    /// It is something to see to.
    Strong,
    Bad,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub mark: Mark,
    /// Beside the mark. Empty if the mark says it all.
    pub text: String,
    /// The whole of it, for a screen reader.
    pub spoken: String,
    pub tone: Tone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Here,
    /// A change of it has no answer yet.
    Waiting,
    /// The server doesn't have it yet.
    Making,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub title: String,
    /// Names with their colors, `#rrggbb`.
    pub labels: Vec<(String, String)>,
    pub facts: Vec<Fact>,
    pub people: Vec<String>,
    pub state: State,
}

fn fact(mark: Mark, text: String, spoken: String, tone: Tone) -> Fact {
    Fact {
        mark,
        text,
        spoken,
        tone,
    }
}

/// `now` is the server's time.
pub fn facts(card: &CardSummary, now: i64) -> Vec<Fact> {
    let mut facts = vec![];
    if card.priority != Priority::None {
        let word = priority(card.priority);
        let tone = match card.priority {
            Priority::Urgent => Tone::Bad,
            Priority::High => Tone::Strong,
            _ => Tone::Quiet,
        };
        let spoken = format!("{word} priority");
        facts.push(fact(Mark::Priority, word.into(), spoken, tone));
    }
    if let Some(at) = card.due_at {
        let (word, late) = due(at, now);
        // Nobody has to hurry with a card that was put away.
        let late = late && !card.archived;
        let spoken = if late {
            format!("Overdue, due {word}")
        } else {
            format!("Due {word}")
        };
        let tone = if late { Tone::Bad } else { Tone::Quiet };
        facts.push(fact(Mark::Due, word, spoken, tone));
    }
    if card.has_notes {
        let spoken = "Has a description".into();
        facts.push(fact(Mark::Notes, String::new(), spoken, Tone::Quiet));
    }
    let (done, all) = (card.checklist_done, card.checklist_total);
    if all > 0 {
        let tone = if done == all { Tone::Done } else { Tone::Quiet };
        let spoken = format!("{done} of {all} on the checklist done");
        facts.push(fact(Mark::Checklist, format!("{done}/{all}"), spoken, tone));
    }
    for (mark, count, one, more) in [
        (Mark::Files, card.files, "file", "files"),
        (Mark::Links, card.links, "link", "links"),
    ] {
        if count > 0 {
            let spoken = many(count, one, more);
            facts.push(fact(mark, count.to_string(), spoken, Tone::Quiet));
        }
    }
    let (time, runs) = (tracked_ms(&card.timer, now), card.timer.running.is_some());
    if runs || time > 0 {
        let word = duration(time);
        let (spoken, tone) = if runs {
            (format!("Timer runs, {word}"), Tone::Strong)
        } else {
            (format!("{word} spent"), Tone::Quiet)
        };
        facts.push(fact(Mark::Time, word, spoken, tone));
    }
    facts
}

impl Tile {
    /// `now` is the server's time.
    pub fn new(open: &Open, board: &Board, card: &CardSummary, lists: &Lists, now: i64) -> Self {
        let labels = board.labels.iter();
        let labels = labels.filter(|label| card.labels.contains(&label.id));
        Self {
            title: if card.damaged {
                UNREADABLE.into()
            } else {
                card.title.clone()
            },
            labels: labels
                .map(|label| (label.name.clone(), label.color.clone()))
                .collect(),
            facts: facts(card, now),
            people: card
                .assignees
                .iter()
                .map(|id| lists.called(id).to_owned())
                .collect(),
            state: if open.is_waiting(&card.id) {
                State::Waiting
            } else {
                State::Here
            },
        }
    }

    /// One that isn't on the server yet.
    pub fn making(card: &NewCard) -> Self {
        Self {
            title: card.title.clone(),
            labels: vec![],
            facts: vec![],
            people: vec![],
            state: match &card.problem {
                Some(why) => State::Failed(why.clone()),
                None => State::Making,
            },
        }
    }

    /// All of it below the title, in one line. The name of a label has a dot before it.
    pub fn detail(&self) -> Detail {
        let facts = self.facts.iter().map(|fact| match fact.mark {
            Mark::Notes => "Description".to_owned(),
            Mark::Files | Mark::Links => fact.spoken.clone(),
            Mark::Due if fact.tone == Tone::Bad => fact.spoken.clone(),
            _ => fact.text.clone(),
        });
        let state = match &self.state {
            State::Here => None,
            State::Waiting | State::Making => Some("Not saved yet".to_owned()),
            State::Failed(why) => Some(format!("Not saved: {why}")),
        };
        let parts = state.into_iter().chain(facts).map(|words| (words, None));
        let labels = self.labels.iter();
        let labels = labels.map(|(name, color)| (format!("{DOT} {name}"), rgb(color)));
        let people = self.people.iter().map(|name| (name.clone(), None));
        let mut detail = Detail::default();
        for (words, color) in parts.chain(labels).chain(people) {
            if !detail.text.is_empty() {
                detail.text.push_str(" · ");
            }
            if let Some(color) = color {
                let at = detail.text.encode_utf16().count();
                detail.dots.push((at, color));
            }
            detail.text.push_str(&words);
        }
        detail
    }

    /// What a screen reader says for the whole card.
    pub fn spoken(&self) -> String {
        let mut parts = vec![self.title.clone()];
        parts.extend(self.facts.iter().map(|fact| fact.spoken.clone()));
        if !self.people.is_empty() {
            parts.push(format!("For {}", self.people.join(", ")));
        }
        if !self.labels.is_empty() {
            let names: Vec<&str> = self.labels.iter().map(|(name, _)| name.as_str()).collect();
            parts.push(format!("Labels: {}", names.join(", ")));
        }
        match &self.state {
            State::Here => {}
            State::Waiting | State::Making => parts.push("Not saved yet".into()),
            State::Failed(why) => parts.push(format!("Not saved: {why}")),
        }
        parts.join(". ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_has_a_dot_in_its_color_and_its_name() {
        let tile = Tile {
            title: "Repair the roof".into(),
            // Two units, and one that isn't a color.
            labels: vec![
                ("Wood 🌲".into(), "#15803d".into()),
                ("Later".into(), "green".into()),
                ("Now".into(), "#c2410c".into()),
            ],
            facts: vec![],
            people: vec!["Mira".into()],
            state: State::Waiting,
        };
        let detail = tile.detail();
        assert_eq!(
            detail.text,
            "Not saved yet · ● Wood 🌲 · ● Later · ● Now · Mira"
        );
        assert_eq!(detail.dots.len(), 2);
        let units: Vec<u16> = detail.text.encode_utf16().collect();
        for (at, _) in &detail.dots {
            assert_eq!(char::from_u32(u32::from(units[*at])), Some(DOT));
        }
        let colors: Vec<u32> = detail.dots.iter().map(|(_, color)| *color).collect();
        assert_eq!(colors, [0x15803d, 0xc2410c]);
        assert!(tile.spoken().contains("Labels: Wood 🌲, Later, Now"));
    }
}
