//! One card in its column, with what someone can do to it from there.

use aulora_api::{
    Id,
    board::{CardSummary, Priority},
};
use aulora_boards::{Key, NewCard};
use aulora_client_board::{Change, Slot, Step};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, KeyboardButton, PromptButton,
    PromptLevel, SharedString, Window, div, prelude::*, px,
};

use super::{
    BoardView,
    drag::{DragCard, Ghost},
    sentence,
};
use crate::desk::{col, due, label, priority_name, row, small, tag};

pub(crate) fn title(card: &CardSummary) -> SharedString {
    if card.damaged {
        "A card that can’t be read".into()
    } else {
        card.title.clone().into()
    }
}

/// What someone can do with a card in its column.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open,
    /// Puts oneself on the card, or takes oneself off.
    Take(bool),
    /// To the end of this column.
    To(String),
    Step(Step),
    Archive,
    Delete,
}

impl BoardView {
    pub(super) fn tile(
        &mut self,
        lane: usize,
        at: usize,
        stop: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = self.lanes.get(lane).and_then(|lane| lane.rows.get(at));
        let Some(key) = row.map(|row| row.key.clone()) else {
            return div().into_any_element();
        };
        let drawn = match &key {
            Key::Card(card) => self.card_tile(&key, card, (lane, at), stop, w, cx),
            Key::New(number) => {
                let open = self.open(cx);
                let new = open.and_then(|open| open.new_card(*number)).cloned();
                new.map(|new| self.new_tile(&key, &new, stop == Some(at), w, cx))
            }
        };
        let drawn = drawn.unwrap_or_else(|| div().into_any_element());
        div().w_full().px_2().pb_2().child(drawn).into_any_element()
    }

