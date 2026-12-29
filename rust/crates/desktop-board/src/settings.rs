//! What a board is called, its columns and labels, who can see it, and its end.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    board::{Board, Column, Label, MAX_COLUMNS, MAX_LABELS},
};
use aulora_boards::{BoardSpot, Fresh, Open, Setting, meanwhile};
use aulora_client_board::Refusal;
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, PromptButton, PromptLevel,
    SharedString, Subscription, Window, div, prelude::*,
};

use crate::{
    desk::{Around, Desk, Verb, choice, col, enters, form, label, row, toggle},
    people::Picker,
};

/// To choose from for a label, with their names. All can be told apart, also by most who see
/// fewer colors.
static COLORS: [(&str, &str); 8] = [
    ("Orange", "#c2410c"),
    ("Blue", "#1d4ed8"),
    ("Green", "#15803d"),
    ("Yellow", "#a16207"),
    ("Purple", "#7e22ce"),
    ("Pink", "#be185d"),
    ("Teal", "#0e7490"),
    ("Gray", "#4b5563"),
];

const NO_LIMIT: &str = "Write a number from 1 to 500, or nothing for any number.";

struct Bound {
    field: Field,
    /// What the field and the shared text both had last.
    known: SharedString,
    _follows: Subscription,
}

/// How many cards a column takes at most. It is saved with Enter or a button.
struct Limit {
    field: Field,
    saved: SharedString,
    /// What was sent last. It comes back as what the board has.
    sent: Option<SharedString>,
    problem: Option<SharedString>,
    _follows: Subscription,
}

pub(crate) struct SettingsView {
    desk: Desk,
    id: Id,
    fields: BTreeMap<BoardSpot, Bound>,
    limits: BTreeMap<String, Limit>,
    /// The label whose color someone is choosing.
    coloring: Option<String>,
    picker: Entity<Picker>,
    sharing: bool,
    page: FocusHandle,
    _follows: [Subscription; 3],
}

/// A limit as someone writes it.
fn limit(text: &str) -> Result<Option<u32>, ()> {
    match text.trim() {
        "" => Ok(None),
        number => {
            let number = number.parse().map_err(|_| ())?;
            (1..=500)
                .contains(&number)
                .then_some(Some(number))
                .ok_or(())
        }
    }
}

fn written(limit: Option<u32>) -> SharedString {
    limit
        .map(|limit| limit.to_string())
        .unwrap_or_default()
        .into()
}

/// In front of which column one goes with a step, and nothing if it can't go there.
fn beside(columns: &[Column], at: usize, left: bool) -> Option<Option<String>> {
    if left {
        let before = columns.get(at.checked_sub(1)?)?;
        Some(Some(before.id.clone()))
    } else {
        columns.get(at + 1)?;
        Some(columns.get(at + 2).map(|column| column.id.clone()))
    }
}

