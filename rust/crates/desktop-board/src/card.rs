//! One card in a tab of its own: its texts, its checklist, who has it, how it stands, its
//! files and links, and what people say about it. All tabs share what someone writes here.

mod facts;
mod files;

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    board::{Board, Card},
};
use aulora_boards::{FormState, Fresh, Sheet, Spot};
use aulora_client_board::{Change, ItemChange, Step, Writing};
use aulora_client_chat::document::ticked;
use aulora_prose::{OnTick, Prose};
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, AnyView, App, Context, Div, Entity, ExternalPaths, FocusHandle, Focusable,
    KeyDownEvent, ScrollHandle, SharedString, Stateful, Subscription, Window, div, prelude::*,
};

use crate::{
    board::delete,
    desk::{Around, Desk, Verb, col, enters, form, read_as, row, toggle},
    people::Picker,
    strays::strays,
    talk::Talk,
};
use facts::Facts;

/// A field for one of the shared texts of the card.
pub(crate) struct Bound {
    pub field: Field,
    /// What the field and the shared text both had last.
    known: SharedString,
    /// It was sent, and closes once the server has it.
    sent: bool,
    _follows: Subscription,
}

/// What of the card can be chosen from a list, which is open in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choosing {
    Column,
    People,
    Labels,
}

pub(crate) struct CardView {
    pub(crate) desk: Desk,
    pub(crate) id: Id,
    fields: BTreeMap<Spot, Bound>,
    /// The next frame gives this field the keyboard.
    begins: Option<Spot>,
    prose: Prose,
    facts: Facts,
    pub(crate) talk: Talk,
    choosing: Option<Choosing>,
    pub(crate) picker: Entity<Picker>,
    link: Field,
    /// Why the address isn't one that can be here.
    link_problem: Option<&'static str>,
    /// What someone chooses from at GitHub.
    chooser: Option<AnyView>,
    pub(crate) history: bool,
    /// A field is gone that had the keyboard, which goes back to the page.
    comes_back: bool,
    scroll: ScrollHandle,
    page: FocusHandle,
    _follows: Vec<Subscription>,
}