    fn card_tile(
        &self,
        key: &Key,
        id: &Id,
        (lane, at): (usize, usize),
        stop: Option<usize>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let colors = self.desk.colors(cx);
        let card = self.card(id, cx)?;
        let board = self.board(cx)?;
        let focus = self.focus.get(key)?;
        let title = title(card);
        let now = self.desk.now(cx).server;
        let people = card.assignees.iter().map(|one| self.desk.name(one, cx));
        let people: Vec<SharedString> = people.collect();
        let labels = board
            .labels
            .iter()
            .filter(|label| card.labels.contains(&label.id));
        let labels: Vec<_> = labels.collect();
        let mut marks: Vec<(String, bool)> = vec![];
        if card.priority != Priority::None {
            marks.push((priority_name(card.priority).to_owned(), false));
        }
        marks.extend(card.due_at.map(|at| due(at, now)));
        if card.checklist_total > 0 {
            let done = format!("{} of {} done", card.checklist_done, card.checklist_total);
            marks.push((done, false));
        }
        if card.files > 0 {
            let files = if card.files == 1 { "file" } else { "files" };
            marks.push((format!("{} {files}", card.files), false));
        }
        if card.timer.running.is_some() {
            marks.push(("Clock runs".to_owned(), false));
        }
        let waits = self.open(cx)?.is_waiting(id);
        let lifted = self.lifted.as_ref() == Some(id);
        let late = |(words, late): &(String, bool)| {
            if *late {
                format!("{words}, too late")
            } else {
                words.clone()
            }
        };
        let spoken = sentence(
            [title.to_string()]
                .into_iter()
                .chain(marks.iter().map(late))
                .chain(people.iter().map(ToString::to_string))
                .chain(labels.iter().map(|label| label.name.clone()))
                .chain(waits.then(|| "not saved yet".to_owned()))
                .chain(lifted.then(|| "picked up".to_owned())),
        );
        let here = focus.contains_focused(w, cx);
        let pointed = self.pointed.as_ref() == Some(key);
        let menu = self.menu.as_ref() == Some(id);
        let tab = focus.clone().tab_stop(here || stop == Some(at));
        let over = self
            .over
            .as_ref()
            .is_some_and(|over| over.lane == lane && over.before.as_ref() == Some(id));
        let (own, hovered) = (id.clone(), key.clone());
        let ghost = title.clone();
        let drag = DragCard {
            model: self.desk.model.entity_id(),
            board: self.id.clone(),
            card: id.clone(),
        };
        let arranges = self.arranges(cx).is_ok();
        let name = self.desk.id(&format!("card.{id}"));
        let size = self.lanes[lane].rows.len();
        let tags = marks.iter().map(|mark| {
            let words = late(mark);
            // The words say it too, for whoever sees no difference in color.
            tag(colors, words).when(mark.1, |x| {
                x.border_color(kit::color(colors.danger))
                    .text_color(kit::color(colors.danger))
            })
        });
        let tags: Vec<Div> = tags.collect();
        let labels = labels
            .iter()
            .map(|own| label(colors, &own.name, &own.color));
        let labels: Vec<Div> = labels.collect();
        let faces = people.iter().map(|name| {
            row()
                .gap_1()
                .min_w_0()
                .child(kit::face(colors, name, 5))
                .child(small(colors, name.clone()).truncate())
        });
        let faces: Vec<Div> = faces.collect();
        let more = (here || pointed || menu).then(|| {
            let card = id.clone();
            let button = kit::button(
                colors,
                self.desk.id(&format!("card.more.{id}")),
                "More",
                Kind::Other,
                true,
            )
            .aria_label(format!("What to do with {title}"))
            .aria_expanded(menu)
            .min_h(kit::space(6))
            .px_2()
            .text_size(kit::small())
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = this.menu.as_ref() == Some(&card);
                this.menu = (!open).then(|| card.clone());
                this.current = Some(Key::Card(card.clone()));
                cx.stop_propagation();
                cx.notify();
            }));
            div().absolute().top_1().right_1().child(button)
        });
        let tile = kit::item(colors, name, spoken, &tab)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(size)
            .aria_keyshortcuts("Enter Space")
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .p_2()
            .rounded(kit::space(1))
            .border_1()
            .border_color(kit::color(colors.border))
            .bg(kit::color(colors.surface_2))
            .cursor_pointer()
            .hover(|x| x.border_color(kit::color(colors.control)))
            .when(lifted, |x| {
                x.border_color(kit::color(colors.accent))
                    .bg(kit::color(colors.surface_3))
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.pointed = Some(hovered.clone());
                } else if this.pointed.as_ref() == Some(&hovered) {
                    this.pointed = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                this.current = Some(Key::Card(own.clone()));
                let space = matches!(
                    event,
                    ClickEvent::Keyboard(key) if key.button == KeyboardButton::Space
                );
                if space || this.lifted.as_ref() == Some(&own) {
                    this.lift(own.clone(), cx);
                } else {
                    let desk = this.desk.clone();
                    desk.go("card", &own, event, w, cx);
                }
            }))
            .when(arranges, |x| {
                x.on_drag(drag, move |_, _, _, cx| {
                    cx.new(|_| Ghost(ghost.clone(), colors))
                })
            })
            .child(div().w_full().pr(kit::space(10)).child(title.clone()))
            .when(!labels.is_empty(), |x| {
                x.child(row().flex_wrap().gap_2().children(labels))
            })
            .when(!tags.is_empty(), |x| {
                x.child(row().flex_wrap().gap_1().children(tags))
            })
            .when(!faces.is_empty(), |x| {
                x.child(row().flex_wrap().gap_2().children(faces))
            })
            .when(waits, |x| x.child(small(colors, "Not saved yet")))
            .when(menu, |x| x.child(self.menu(id, &title, cx)))
            .children(more);
        Some(
            div()
                .w_full()
                .when(over, |x| {
                    x.child(
                        div()
                            .w_full()
                            .h(px(2.))
                            .mb_1()
                            .bg(kit::color(colors.accent)),
                    )
                })
                .child(tile)
                .into_any_element(),
        )
    }

    /// A card that isn't on the server yet.
    fn new_tile(
        &self,
        key: &Key,
        new: &NewCard,
        stop: bool,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.desk.colors(cx);
        let Some(focus) = self.focus.get(key) else {
            return div().into_any_element();
        };
        let words = new.problem.clone();
        let failed = words.is_some();
        let words = words.unwrap_or_else(|| "Not saved yet".to_owned());
        let id = |part: &str| self.desk.id(&format!("new.{part}.{}", new.number));
        let spoken = format!("{}, {words}", new.title);
        let tab = focus
            .clone()
            .tab_stop(stop || focus.contains_focused(w, cx));
        let (number, title) = (new.number, new.title.clone());
        let button = |part: &str, name: &'static str| {
            kit::button(colors, id(part), name, Kind::Quiet, true)
                .aria_label(format!("{name}: {title}"))
        };
        kit::item(colors, id("card"), spoken, &tab)
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .p_2()
            .rounded(kit::space(1))
            .border_1()
            .border_color(kit::color(colors.control))
            .child(kit::text(new.title.clone()))
            .child(kit::status(colors, id("state"), words, failed))
            .when(failed, |x| {
                x.child(
                    row()
                        .gap_2()
                        .child(button("again", "Try again").on_click(cx.listener(
                            move |this, _, _, cx| {
                                let (desk, id) = (this.desk.clone(), this.id.clone());
                                desk.with(cx, |boards, now| boards.retry_card(&id, number, now));
                            },
                        )))
                        .child(button("drop", "Discard").on_click(cx.listener(
                            move |this, _, _, cx| {
                                let (desk, id) = (this.desk.clone(), this.id.clone());
                                desk.with(cx, |boards, now| boards.drop_card(&id, number, now));
                            },
                        ))),
                )
            })
            .into_any_element()
    }

    fn actions(&self, id: &Id, cx: &App) -> Vec<(Action, String)> {
        let mut all = vec![(Action::Open, "Open".to_owned())];
        let (Some(boards), Some(card), Some(open)) =
            (self.desk.boards(cx), self.card(id, cx), self.open(cx))
        else {
            return all;
        };
        let now = self.desk.now(cx);
        let may_edit = boards.may_card(id, now, |rights, card| rights.edit(card));
        if may_edit.is_ok()
            && let Some(account) = self.desk.model.read(cx).access().workspace(cx)
        {
            let mine = card.assignees.contains(&account.kept.user);
            let words = if mine {
                "Take me off"
            } else {
                "Take this card"
            };
            all.push((Action::Take(!mine), words.to_owned()));
        }
        if self.arranges(cx).is_ok() {
            if let Some(live) = open.live() {
                for (step, words) in [
                    (Step::Top, "Move to the top"),
                    (Step::Bottom, "Move to the bottom"),
                ] {
                    if live.step(id, step).is_some() {
                        all.push((Action::Step(step), words.to_owned()));
                    }
                }
                for column in &live.board().columns {
                    let held = live.column(&column.id);
                    let here = held.iter().any(|own| own.id == *id);
                    if !here && !live.is_full(column, None) {
                        let words = format!("Move to {}", column.name);
                        all.push((Action::To(column.id.clone()), words));
                    }
                }
            }
            all.push((Action::Archive, "Archive".to_owned()));
        }
        let manages = boards.may(&self.id, now, |rights| rights.manage());
        if manages.is_ok() {
            all.push((Action::Delete, "Delete…".to_owned()));
        }
        all
    }

    fn menu(&self, id: &Id, title: &str, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let actions = self.actions(id, cx).into_iter().enumerate();
        let buttons = actions.map(|(at, (action, words))| {
            let name = self.desk.id(&format!("card.do.{id}.{at}"));
            let own = id.clone();
            kit::button(colors, name, words.clone(), Kind::Quiet, true)
                .aria_label(format!("{words}: {title}"))
                .justify_start()
                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    this.act(&own, action.clone(), event, w, cx);
                }))
        });
        col()
            .w_full()
            .pt_1()
            .border_t_1()
            .border_color(kit::color(colors.border))
            .children(buttons.collect::<Vec<_>>())
    }

    fn act(
        &mut self,
        card: &Id,
        action: Action,
        event: &ClickEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        // The keyboard stays with the card, wherever it goes.
        self.target = Some(Key::Card(card.clone()));
        cx.notify();
        let desk = self.desk.clone();
        match action {
            Action::Open => {
                self.target = None;
                desk.go("card", card, event, w, cx);
            }
            Action::Take(on) => {
                let account = desk.model.read(cx).access().workspace(cx);
                let Some(me) = account.map(|account| account.kept.user.clone()) else {
                    return;
                };
                desk.with(cx, |boards, now| {
                    boards.change(card, Change::Person(me, on), now)
                });
            }
            Action::To(column) => {
                let to = Slot {
                    column,
                    before: None,
                };
                desk.with(cx, |boards, now| boards.go(card, to, now));
            }
            Action::Step(step) => self.step(card, step, cx),
            Action::Archive => {
                desk.with(cx, |boards, now| boards.archive_card(card, true, now));
            }
            Action::Delete => delete(&desk, card, w, cx),
        }
    }
}

/// Asks before a card goes for good.
pub(crate) fn delete(desk: &crate::desk::Desk, card: &Id, w: &mut Window, cx: &mut App) {
    let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Delete")];
    let answer = w.prompt(
        PromptLevel::Warning,
        "Delete this card?",
        Some("Its comments and files go with it. It can’t be brought back."),
        &answers,
        cx,
    );
    let (desk, card) = (desk.clone(), card.clone());
    cx.spawn(async move |cx| {
        if matches!(answer.await, Ok(1)) {
            cx.update(|cx| desk.with(cx, |boards, now| boards.delete_card(&card, now)));
        }
    })
    .detach();
}
