//! How a card stands: its column, who has it, its labels, priority, dates and time.

use aulora_api::board::{Card, Priority};
use aulora_boards::meanwhile;
use aulora_client_board::{
    Change, Slot, Step,
    day::{day_of, due_on, start_of},
    tracked_ms,
};
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    App, Context, Div, Focusable as _, KeyDownEvent, SharedString, Subscription, Window, prelude::*,
};

use super::{CardView, Choosing};
use crate::desk::{
    Desk, PRIORITIES, choice, col, date, due, enters, label, priority_name, read_as, row, spent,
    toggle,
};

const NO_DAY: &str = "Write the day like 2027-03-14.";
const NO_NUMBER: &str = "Write a number of minutes, such as 90.";

/// What one of the fields is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Start,
    Due,
    Estimate,
}

struct Fact {
    kept: Kept,
    field: Field,
    /// What the card has.
    saved: SharedString,
    problem: Option<SharedString>,
}

/// The fields for what is saved with Enter, or with a button beside it.
pub(super) struct Facts {
    all: Vec<Fact>,
    _follows: Vec<Subscription>,
}

fn words(kept: Kept, card: &Card) -> String {
    let card = &card.summary;
    let text = match kept {
        Kept::Start => card.start_at.map(day_of),
        Kept::Due => card.due_at.map(day_of),
        Kept::Estimate => card.estimate_minutes.map(|minutes| minutes.to_string()),
    };
    text.unwrap_or_default()
}

/// What someone wrote there, as a change of the card.
fn change(kept: Kept, text: &str) -> Result<Change, &'static str> {
    let text = text.trim();
    let day = |of: fn(&str) -> Option<i64>| match text {
        "" => Ok(None),
        day => of(day).filter(|at| *at >= 0).map(Some).ok_or(NO_DAY),
    };
    match kept {
        Kept::Start => day(start_of).map(Change::Start),
        Kept::Due => day(due_on).map(Change::Due),
        Kept::Estimate if text.is_empty() => Ok(Change::Estimate(None)),
        Kept::Estimate => {
            let minutes = text.parse::<f64>().ok();
            let minutes = minutes.filter(|minutes| minutes.is_finite() && *minutes >= 0.);
            minutes
                .map(|minutes| Change::Estimate(Some(minutes)))
                .ok_or(NO_NUMBER)
        }
    }
}

/// Whether someone wrote something here that is neither what was saved `before` nor what is `now`.
fn is_other(kept: Kept, mine: &str, before: &str, now: &str) -> bool {
    let mine_means = change(kept, mine);
    mine.trim() != before && (mine_means.is_err() || mine_means != change(kept, now))
}

impl Facts {
    pub fn new(desk: &Desk, cx: &mut Context<CardView>) -> Self {
        let field = |kept, id: &str, label: &'static str, hint: &'static str, cx: &mut App| Fact {
            kept,
            field: Field::line(desk.id(id), label, cx).placeholder(hint, cx),
            saved: SharedString::default(),
            problem: None,
        };
        let all = vec![
            field(Kept::Start, "fact.start", "Starts on", "2027-03-01", cx),
            field(Kept::Due, "fact.due", "Due on", "2027-03-14", cx),
            field(
                Kept::Estimate,
                "fact.estimate",
                "Estimate in minutes",
                "90",
                cx,
            ),
        ];
        let follows = all
            .iter()
            .map(|fact| fact.field.observe(cx, |_, cx| cx.notify()))
            .collect();
        Self {
            all,
            _follows: follows,
        }
    }

    /// The card has something else now. What someone is writing stays, and says so.
    pub fn follow(&mut self, card: Option<&Card>, cx: &mut App) {
        for fact in &mut self.all {
            let now =
                SharedString::from(card.map(|card| words(fact.kept, card)).unwrap_or_default());
            if now == fact.saved {
                continue;
            }
            let before = std::mem::replace(&mut fact.saved, now.clone());
            let mine = fact.field.value(cx);
            if card.is_none() || !is_other(fact.kept, &mine, &before, &now) {
                fact.problem = None;
                fact.field.set_value(now, cx);
            } else {
                fact.problem = Some(meanwhile(&now).into());
            }
        }
    }