impl SettingsView {
    pub fn new(desk: Desk, id: Id, cx: &mut Context<Self>) -> Self {
        let picker = Picker::new(&desk, "share", cx);
        let closing = (desk.clone(), id.clone());
        let follows = [
            cx.observe(&desk.model, |this: &mut Self, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.observe(&picker, |_, _, cx| cx.notify()),
            cx.on_release(move |_, cx| {
                let (desk, id) = &closing;
                desk.with(cx, |boards, now| boards.close(id, now));
            }),
        ];
        desk.with(cx, |boards, now| boards.open(&id, now));
        let mut this = Self {
            desk,
            id,
            fields: BTreeMap::new(),
            limits: BTreeMap::new(),
            coloring: None,
            picker,
            sharing: false,
            page: cx.focus_handle().tab_stop(true),
            _follows: follows,
        };
        this.follow(cx);
        this
    }

    fn open<'a>(&self, cx: &'a App) -> Option<&'a Open> {
        self.desk.boards(cx)?.board(&self.id)
    }

    fn board<'a>(&self, cx: &'a App) -> Option<&'a Board> {
        self.open(cx)?.board()
    }

    fn set(&self, setting: Setting, cx: &mut App) {
        let id = self.id.clone();
        self.desk
            .with(cx, |boards, now| boards.set(&id, setting, now));
    }

    // Texts.

    /// A field for every text that the board has now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(board) = self.board(cx) else {
            self.fields.clear();
            self.limits.clear();
            return;
        };
        let columns = board.columns.iter();
        let limits: Vec<(String, String, Option<u32>)> = columns
            .map(|own| (own.id.clone(), own.name.clone(), own.wip_limit))
            .collect();
        let columns = limits.iter().map(|(id, ..)| BoardSpot::Column(id.clone()));
        let labels = board.labels.iter();
        let labels = labels.map(|own| BoardSpot::Label(own.id.clone()));
        let spots: Vec<BoardSpot> = [
            BoardSpot::Name,
            BoardSpot::Description,
            BoardSpot::NewColumn,
            BoardSpot::NewLabel,
        ]
        .into_iter()
        .chain(columns)
        .chain(labels)
        .collect();
        self.fields.retain(|spot, _| spots.contains(spot));
        for spot in spots {
            if !self.fields.contains_key(&spot) {
                self.bind(spot.clone(), cx);
            }
            let text = self.open(cx).map(|open| open.text(&spot).to_owned());
            let text = SharedString::from(text.unwrap_or_default());
            if let Some(bound) = self.fields.get_mut(&spot)
                && bound.known != text
            {
                bound.known = text.clone();
                let field = bound.field.clone();
                field.set_value(text, cx);
            }
        }
        self.limits
            .retain(|column, _| limits.iter().any(|(id, ..)| id == column));
        for (column, name, now) in limits {
            let now = written(now);
            if let Some(own) = self.limits.get_mut(&column) {
                if own.saved != now {
                    let before = std::mem::replace(&mut own.saved, now.clone());
                    let mine = own.field.value(cx);
                    let mine = mine.trim();
                    // What someone has typed since they saved stays.
                    if mine == before.as_ref() || mine == now.as_ref() {
                        own.problem = None;
                        own.field.set_value(now, cx);
                    } else if own.sent.take().as_ref() != Some(&now) {
                        own.problem = Some(meanwhile(&now).into());
                    }
                }
                continue;
            }
            let id = self.desk.id(&format!("limit.{column}"));
            let words = format!("Cards at most in {name}");
            let field = Field::line(id, words, cx).placeholder("Any number", cx);
            field.set_value(now.clone(), cx);
            let own = Limit {
                _follows: field.observe(cx, |_, cx| cx.notify()),
                field,
                saved: now,
                sent: None,
                problem: None,
            };
            self.limits.insert(column, own);
        }
    }

    fn bind(&mut self, spot: BoardSpot, cx: &mut Context<Self>) {
        let id = self.desk.id(&format!("set.{}", part(&spot)));
        let field = match &spot {
            BoardSpot::Name => Field::line(id, "Name of the board", cx),
            BoardSpot::Description => Field::text(id, "What it is for", 6, cx),
            BoardSpot::Column(_) => Field::line(id, "Name of the column", cx),
            BoardSpot::NewColumn => Field::line(id, "New column", cx),
            BoardSpot::Label(_) => Field::line(id, "Name of the label", cx),
            BoardSpot::NewLabel => Field::line(id, "New label", cx),
            BoardSpot::NewCard(_) => Field::line(id, "New card", cx),
        };
        let own = spot.clone();
        let follows = field.observe(cx, move |this: &mut Self, cx| this.typed(&own, cx));
        let bound = Bound {
            field,
            known: SharedString::default(),
            _follows: follows,
        };
        self.fields.insert(spot, bound);
    }

    fn typed(&mut self, spot: &BoardSpot, cx: &mut Context<Self>) {
        let Some(bound) = self.fields.get_mut(spot) else {
            return;
        };
        let text = bound.field.value(cx);
        if text != bound.known {
            bound.known = text.clone();
            let (desk, id) = (self.desk.clone(), self.id.clone());
            desk.with(cx, |boards, now| {
                boards.write_board(&id, spot, text.to_string(), now)
            });
        }
        cx.notify();
    }

    fn act(&mut self, spot: &BoardSpot, verb: Verb, cx: &mut Context<Self>) {
        let (desk, id) = (self.desk.clone(), self.id.clone());
        desk.with(cx, |boards, now| match verb {
            Verb::Save => boards.save_board(&id, spot, now),
            Verb::Discard => boards.discard_board(&id, spot, now),
            Verb::Replace => boards.replace_board(&id, spot, now),
        });
        cx.notify();
    }

    fn save_limit(&mut self, column: &str, cx: &mut Context<Self>) {
        let Some(own) = self.limits.get_mut(column) else {
            return;
        };
        let wanted = limit(&own.field.value(cx));
        own.problem = wanted.is_err().then(|| NO_LIMIT.into());
        if let Ok(limit) = wanted {
            own.sent = Some(written(limit));
            let id = column.to_owned();
            self.set(Setting::Limit { id, limit }, cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let spot = self.fields.iter().find_map(|(spot, own)| {
            let is_text = *spot == BoardSpot::Description;
            (!is_text && enters(event, &own.field, w, cx)).then(|| spot.clone())
        });
        if let Some(spot) = spot {
            self.act(&spot, Verb::Save, cx);
            return cx.stop_propagation();
        }
        let column = self
            .limits
            .iter()
            .find_map(|(column, own)| enters(event, &own.field, w, cx).then(|| column.clone()));
        if let Some(column) = column {
            self.save_limit(&column, cx);
            cx.stop_propagation();
        }
    }

    /// A field with how far its text is. `action` is what saves it.
    fn text(
        &self,
        spot: &BoardSpot,
        what: &str,
        action: &'static str,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let bound = self.fields.get(spot)?;
        let open = self.open(cx)?;
        let around = Around {
            desk: &self.desk,
            id: format!("set.{}", part(spot)),
            action,
            what,
            form: open.form(spot),
            theirs: open.saved(spot),
            closes: false,
        };
        let field = bound.field.show(self.desk.colors(cx), w, cx);
        let own = spot.clone();
        let act = move |this: &mut Self, verb, _: &mut Window, cx: &mut Context<Self>| {
            this.act(&own, verb, cx);
        };
        Some(form(around, field.into_any_element(), act, cx))
    }

    // Drawing.

    fn section(&self, name: &str, words: &'static str) -> Div {
        col().w_full().gap_3().child(kit::section(
            self.desk.id(&format!("set.part.{name}")),
            words,
        ))
    }

    fn column(
        &self,
        board: &Board,
        at: usize,
        column: &Column,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.desk.colors(cx);
        let id = |part: &str| self.desk.id(&format!("set.column.{part}.{}", column.id));
        let spot = BoardSpot::Column(column.id.clone());
        let step = |part: &str, words: &'static str, left: bool| {
            let to = beside(&board.columns, at, left);
            let ready = to.is_some();
            let own = column.id.clone();
            kit::button(colors, id(part), words, Kind::Quiet, ready)
                .aria_label(format!("{words}: {}", column.name))
                .when_some(to, |x, before| {
                    x.on_click(cx.listener(move |this, _, _, cx| {
                        let (id, before) = (own.clone(), before.clone());
                        this.set(Setting::MoveColumn { id, before }, cx);
                    }))
                })
        };
        let gone = column.id.clone();
        let own = self.limits.get(&column.id).map(|own| {
            let different = own.field.value(cx).trim() != own.saved.as_ref();
            let column = column.id.clone();
            let problem = own.problem.clone();
            let problem = problem.map(|why| kit::status(colors, id("problem"), why, true));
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
                                .child(own.field.show(colors, w, cx)),
                        )
                        .when(different, |x| {
                            x.child(
                                kit::button(
                                    colors,
                                    id("limit"),
                                    "Save the limit",
                                    Kind::Other,
                                    true,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.save_limit(&column, cx);
                                    },
                                )),
                            )
                        }),
                )
                .children(problem)
        });
        self.framed(cx)
            .children(self.text(&spot, "name", "Save the name", w, cx))
            .children(own)
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(step("left", "To the left", true))
                    .child(step("right", "To the right", false))
                    .child(
                        kit::button(colors, id("remove"), "Remove", Kind::Quiet, true)
                            .aria_label(format!("Remove the column {}", column.name))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = gone.clone();
                                this.set(Setting::RemoveColumn { id }, cx);
                            })),
                    ),
            )
    }

    fn framed(&self, cx: &App) -> Div {
        let colors = self.desk.colors(cx);
        col()
            .w_full()
            .gap_2()
            .p_3()
            .rounded(kit::space(2))
            .border_1()
            .border_color(kit::color(colors.border))
    }

    fn label(&self, own: &Label, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let id = |part: &str| self.desk.id(&format!("set.label.{part}.{}", own.id));
        let spot = BoardSpot::Label(own.id.clone());
        let choosing = self.coloring.as_ref() == Some(&own.id);
        let (colored, gone) = (own.id.clone(), own.id.clone());
        let options = COLORS.iter().filter(|_| choosing).map(|(name, color)| {
            let chosen = own.color.eq_ignore_ascii_case(color);
            let label_id = own.id.clone();
            choice(colors, id(name), *name, chosen)
                .child(
                    div()
                        .ml_2()
                        .size(kit::space(3))
                        .rounded_full()
                        .when_some(crate::desk::label_color(color), |x, color| {
                            x.bg(kit::color(color))
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (id, color) = (label_id.clone(), (*color).to_owned());
                    this.set(Setting::ColorLabel { id, color }, cx);
                }))
        });
        let options: Vec<_> = options.collect();
        self.framed(cx)
            .child(label(colors, &own.name, &own.color))
            .children(self.text(&spot, "name", "Save the name", w, cx))
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        kit::button(colors, id("color"), "Color", Kind::Quiet, true)
                            .aria_label(format!("Color of the label {}", own.name))
                            .aria_expanded(choosing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let open = this.coloring.as_ref() == Some(&colored);
                                this.coloring = (!open).then(|| colored.clone());
                                cx.notify();
                            })),
                    )
                    .child(
                        kit::button(colors, id("remove"), "Remove", Kind::Quiet, true)
                            .aria_label(format!("Remove the label {}", own.name))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = gone.clone();
                                this.set(Setting::RemoveLabel { id }, cx);
                            })),
                    ),
            )
            .child(row().flex_wrap().gap_2().children(options))
    }

    /// Who can see it. Each choice is saved at once.
    fn sharing(&self, board: &Board, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let private = board.private;
        let share = move |this: &mut Self, private: bool, people, cx: &mut Context<Self>| {
            this.set(Setting::Share { private, people }, cx);
        };
        let choose = move |this: &mut Self, person: Id, on: bool, cx: &mut Context<Self>| {
            share(this, true, BTreeMap::from([(person, on)]), cx);
        };
        let names = board.members.iter().filter(|_| private);
        let names: Vec<String> = names
            .map(|person| self.desk.name(person, cx).to_string())
            .collect();
        let picker = (private && self.sharing).then(|| {
            self.picker
                .read(cx)
                .show(None, &board.members, choose, w, cx)
        });
        self.section("sharing", "Who can see it")
            .child(
                toggle(
                    colors,
                    self.desk.id("share.private"),
                    "Private: only people you add and whoever manages boards can see it",
                    private,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    share(this, !private, BTreeMap::new(), cx);
                })),
            )
            .when(private, |x| {
                let members = format!("Members: {}", names.join(", "));
                x.child(kit::paragraph(self.desk.id("share.members"), members))
                    .child(kit::note(
                        colors,
                        self.desk.id("share.note"),
                        "Whoever you take off here is also taken off the board’s cards.",
                    ))
                    .child(
                        row().child(
                            kit::button(
                                colors,
                                self.desk.id("share.choose"),
                                if self.sharing {
                                    "Done"
                                } else {
                                    "Choose members"
                                },
                                Kind::Other,
                                true,
                            )
                            .aria_expanded(self.sharing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sharing = !this.sharing;
                                if this.sharing {
                                    this.picker.update(cx, |picker, cx| picker.begin(cx));
                                }
                                cx.notify();
                            })),
                        ),
                    )
            })
            .children(picker)
    }

    fn ending(&self, board: &Board, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let archived = board.archived;
        let words = if archived {
            "Restore the board"
        } else {
            "Archive the board"
        };
        self.section("ending", "Archive or delete")
            .child(kit::note(
                colors,
                self.desk.id("set.ending.note"),
                "An archived board can still be read. Nobody can change it until it is restored.",
            ))
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        kit::button(
                            colors,
                            self.desk.id("set.archive"),
                            words,
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let (desk, id) = (this.desk.clone(), this.id.clone());
                            desk.with(cx, |boards, now| boards.archive_board(&id, !archived, now));
                        })),
                    )
                    .child(
                        kit::button(
                            colors,
                            self.desk.id("set.delete"),
                            "Delete the board",
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.ask_to_delete(w, cx))),
                    ),
            )
    }

    fn ask_to_delete(&self, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [
            PromptButton::cancel("Cancel"),
            PromptButton::new("Delete everything"),
        ];
        let answer = w.prompt(
            PromptLevel::Warning,
            "Delete this board?",
            Some("All its cards, comments and files go with it. It can’t be brought back."),
            &answers,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    let (desk, id) = (this.desk.clone(), this.id.clone());
                    desk.with(cx, |boards, now| boards.delete_board(&id, now));
                });
            }
        })
        .detach();
    }
}

