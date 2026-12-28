//! Choosing something for a card: one of several, or any number of them.

use aulora_account::{Do, Now};
use aulora_api::Id;
use aulora_client_board::day::{day_of, due_on, start_of};

use super::{
    Act, List, Pane, Pick, Seen, Text, When, one,
    words::{PRIORITIES, day, duration, priority},
};
use crate::{Client, view::Typed};

const DAY: i64 = 86_400_000;
/// Minutes that are often meant.
const ESTIMATES: [u32; 7] = [15, 30, 60, 120, 240, 480, 960];

impl When {
    /// As the server keeps this day.
    pub fn at(self, day: &str) -> Option<i64> {
        match self {
            Self::Start => start_of(day),
            Self::Due => due_on(day),
        }
    }

    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Due => "Due",
        }
    }
}

impl Pick {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Column => "Move to",
            Self::Priority => "Priority",
            Self::People => "People",
            Self::Labels => "Labels",
            Self::Day(when) | Self::OtherDay(when) => when.words(),
            Self::Estimate => "Estimate",
        }
    }

    /// Whether the choice is over after one tap. People and labels go on.
    pub(super) fn is_one(self) -> bool {
        !matches!(self, Self::People | Self::Labels)
    }
}

impl Seen<'_> {
    pub(super) fn picks(&self, list: &mut List<'_>, id: &Id, pick: Pick) {
        let Some((open, board, card)) = self.find(id) else {
            return;
        };
        let may = match pick {
            Pick::Column => !card.archived && self.may(&board.id, |rights| rights.arrange()),
            _ => self.may_edit(id),
        };
        if !may {
            return;
        }
        match pick {
            Pick::Column => {
                for column in &board.columns {
                    let here = column.id == card.column;
                    let live = open.live();
                    let full = live.is_some_and(|live| live.is_full(column, Some(id)));
                    let key = format!("column {}", column.id);
                    let row = if full && !here {
                        list.row(&key, column.name.as_str(), "Full")
                    } else {
                        let act = Act::MoveTo(id.clone(), column.id.clone());
                        list.tap(&key, column.name.as_str(), "", act, "Move")
                    };
                    one(row, here);
                }
            }
            Pick::Priority => {
                for each in PRIORITIES {
                    let act = Act::Priority(id.clone(), each);
                    let words = priority(each);
                    let row = list.tap(words, words, "", act, "Choose");
                    one(row, card.priority == each);
                }
            }
            Pick::People => {
                let people = self.people(board, &card.assignees);
                if people.is_empty() {
                    list.row("nobody", "Nobody is on this board yet", "");
                }
                for (user, name) in people {
                    let on = card.assignees.contains(&user);
                    let act = Act::Person(id.clone(), user.clone(), !on);
                    let words = if on { "Take off" } else { "Assign" };
                    let row = list.tap(&format!("person {user}"), name, "", act, words);
                    row.check = Some(on);
                }
            }
            Pick::Labels => {
                for label in &board.labels {
                    let on = card.labels.contains(&label.id);
                    let act = Act::Label(id.clone(), label.id.clone(), !on);
                    let words = if on { "Remove" } else { "Add" };
                    let key = format!("label {}", label.id);
                    let row = list.tap(&key, label.name.as_str(), "", act, words);
                    (row.check, row.color) = (Some(on), Some(label.color.clone()));
                }
                if board.labels.is_empty() {
                    list.row("none", "This board has no labels yet", "");
                }
                if self.may(&board.id, |rights| rights.change_board()) {
                    let act = Act::Open(Pane::Labels(board.id.clone()));
                    list.tap("labels", "Change the labels", "", act, "Open");
                }
            }
            Pick::Day(when) => {
                let set = match when {
                    When::Start => card.start_at,
                    When::Due => card.due_at,
                };
                let now = self.now.server;
                let is_set = |at: Option<i64>| at.is_some() && set.map(day_of) == at.map(day_of);
                let mut is_other = set.is_some();
                for (key, words, days) in [
                    ("today", "Today", 0),
                    ("tomorrow", "Tomorrow", 1),
                    ("week", "In a week", 7),
                ] {
                    let own = day_of(now + days * DAY);
                    let at = when.at(&own);
                    is_other &= !is_set(at);
                    let detail = at.map(|at| day(at, now)).unwrap_or_default();
                    let act = Act::Day(id.clone(), when, Some(own));
                    one(list.tap(key, words, detail, act, "Choose"), is_set(at));
                }
                let act = Act::Open(Pane::Pick(id.clone(), Pick::OtherDay(when)));
                let detail = set.filter(|_| is_other).map(|at| day(at, now));
                let detail = detail.unwrap_or_default();
                one(
                    list.tap("other", "Another day…", detail, act, "Choose"),
                    is_other,
                );
                let act = Act::Day(id.clone(), when, None);
                one(
                    list.tap("none", "No date", "", act, "Choose"),
                    set.is_none(),
                );
            }
            // The app shows the calendar of the phone for this.
            Pick::OtherDay(_) => {}
            Pick::Estimate => {
                let set = card.estimate_minutes.map(|minutes| minutes.round() as u32);
                for minutes in ESTIMATES {
                    let act = Act::Estimate(id.clone(), Some(minutes));
                    let words = duration(i64::from(minutes) * 60_000);
                    let row = list.tap(&format!("{minutes}"), words, "", act, "Choose");
                    one(row, set == Some(minutes));
                }
                let act = Act::Open(Pane::Write(Text::Estimate(id.clone())));
                let is_other = set.is_some_and(|set| !ESTIMATES.contains(&set));
                let detail = set.filter(|_| is_other);
                let detail = detail.map(|set| duration(i64::from(set) * 60_000));
                let detail = detail.unwrap_or_default();
                one(
                    list.tap("other", "Another estimate…", detail, act, "Write"),
                    is_other,
                );
                let act = Act::Estimate(id.clone(), None);
                one(list.tap("none", "None", "", act, "Choose"), set.is_none());
            }
        }
    }

    /// The day that the calendar begins with: the one that is set, or today.
    pub(super) fn first_day(&self, id: &Id, when: When) -> Option<String> {
        let (_, _, card) = self.find(id)?;
        let set = match when {
            When::Start => card.start_at,
            When::Due => card.due_at,
        };
        Some(day_of(set.unwrap_or(self.now.server)))
    }
}

impl Client {
    /// Someone chose this day, `2026-12-28`, in the calendar that [`Shape::day`] asked for.
    ///
    /// [`Shape::day`]: crate::view::Shape::day
    pub fn choose_day(&mut self, day: &str, now: Now) -> Vec<Do> {
        let Some(crate::Pane::Board(Pane::Pick(card, Pick::OtherDay(when)))) =
            self.panes.top().cloned()
        else {
            return vec![];
        };
        let Some(here) = self.panes.here().copied() else {
            return vec![];
        };
        // The list of days below it is done with too, because both are menus.
        let act = Act::Day(card, when, Some(day.to_owned()));
        self.act(&super::action(here, act), &Typed::default(), now)
    }
}