impl CardView {
    pub fn new(desk: Desk, id: Id, cx: &mut Context<Self>) -> Self {
        let picker = Picker::new(&desk, "people", cx);
        let link = Field::line(desk.id("link.address"), "Address on GitHub", cx)
            .placeholder("https://github.com/…", cx);
        let closing = (desk.clone(), id.clone());
        let follows = vec![
            cx.observe(&desk.model, |this: &mut Self, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.observe(&picker, |_, _, cx| cx.notify()),
            link.observe(cx, |this: &mut Self, cx| {
                this.link_problem = None;
                cx.notify();
            }),
            cx.on_release(move |_, cx| {
                let (desk, id) = &closing;
                desk.with(cx, |boards, now| boards.close_card(id, now));
            }),
        ];
        desk.with(cx, |boards, now| boards.open_card(&id, None, now));
        let prose = Prose::new(desk.id("description"), "Description", cx);
        let facts = Facts::new(&desk, cx);
        let mut this = Self {
            desk,
            id,
            fields: BTreeMap::new(),
            begins: None,
            prose,
            facts,
            talk: Talk::default(),
            choosing: None,
            picker,
            link,
            link_problem: None,
            chooser: None,
            history: false,
            comes_back: false,
            scroll: ScrollHandle::new(),
            page: cx.focus_handle().tab_stop(true),
            _follows: follows,
        };
        this.bind(Spot::Comment, cx);
        this.bind(Spot::NewItem, cx);
        this.follow(cx);
        this
    }

    pub(crate) fn sheet<'a>(&self, cx: &'a App) -> Option<&'a Sheet> {
        self.desk.boards(cx)?.card(&self.id)
    }

    pub(crate) fn card<'a>(&self, cx: &'a App) -> Option<&'a Card> {
        self.sheet(cx)?.card()
    }

    pub(crate) fn board<'a>(&self, cx: &'a App) -> Option<&'a Board> {
        let board = self.sheet(cx)?.board()?;
        self.desk.boards(cx)?.board(board)?.board()
    }

    /// Why this person can't change what is on the card. Nothing if they can.
    pub(crate) fn edits(&self, cx: &App) -> Result<(), &'static str> {
        let now = self.desk.now(cx);
        let boards = self.desk.boards(cx).ok_or("")?;
        boards.may_card(&self.id, now, |rights, card| rights.edit(card))
    }

    /// Changes something with a click.
    pub(crate) fn change(&self, change: Change, cx: &mut App) {
        let id = self.id.clone();
        self.desk
            .with(cx, |boards, now| boards.change(&id, change, now));
    }

    // Texts.

    /// Opens a field for this text.
    pub(crate) fn bind(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if self.fields.contains_key(&spot) {
            return;
        }
        let id = self.desk.id(&format!("text.{}", part(&spot)));
        let field = match &spot {
            Spot::Title => Field::line(id, "Title", cx),
            Spot::Notes => {
                let field = Field::editor(id, "Description, with Markdown", cx);
                field.set_rows(16, cx);
                field
            }
            Spot::Comment => {
                Field::text(id, "Comment on this card", 6, cx).placeholder("Write a comment", cx)
            }
            Spot::EditComment(_) => Field::text(id, "Comment", 8, cx),
            Spot::Item(_) => Field::line(id, "Line of the checklist", cx),
            Spot::NewItem => {
                Field::line(id, "New line of the checklist", cx).placeholder("Add a line", cx)
            }
        };
        let own = spot.clone();
        let follows = field.observe(cx, move |this: &mut Self, cx| this.typed(&own, cx));
        let bound = Bound {
            field,
            known: SharedString::default(),
            sent: false,
            _follows: follows,
        };
        self.fields.insert(spot, bound);
        self.follow(cx);
    }

    pub(crate) fn begin(&mut self, spot: Spot, cx: &mut Context<Self>) {
        self.bind(spot.clone(), cx);
        self.begins = Some(spot);
        cx.notify();
    }

    pub(crate) fn field(&self, spot: &Spot) -> Option<&Bound> {
        self.fields.get(spot)
    }

    /// The shared texts can come from another tab, and from the store at first.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(cx) else { return };
        if sheet.fresh().is_gone() {
            self.fields.clear();
            return;
        }
        // Someone wrote here before, and it isn't saved.
        let written = |spot: &Spot| sheet.form(spot).is_some();
        let all = [Spot::Title, Spot::Notes].into_iter();
        let items = sheet.card().into_iter().flat_map(|card| &card.checklist);
        let items = items.map(|item| Spot::Item(item.id.clone()));
        let comments = sheet.comments().iter();
        let comments = comments.map(|one| Spot::EditComment(one.id.clone()));
        let missing: Vec<Spot> = all
            .chain(items)
            .chain(comments)
            .filter(|spot| written(spot) && !self.fields.contains_key(spot))
            .collect();
        let mut texts = vec![];
        let mut over = vec![];
        for (spot, bound) in &self.fields {
            let form = sheet.form(spot);
            let stays = matches!(spot, Spot::Comment | Spot::NewItem);
            // What it was for is gone, and so is what was written.
            let gone = sheet.card().is_some() && sheet.saved(spot).is_none();
            if !stays && form.is_none() && (bound.sent || gone) {
                over.push(spot.clone());
                continue;
            }
            let text = sheet.text(spot);
            let saving = form.is_some_and(|form| form.state == FormState::Saving);
            texts.push((spot.clone(), text.to_owned(), saving));
        }
        for spot in over {
            self.fields.remove(&spot);
            self.comes_back = true;
        }
        for (spot, text, saving) in texts {
            let Some(bound) = self.fields.get_mut(&spot) else {
                continue;
            };
            bound.sent &= saving;
            if *bound.known != *text {
                bound.known = text.into();
                let (field, text) = (bound.field.clone(), bound.known.clone());
                field.set_value(text, cx);
            }
        }
        for spot in missing {
            self.bind(spot, cx);
        }
        let notes = self.card(cx).map(|card| card.notes.clone());
        self.prose.set(&notes.unwrap_or_default());
        let card = self.card(cx).cloned();
        self.facts.follow(card.as_ref(), cx);
    }

    fn typed(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let Some(bound) = self.fields.get_mut(spot) else {
            return;
        };
        let text = bound.field.value(cx);
        // Otherwise only the caret has moved.
        let changed = text != bound.known;
        bound.known = text.clone();
        if changed {
            let (desk, id) = (self.desk.clone(), self.id.clone());
            desk.with(cx, |boards, now| {
                boards.write(&id, spot, text.to_string(), now)
            });
        }
        if *spot == Spot::Comment {
            self.suggest(cx);
        }
        cx.notify();
    }

    pub(crate) fn act(&mut self, spot: &Spot, verb: Verb, cx: &mut Context<Self>) {
        let (desk, id) = (self.desk.clone(), self.id.clone());
        match verb {
            Verb::Discard => {
                if !matches!(spot, Spot::Comment | Spot::NewItem) {
                    self.fields.remove(spot);
                    self.comes_back = true;
                }
                desk.with(cx, |boards, now| boards.discard(&id, spot, now));
            }
            Verb::Save | Verb::Replace => {
                if let Some(bound) = self.fields.get_mut(spot) {
                    bound.sent = true;
                }
                match (verb, spot) {
                    (_, Spot::Comment) => return self.send(cx),
                    (Verb::Replace, _) => {
                        desk.with(cx, |boards, now| boards.replace(&id, spot, now));
                    }
                    _ => desk.with(cx, |boards, now| boards.save(&id, spot, now)),
                }
                // Nothing was different, so there is nothing to wait for.
                let waits = self.sheet(cx).is_some_and(|own| own.form(spot).is_some());
                if !waits && *spot != Spot::NewItem {
                    self.fields.remove(spot);
                    self.comes_back = true;
                }
            }
        }
        cx.notify();
    }

    /// Enter saves a line. A description is saved with Ctrl or Cmd held.
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let focused = self
            .fields
            .iter()
            .find(|(_, bound)| bound.field.focus_handle(cx).is_focused(w));
        let Some((spot, field)) = focused.map(|(spot, own)| (spot.clone(), own.field.clone()))
        else {
            return self.other_key(event, w, cx);
        };
        if spot == Spot::Comment && self.naming_key(event, w, cx) {
            return cx.stop_propagation();
        }
        let stroke = &event.keystroke;
        let whole = spot == Spot::Notes
            && stroke.key == "enter"
            && stroke.modifiers.secondary(cx)
            && !event.is_held
            && !field.is_composing(cx);
        let line = spot != Spot::Notes && enters(event, &field, w, cx);
        if whole || line {
            self.act(&spot, Verb::Save, cx);
            cx.stop_propagation();
        }
    }

    fn other_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if enters(event, &self.link, w, cx) {
            self.add_link(cx);
            cx.stop_propagation();
        } else if self.facts.has_focus(w, cx) {
            if let Some(change) = self.facts.key(event, w, cx) {
                self.change(change, cx);
                cx.stop_propagation();
            }
            cx.notify();
        }
    }

    /// A field with how far its text is, if it is open.
    pub(crate) fn text(
        &self,
        spot: &Spot,
        what: &str,
        action: &'static str,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let bound = self.fields.get(spot)?;
        let sheet = self.sheet(cx)?;
        let colors = self.desk.colors(cx);
        let around = Around {
            desk: &self.desk,
            id: format!("text.{}", part(spot)),
            action,
            what,
            form: sheet.form(spot),
            theirs: sheet.saved(spot),
            closes: !matches!(spot, Spot::Comment | Spot::NewItem),
        };
        let field = bound.field.show(colors, w, cx).into_any_element();
        let own = spot.clone();
        let act = move |this: &mut Self, verb, _: &mut Window, cx: &mut Context<Self>| {
            this.act(&own, verb, cx);
        };
        Some(form(around, field, act, cx))
    }

    // Drawing.

    pub(crate) fn section(&self, name: &str, words: &'static str) -> Div {
        col()
            .w_full()
            .gap_2()
            .child(kit::section(self.desk.id(&format!("part.{name}")), words))
    }

    fn head(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let id = |name: &str| self.desk.id(&format!("card.{name}"));
        let edits = self.edits(cx).is_ok();
        let title = crate::board::title(&card.summary);
        let board = card.board.clone();
        let desk = self.desk.clone();
        let name = self.board(cx).map(|board| board.name.clone());
        let back = name.filter(|name| !name.is_empty());
        let back = back.unwrap_or_else(|| "The board".to_owned());
        let archived = card.summary.archived;
        let title = match self.text(&Spot::Title, "title", "Save", w, cx) {
            Some(field) => field.into_any_element(),
            None => row()
                .items_start()
                .gap_2()
                .child(kit::title(id("title"), title).flex_1().min_w_0())
                .when(edits, |x| {
                    x.child(
                        kit::button(colors, id("rename"), "Rename", Kind::Quiet, true)
                            .aria_label("Rename the card")
                            .on_click(cx.listener(|this, _, _, cx| this.begin(Spot::Title, cx))),
                    )
                })
                .into_any_element(),
        };
        col()
            .w_full()
            .gap_2()
            .child(
                row()
                    .child(
                        kit::button(colors, id("board"), back.clone(), Kind::Quiet, true)
                            .aria_label(format!("Go to the board {back}"))
                            .on_click(move |event, w, cx| desk.go("board", &board, event, w, cx)),
                    )
                    .when(archived, |x| {
                        let tag = crate::desk::tag(colors, "Archived");
                        x.child(read_as(id("archived"), "Archived", tag))
                    }),
            )
            .child(title)
    }

    fn description(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let part = self.section("description", "Description");
        if let Some(field) = self.text(&Spot::Notes, "description", "Save", w, cx) {
            return part.child(field);
        }
        let edits = self.edits(cx).is_ok();
        let view = cx.entity().downgrade();
        let base = card.notes.clone();
        let tick: Option<OnTick> = edits.then(|| {
            let tick: OnTick = std::rc::Rc::new(move |tick, _: &mut Window, cx: &mut App| {
                let Some(text) = ticked(&base, tick) else {
                    return;
                };
                let writing = Writing {
                    base: base.clone(),
                    text,
                };
                let _ = view.update(cx, |this, cx| this.change(Change::Notes(writing), cx));
            });
            tick
        });
        let empty = card.notes.trim().is_empty();
        let words = if empty {
            "Write a description"
        } else {
            "Edit the description"
        };
        part.when(empty, |x| {
            let id = self.desk.id("description.none");
            x.child(kit::note(colors, id, "No description yet."))
        })
        .when(!empty, |x| {
            x.child(
                div()
                    .w_full()
                    .h(kit::space(room(&card.notes)))
                    .child(self.prose.show(&self.desk.host, tick, cx)),
            )
            .children(self.opens(
                "description",
                &self.prose.links(colors),
                "the description",
                cx,
            ))
        })
        .when(edits, |x| {
            x.child(
                row().child(
                    kit::button(
                        colors,
                        self.desk.id("card.describe"),
                        words,
                        Kind::Other,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.begin(Spot::Notes, cx))),
                ),
            )
        })
    }

    fn checklist(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let edits = self.edits(cx).is_ok();
        if card.checklist.is_empty() && !edits {
            return None;
        }
        let colors = self.desk.colors(cx);
        let last = card.checklist.len();
        let items =
            card.checklist.iter().enumerate().map(|(at, item)| {
                let spot = Spot::Item(item.id.clone());
                if let Some(field) = self.text(&spot, "line", "Save", w, cx) {
                    return field.into_any_element();
                }
                let id = |part: &str| self.desk.id(&format!("item.{part}.{}", item.id));
                let (own, done) = (item.id.clone(), item.done);
                let tick = toggle(colors, id("tick"), item.text.clone(), done)
                    .min_w_0()
                    .flex_1()
                    .when(edits, |x| {
                        x.on_click(cx.listener(move |this, _, _, cx| {
                            let id = own.clone();
                            this.change(Change::Item(ItemChange::Tick { id, done: !done }), cx);
                        }))
                    });
                let button = |part: &str, words: &'static str, ready: bool| {
                    kit::button(colors, id(part), words, Kind::Quiet, ready)
                        .aria_label(format!("{words}: {}", item.text))
                };
                // In front of the one above, or behind the one below.
                let above = at.checked_sub(1).map(|at| card.checklist[at].id.clone());
                let below = card.checklist.get(at + 2).map(|item| item.id.clone());
                let to = |before: Option<String>| {
                    let id = item.id.clone();
                    cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                        let (id, before) = (id.clone(), before.clone());
                        this.change(Change::Item(ItemChange::Move { id, before }), cx);
                    })
                };
                let (first, end) = (at == 0, at + 1 == last);
                let gone = (item.id.clone(), item.text.clone());
                row()
                    .w_full()
                    .flex_wrap()
                    .gap_1()
                    .child(tick)
                    .when(edits, |x| {
                        x.child(button("edit", "Edit", true).on_click(
                            cx.listener(move |this, _, _, cx| this.begin(spot.clone(), cx)),
                        ))
                        .child(button("up", "Up", !first).when(!first, |x| x.on_click(to(above))))
                        .child(button("down", "Down", !end).when(!end, |x| x.on_click(to(below))))
                        .child(button("remove", "Remove", true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let (id, text) = gone.clone();
                                this.change(Change::Item(ItemChange::Remove { id, text }), cx);
                            },
                        )))
                    })
                    .into_any_element()
            });
        let items: Vec<AnyElement> = items.collect();
        let done = card.checklist.iter().filter(|item| item.done).count();
        let count = (last > 0).then(|| {
            let id = self.desk.id("checklist.count");
            kit::note(colors, id, format!("{done} of {last} done"))
        });
        let new = edits.then(|| self.text(&Spot::NewItem, "new line", "Add", w, cx));
        Some(
            self.section("checklist", "Checklist")
                .children(count)
                .children(items)
                .children(new.flatten()),
        )
    }

    /// What ends the card, or brings it back.
    fn ending(&self, card: &Card, cx: &Context<Self>) -> Option<Div> {
        let colors = self.desk.colors(cx);
        let boards = self.desk.boards(cx)?;
        let now = self.desk.now(cx);
        let may = |ask: fn(aulora_client_board::Rights<'_>) -> Result<(), _>| {
            boards.may(&card.board, now, ask).is_ok()
        };
        let arranges = may(|rights| rights.arrange());
        let manages = may(|rights| rights.manage());
        if !arranges && !manages {
            return None;
        }
        let archived = card.summary.archived;
        let words = if archived {
            "Restore the card"
        } else {
            "Archive the card"
        };
        let (id, desk) = (self.id.clone(), self.desk.clone());
        let (gone, asks) = (self.id.clone(), self.desk.clone());
        Some(
            row()
                .flex_wrap()
                .gap_2()
                .when(arranges, |x| {
                    x.child(
                        kit::button(
                            colors,
                            self.desk.id("card.archive"),
                            words,
                            Kind::Other,
                            true,
                        )
                        .on_click(move |_, _, cx| {
                            desk.with(cx, |boards, now| boards.archive_card(&id, !archived, now));
                        }),
                    )
                })
                .when(manages, |x| {
                    x.child(
                        kit::button(
                            colors,
                            self.desk.id("card.delete"),
                            "Delete the card",
                            Kind::Other,
                            true,
                        )
                        .on_click(move |_, w, cx| delete(&asks, &gone, w, cx)),
                    )
                }),
        )
    }

    fn whole(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let sheet = self.sheet(cx);
        let age = sheet.and_then(|sheet| self.desk.age(sheet.fresh(), sheet.is_reading(), cx));
        let colors = self.desk.colors(cx);
        let why = self.edits(cx).err().filter(|why| !why.is_empty());
        let notes = age.into_iter().chain(why.map(str::to_owned));
        let notes = notes.enumerate().map(|(at, words)| {
            let id = self.desk.id(&format!("card.note.{at}"));
            kit::status(colors, id, words, false)
        });
        let notes: Vec<_> = notes.collect();
        let main = col()
            .flex_1()
            .min_w(kit::space(80))
            .gap_6()
            .child(self.description(card, w, cx))
            .children(self.checklist(card, w, cx))
            .child(self.files(card, cx))
            .children(self.links(card, w, cx))
            .child(self.comments(w, cx))
            .children(self.activity(cx));
        let side = col()
            .flex_none()
            .w(kit::space(72))
            .max_w_full()
            .gap_6()
            .child(self.stands(card, cx))
            .child(self.people(card, w, cx))
            .children(self.labels(card, cx))
            .child(self.dates(card, w, cx))
            .child(self.clock(card, cx))
            .children(self.ending(card, cx));
        div()
            .id(self.desk.id("card.scroll"))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                col()
                    .w_full()
                    .max_w(kit::space(280))
                    .mx_auto()
                    .p_6()
                    .gap_4()
                    .child(self.head(card, w, cx))
                    .children(notes)
                    .children(strays(&self.desk, &card.board, Some(&self.id), cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_8()
                            .child(main)
                            .child(side),
                    ),
            )
    }

    fn step(&self, step: Step, cx: &mut App) {
        let id = self.id.clone();
        self.desk
            .with(cx, |boards, now| boards.step(&id, step, now));
    }
}