/// How a text is written in the ID of its field.
fn part(spot: &BoardSpot) -> String {
    match spot {
        BoardSpot::NewCard(column) => format!("card.{column}"),
        BoardSpot::Name => "name".into(),
        BoardSpot::Description => "description".into(),
        BoardSpot::Column(id) => format!("column.{id}"),
        BoardSpot::NewColumn => "column".into(),
        BoardSpot::Label(id) => format!("label.{id}"),
        BoardSpot::NewLabel => "label".into(),
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.page.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.desk.colors(cx);
        let page = div()
            .id(self.desk.id("settings.page"))
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.page)
            .on_key_down(cx.listener(Self::key));
        let open = self.open(cx);
        let is_reading = open.is_some_and(aulora_boards::Open::is_reading);
        let state = open.map(|open| open.fresh().clone());
        if let Some(Fresh::Gone(why)) = &state {
            let words = kit::status(colors, self.desk.id("gone"), why.clone(), false);
            return page.child(div().p_6().child(words));
        }
        let age = state.and_then(|state| self.desk.age(&state, is_reading, cx));
        let age = age.map(|age| kit::status(colors, self.desk.id("age"), age, false));
        let Some(board) = self.board(cx) else {
            return page.child(div().p_6().children(age));
        };
        let now = self.desk.now(cx);
        let boards = self.desk.boards(cx);
        let may = |ask: fn(aulora_client_board::Rights<'_>) -> Result<(), Refusal>| {
            boards.map_or(Err(""), |boards| boards.may(&self.id, now, ask))
        };
        let changes = may(|rights| rights.change_board());
        let shares = may(|rights| rights.share()).is_ok();
        let manages = may(|rights| rights.manage()).is_ok();
        let own = self.id.clone();
        let desk = self.desk.clone();
        let saving = self.open(cx).is_some_and(Open::is_changing);
        let columns = board.columns.iter().enumerate();
        let columns = columns.map(|(at, column)| self.column(board, at, column, w, cx));
        let columns: Vec<Div> = columns.collect();
        let labels = board.labels.iter().map(|own| self.label(own, w, cx));
        let labels: Vec<Div> = labels.collect();
        let more_columns = board.columns.len() < MAX_COLUMNS;
        let more_labels = board.labels.len() < MAX_LABELS;
        let title = format!("Settings of {}", board.name);
        let refused = changes.err().filter(|why| !why.is_empty());
        let content = col()
            .w_full()
            .max_w(kit::space(160))
            .mx_auto()
            .p_6()
            .gap_6()
            .child(
                row().child(
                    kit::button(
                        colors,
                        self.desk.id("settings.back"),
                        "Back to the board",
                        Kind::Quiet,
                        true,
                    )
                    .on_click(move |event, w, cx| desk.go("board", &own, event, w, cx)),
                ),
            )
            .child(kit::title(self.desk.id("title"), title))
            .children(age)
            .children(refused.map(|why| kit::status(colors, self.desk.id("refused"), why, false)))
            .when(saving, |x| {
                let id = self.desk.id("settings.saving");
                x.child(kit::status(colors, id, "Saving…", false))
            })
            .when(changes.is_ok(), |x| {
                x.child(
                    self.section("naming", "Name")
                        .children(self.text(&BoardSpot::Name, "name", "Save", w, cx))
                        .children(self.text(&BoardSpot::Description, "description", "Save", w, cx)),
                )
                .child(self.section("columns", "Columns").children(columns).when(
                    more_columns,
                    |x| {
                        x.children(self.text(
                            &BoardSpot::NewColumn,
                            "new column",
                            "Add column",
                            w,
                            cx,
                        ))
                    },
                ))
                .child(
                    self.section("labels", "Labels")
                        .children(labels)
                        .when(more_labels, |x| {
                            x.children(self.text(
                                &BoardSpot::NewLabel,
                                "new label",
                                "Add label",
                                w,
                                cx,
                            ))
                        }),
                )
            })
            .when(shares, |x| x.child(self.sharing(board, w, cx)))
            .when(manages, |x| x.child(self.ending(board, cx)));
        page.child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_a_number_or_nothing() {
        assert_eq!(limit(" "), Ok(None));
        assert_eq!(limit(" 12 "), Ok(Some(12)));
        for bad in ["0", "501", "-1", "many"] {
            assert_eq!(limit(bad), Err(()), "{bad}");
        }
        assert_eq!(written(Some(3)), "3");
    }

    #[test]
    fn a_column_goes_one_step_at_a_time() {
        let column = |id: &str| Column {
            id: id.into(),
            name: id.into(),
            wip_limit: None,
        };
        let all = ["a", "b", "c"].map(column);
        assert_eq!(beside(&all, 0, true), None);
        assert_eq!(beside(&all, 2, true), Some(Some("b".into())));
        assert_eq!(beside(&all, 0, false), Some(Some("c".into())));
        assert_eq!(beside(&all, 1, false), Some(None));
        assert_eq!(beside(&all, 2, false), None);
    }
}