    /// What the field at this place changes, if anything.
    fn take(&mut self, at: usize, cx: &App) -> Option<Change> {
        let fact = &mut self.all[at];
        let text = fact.field.value(cx);
        if text.trim() == fact.saved.as_ref() {
            return None;
        }
        match change(fact.kept, &text) {
            Ok(change) => {
                fact.problem = None;
                Some(change)
            }
            Err(why) => {
                fact.problem = Some(why.into());
                None
            }
        }
    }

    /// Enter in one of the fields.
    pub fn key(&mut self, event: &KeyDownEvent, w: &Window, cx: &App) -> Option<Change> {
        let at = self
            .all
            .iter()
            .position(|fact| enters(event, &fact.field, w, cx))?;
        self.take(at, cx)
    }

    pub fn has_focus(&self, w: &Window, cx: &App) -> bool {
        let mut all = self.all.iter();
        all.any(|fact| fact.field.focus_handle(cx).is_focused(w))
    }
}

impl CardView {
    fn save_fact(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(change) = self.facts.take(at, cx) {
            self.change(change, cx);
        }
        cx.notify();
    }

    fn choose(&mut self, what: Choosing, cx: &mut Context<Self>) {
        self.choosing = (self.choosing != Some(what)).then_some(what);
        if self.choosing == Some(Choosing::People) {
            self.picker.update(cx, |picker, cx| picker.begin(cx));
        }
        cx.notify();
    }

    fn chooser(
        &self,
        what: Choosing,
        id: &str,
        words: &'static str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let open = self.choosing == Some(what);
        let words = if open { "Done" } else { words };
        kit::button(
            self.desk.colors(cx),
            self.desk.id(id),
            words,
            Kind::Other,
            true,
        )
        .aria_expanded(open)
        .on_click(cx.listener(move |this, _, _, cx| this.choose(what, cx)))
    }