/// How a text is written in the ID of its field.
fn part(spot: &Spot) -> String {
    match spot {
        Spot::Title => "title".into(),
        Spot::Notes => "notes".into(),
        Spot::Comment => "comment".into(),
        Spot::EditComment(id) => format!("comment.{id}"),
        Spot::Item(id) => format!("item.{id}"),
        Spot::NewItem => "item.new".into(),
    }
}

/// About how high a text is, in steps of four pixels. A long one scrolls in its place.
fn room(text: &str) -> u16 {
    let lines = text.lines().map(|line| 1 + line.chars().count() / 70);
    let lines = lines.sum::<usize>().clamp(1, 11);
    4 + lines as u16 * 8
}

impl Focusable for CardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.page.clone()
    }
}

impl Render for CardView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(spot) = self.begins.take()
            && let Some(bound) = self.fields.get(&spot)
        {
            w.focus(&bound.field.focus_handle(cx), cx);
        }
        if std::mem::take(&mut self.comes_back) && w.focused(cx).is_none() {
            w.focus(&self.page.clone(), cx);
        }
        // Its board says what one may do here, and what its columns and labels are.
        let page = div()
            .id(self.desk.id("card"))
            .size_full()
            .track_focus(&self.page)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                this.attach(files.paths().to_vec(), cx);
            }));
        let Some(sheet) = self.sheet(cx) else {
            return page;
        };
        if let Fresh::Gone(why) = sheet.fresh() {
            let words = kit::status(
                self.desk.colors(cx),
                self.desk.id("gone"),
                why.clone(),
                false,
            );
            return page.p_6().child(words);
        }
        match sheet.card() {
            Some(card) => page.child(self.whole(card, w, cx)),
            None => {
                let age = self.desk.age(sheet.fresh(), sheet.is_reading(), cx);
                let words = age.unwrap_or_else(|| "Loading…".to_owned());
                let words = kit::status(self.desk.colors(cx), self.desk.id("age"), words, false);
                page.p_6().child(words)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_gets_room_but_not_all_of_it() {
        assert_eq!(room("one"), 12);
        assert_eq!(room("one\ntwo"), 20);
        assert_eq!(room(&"line\n".repeat(500)), room(&"x".repeat(5000)));
    }
}