    /// In which column it is.
    pub(super) fn stands(&self, card: &Card, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let part = self.section("column", "Column");
        let boards = self.desk.boards(cx);
        let open = boards.and_then(|boards| boards.board(&card.board));
        let live = open.and_then(aulora_boards::Open::live);
        let Some(live) = live else {
            let id = self.desk.id("stands.loading");
            return part.child(kit::note(colors, id, "Loading…"));
        };
        if card.summary.archived {
            let id = self.desk.id("stands.archived");
            return part.child(kit::paragraph(id, "It is archived."));
        }
        let columns = &live.board().columns;
        let here = columns.iter().find(|column| {
            let held = live.column(&column.id);
            held.iter().any(|own| own.id == self.id)
        });
        let name = here.map(|column| column.name.clone()).unwrap_or_default();
        let now = self.desk.now(cx);
        let arranges = boards.is_some_and(|boards| {
            boards
                .may(&card.board, now, |rights| rights.arrange())
                .is_ok()
        });
        let choosing = self.choosing == Some(Choosing::Column) && arranges;
        let options = columns.iter().filter(|_| choosing).map(|column| {
            let chosen = here.is_some_and(|here| here.id == column.id);
            let full = !chosen && live.is_full(column, Some(&self.id));
            let id = self.desk.id(&format!("to.{}", column.id));
            let words = if full {
                format!("{} is full", column.name)
            } else {
                column.name.clone()
            };
            let to = column.id.clone();
            choice(colors, id, words, chosen).when(!chosen && !full, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| {
                    this.choosing = None;
                    let slot = Slot {
                        column: to.clone(),
                        before: None,
                    };
                    let id = this.id.clone();
                    let desk = this.desk.clone();
                    desk.with(cx, |boards, now| boards.go(&id, slot, now));
                    cx.notify();
                }))
            })
        });
        let options: Vec<_> = options.collect();
        let step = |id: &str, step: Step, words: &'static str| {
            let can = live.step(&self.id, step).is_some();
            kit::button(colors, self.desk.id(id), words, Kind::Quiet, can).when(can, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.step(step, cx)))
            })
        };
        part.child(kit::paragraph(self.desk.id("stands.in"), name))
            .when(arranges, |x| {
                x.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(self.chooser(Choosing::Column, "card.move", "Move", cx))
                        .child(step("card.top", Step::Top, "To the top"))
                        .child(step("card.bottom", Step::Bottom, "To the bottom")),
                )
            })
            .children(options)
    }

    /// Who works on it.
    pub(super) fn people(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let on_it = &card.summary.assignees;
        let nobody = on_it.is_empty().then(|| {
            let id = self.desk.id("people.none");
            kit::note(colors, id, "Nobody has this card.")
        });
        let names = on_it.iter().map(|person| {
            let name = self.desk.name(person, cx);
            let shown = row()
                .gap_2()
                .child(kit::face(colors, &name, 6))
                .child(kit::text(name.clone()).min_w_0().truncate());
            read_as(self.desk.id(&format!("has.{person}")), name, shown)
        });
        let names: Vec<_> = names.collect();
        let part = self
            .section("people", "People")
            .children(nobody)
            .children(names);
        if self.edits(cx).is_err() {
            return part;
        }
        let account = self.desk.model.read(cx).access().workspace(cx);
        let me = account.map(|account| account.kept.user.clone());
        let mine = me.as_ref().is_some_and(|me| on_it.contains(me));
        let words = if mine {
            "Take me off"
        } else {
            "Take this card"
        };
        let take = me.map(|me| {
            kit::button(colors, self.desk.id("card.take"), words, Kind::Other, true).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change(Change::Person(me.clone(), !mine), cx);
                }),
            )
        });
        // Only its members can have the cards of a private board.
        let members = self.board(cx).filter(|board| board.private);
        let members = members.map(|board| board.members.as_slice());
        let choosing = (self.choosing == Some(Choosing::People)).then(|| {
            let choose = |this: &mut Self, person, on, cx: &mut Context<Self>| {
                this.change(Change::Person(person, on), cx);
            };
            self.picker.read(cx).show(members, on_it, choose, w, cx)
        });
        part.child(row().flex_wrap().gap_2().children(take).child(self.chooser(
            Choosing::People,
            "card.people",
            "Choose people",
            cx,
        )))
        .children(choosing)
    }

    pub(super) fn labels(&self, card: &Card, cx: &Context<Self>) -> Option<Div> {
        let board = self.board(cx).filter(|board| !board.labels.is_empty())?;
        let colors = self.desk.colors(cx);
        let on_it = &card.summary.labels;
        let own = board
            .labels
            .iter()
            .filter(|label| on_it.contains(&label.id));
        let own = own.map(|own| {
            let shown = label(colors, &own.name, &own.color);
            read_as(
                self.desk.id(&format!("has.label.{}", own.id)),
                own.name.clone(),
                shown,
            )
        });
        let own: Vec<_> = own.collect();
        let nothing = own.is_empty().then(|| {
            let id = self.desk.id("labels.none");
            kit::note(colors, id, "No labels.")
        });
        let edits = self.edits(cx).is_ok();
        let choosing = self.choosing == Some(Choosing::Labels) && edits;
        let options = board.labels.iter().filter(|_| choosing).map(|own| {
            let on = on_it.contains(&own.id);
            let id = self.desk.id(&format!("label.{}", own.id));
            let label = own.id.clone();
            toggle(colors, id, own.name.clone(), on).on_click(cx.listener(move |this, _, _, cx| {
                this.change(Change::Label(label.clone(), !on), cx);
            }))
        });
        let options: Vec<_> = options.collect();
        Some(
            self.section("labels", "Labels")
                .children(nothing)
                .child(row().flex_wrap().gap_2().children(own))
                .when(edits, |x| {
                    x.child(row().child(self.chooser(
                        Choosing::Labels,
                        "card.labels",
                        "Choose labels",
                        cx,
                    )))
                })
                .children(options),
        )
    }

    /// Priority, dates and the estimate.
    pub(super) fn dates(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let part = self.section("facts", "Plan");
        let summary = &card.summary;
        let now = self.desk.now(cx).server;
        let when = summary.due_at.map(|at| {
            let (words, late) = due(at, now);
            let words = if late {
                format!("{words}, too late")
            } else {
                words
            };
            kit::paragraph(self.desk.id("fact.when"), words)
        });
        if self.edits(cx).is_err() {
            let mut facts = vec![priority_name(summary.priority).to_owned()];
            facts.extend(summary.start_at.map(|at| format!("Starts {}", date(at))));
            facts.extend(
                summary
                    .estimate_minutes
                    .map(|minutes| format!("Estimate: {}", spent(minutes as i64))),
            );
            return part
                .children(when)
                .child(kit::paragraph(self.desk.id("fact.all"), facts.join(", ")));
        }
        let priorities = PRIORITIES.into_iter().map(|priority: Priority| {
            let chosen = summary.priority == priority;
            let name = priority_name(priority);
            choice(
                colors,
                self.desk.id(&format!("priority.{name}")),
                name,
                chosen,
            )
            .min_h(kit::space(7))
            .px_2()
            .when(!chosen, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| {
                    this.change(Change::Priority(priority), cx);
                }))
            })
        });
        let priorities: Vec<_> = priorities.collect();
        let fields = self.facts.all.iter().enumerate().map(|(at, fact)| {
            let different = fact.field.value(cx).trim() != fact.saved.as_ref();
            let id = format!("fact.{at}");
            let save = different.then(|| {
                kit::button(
                    colors,
                    self.desk.id(&format!("{id}.save")),
                    "Save",
                    Kind::Other,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.save_fact(at, cx)))
            });
            let problem = fact
                .problem
                .clone()
                .map(|why| kit::status(colors, self.desk.id(&format!("{id}.problem")), why, true));
            col()
                .w_full()
                .gap_1()
                .child(
                    row()
                        .items_end()
                        .gap_2()
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(fact.field.show(colors, w, cx)),
                        )
                        .children(save),
                )
                .children(problem)
        });
        let fields: Vec<_> = fields.collect();
        part.children(when)
            .child(row().flex_wrap().gap_1().children(priorities))
            .children(fields)
    }

    /// How long people worked on it. Everyone has one clock for all boards.
    pub(super) fn clock(&self, card: &Card, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let timer = &card.summary.timer;
        let now = self.desk.now(cx);
        let time = spent(tracked_ms(timer, now.server) / 60_000);
        let runs = timer.running.as_ref().map(|running| {
            let name = self.desk.name(&running.user, cx);
            let id = self.desk.id("clock.runs");
            kit::paragraph(id, format!("The clock runs for {name}."))
        });
        let boards = self.desk.boards(cx);
        let may = |ask: fn(
            aulora_client_board::Rights<'_>,
            &aulora_api::board::CardSummary,
        ) -> Result<(), aulora_client_board::Refusal>| {
            boards.is_some_and(|boards| boards.may_card(&self.id, now, ask).is_ok())
        };
        let running = timer.running.is_some();
        let can = if running {
            may(|rights, card| rights.stop_timer(card))
        } else {
            may(|rights, card| rights.start_timer(card))
        };
        let words = if running {
            "Stop the clock"
        } else {
            "Start the clock"
        };
        let button = can.then(|| {
            kit::button(colors, self.desk.id("card.clock"), words, Kind::Other, true).on_click(
                cx.listener(move |this, _, _, cx| {
                    let (desk, id) = (this.desk.clone(), this.id.clone());
                    desk.with(cx, |boards, now| {
                        if running {
                            boards.stop_timer(&id, now)
                        } else {
                            boards.start_timer(&id, now)
                        }
                    });
                }),
            )
        });
        self.section("clock", "Time")
            .child(kit::paragraph(self.desk.id("clock.time"), time))
            .children(runs)
            .children(button.map(|button| row().child(button)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_someone_writes_is_a_day_a_number_or_a_reason() {
        assert_eq!(change(Kept::Start, " "), Ok(Change::Start(None)));
        let start = change(Kept::Start, "2026-12-28");
        assert_eq!(start, Ok(Change::Start(Some(1_798_416_000_000))));
        let due = change(Kept::Due, "2026-12-28 ");
        assert_eq!(due, Ok(Change::Due(Some(1_798_502_399_000))));
        // Half a year is typed before the whole one.
        for half in ["2026", "2026-13-01", "0202-12-28", "tomorrow"] {
            assert_eq!(change(Kept::Due, half), Err(NO_DAY), "{half}");
        }
        assert_eq!(
            change(Kept::Estimate, "90"),
            Ok(Change::Estimate(Some(90.)))
        );
        for bad in ["-5", "NaN", "an hour"] {
            assert_eq!(change(Kept::Estimate, bad), Err(NO_NUMBER), "{bad}");
        }
    }

    #[test]
    fn what_someone_writes_is_another_text_only_if_it_means_something_else() {
        let is = |mine, before, now| is_other(Kept::Estimate, mine, before, now);
        assert!(!is("90", "90", "60"), "they wrote nothing");
        assert!(!is("60.0", "90", "60"), "it says the same");
        assert!(is("45", "90", "60") && is("", "90", "60"));
        assert!(is("an ho", "90", "60") && is_other(Kept::Due, "2027-0", "", "2027-03-14"));
    }
}
