//! One board: its columns side by side, and the cards in them. Each column only draws the
//! cards in view, so a full board is as quick as a small one. All tabs share the board, and
//! each has its own filter, place and keyboard.

mod drag;
mod lane;
mod tile;

use std::collections::HashMap;

use aulora_api::{
    Id,
    board::{Board, CardSummary, Priority},
};
use aulora_boards::{BoardSpot, Key, Open};
use aulora_client_board::{Filter, Step};
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, KeyDownEvent, Modifiers, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*,
};

use crate::{
    desk::{Desk, PRIORITIES, col, priority_name, row, toggle},
    strays::strays,
};
use drag::Over;
use lane::Lane;
pub(crate) use tile::{delete, title};

/// The field for a new card, in the one column where it is open.
struct Adding {
    column: String,
    field: Field,
    /// What the field and the shared text both had last.
    known: SharedString,
    _follows: Subscription,
}

pub(crate) struct BoardView {
    desk: Desk,
    id: Id,
    lanes: Vec<Lane>,
    /// The keyboard's place for each card. It stays with the card in another column.
    focus: HashMap<Key, FocusHandle>,
    /// A number for each card, for the heights that the lists remember.
    numbers: HashMap<Key, u64>,
    across: ScrollHandle,
    filter: Filter,
    words: Field,
    /// Whether the choices of the filter are shown.
    filters: bool,
    archive: bool,
    /// The card that Tab leads to.
    current: Option<Key>,
    /// The next frame gives this card the keyboard, once it is here.
    target: Option<Key>,
    /// The arrow keys move this card, and not the place.
    lifted: Option<Id>,
    /// The card whose menu is open.
    menu: Option<Id>,
    adding: Option<Adding>,
    /// The next frame gives the keyboard to the field for a new card.
    begins: bool,
    over: Option<Over>,
    pointed: Option<Key>,
    /// A row that is gone, with its column and place. If it had the keyboard, the one that is
    /// there now gets it.
    orphan: Option<(FocusHandle, usize, usize)>,
    page: FocusHandle,
    _follows: [Subscription; 3],
}

impl BoardView {
    pub fn new(desk: Desk, id: Id, cx: &mut Context<Self>) -> Self {
        let words = Field::line(desk.id("filter"), "Filter cards", cx)
            .placeholder("Filter cards by title", cx);
        let closing = (desk.clone(), id.clone());
        let follows = [
            cx.observe(&desk.model, |this: &mut Self, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            words.observe(cx, |this, cx| {
                let text = this.words.value(cx);
                if *text != *this.filter.text {
                    this.filter.text = text.to_string();
                    this.follow(cx);
                    cx.notify();
                }
            }),
            cx.on_release(move |_, cx| {
                let (desk, id) = &closing;
                desk.with(cx, |boards, now| boards.close(id, now));
            }),
        ];
        desk.with(cx, |boards, now| boards.open(&id, now));
        let mut this = Self {
            desk,
            id,
            lanes: vec![],
            focus: HashMap::new(),
            numbers: HashMap::new(),
            across: ScrollHandle::new(),
            filter: Filter::default(),
            words,
            filters: false,
            archive: false,
            current: None,
            target: None,
            lifted: None,
            menu: None,
            adding: None,
            begins: false,
            over: None,
            pointed: None,
            orphan: None,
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

    fn card<'a>(&self, card: &Id, cx: &'a App) -> Option<&'a CardSummary> {
        self.open(cx)?.card(card)
    }

    /// The card that someone was at, for when they come back.
    pub fn at(&self) -> Option<&Id> {
        match self.current.as_ref()? {
            Key::Card(card) => Some(card),
            Key::New(_) => None,
        }
    }

    pub fn filter_field(&self) -> Field {
        self.words.clone()
    }

    /// Brings a card into view, now or once it is here. A filter that hides it would make it
    /// look lost.
    pub fn go_to(&mut self, card: Id, cx: &mut Context<Self>) {
        let hidden = self
            .card(&card, cx)
            .is_some_and(|card| !self.filter.shows(card));
        if hidden {
            self.clear_filter(cx);
        }
        self.archive = false;
        self.target = Some(Key::Card(card));
        cx.notify();
    }

    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        self.filter = Filter::default();
        let words = self.words.clone();
        words.set_value("", cx);
        self.follow(cx);
        cx.notify();
    }

    /// Takes over what is different on the board.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let before = self.current.as_ref().and_then(|key| self.find(key));
        let columns: Vec<String> = self.board(cx).map_or(vec![], |board| {
            board.columns.iter().map(|own| own.id.clone()).collect()
        });
        let mut old = std::mem::take(&mut self.lanes);
        self.lanes = columns
            .into_iter()
            .map(|column| {
                let at = old.iter().position(|lane| lane.column == column);
                at.map_or_else(|| Lane::new(column), |at| old.swap_remove(at))
            })
            .collect();
        for at in 0..self.lanes.len() {
            self.fill(at, cx);
        }
        if let (Some(key), Some((lane, at))) = (self.current.clone(), before)
            && self.find(&key).is_none()
        {
            self.current = None;
            let focus = self.focus.get(&key).cloned();
            self.orphan = focus.map(|focus| (focus, lane, at)).or(self.orphan.take());
        }
        let rows = self.lanes.iter().flat_map(|lane| &lane.rows);
        let here: std::collections::HashSet<&Key> = rows.map(|row| &row.key).collect();
        self.focus.retain(|key, _| here.contains(key));
        let gone = |card: &Id| self.card(card, cx).is_none_or(|card| card.archived);
        let lifted = self.lifted.as_ref().is_some_and(gone);
        let menu = self.menu.as_ref().is_some_and(gone);
        self.lifted.take_if(|_| lifted);
        self.menu.take_if(|_| menu);
        self.follow_new_card(cx);
    }

    /// The text of a new card is shared with other tabs, and comes from the store at first.
    fn follow_new_card(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &self.adding else { return };
        let there = self.lanes.iter().any(|lane| lane.column == adding.column);
        if !there {
            self.adding = None;
            return;
        }
        let spot = BoardSpot::NewCard(adding.column.clone());
        let text = self.open(cx).map(|open| open.text(&spot).to_owned());
        let text = SharedString::from(text.unwrap_or_default());
        if let Some(adding) = &mut self.adding
            && adding.known != text
        {
            adding.known = text.clone();
            let field = adding.field.clone();
            field.set_value(text, cx);
        }
    }

    /// Why this person can't move cards or make some. Nothing if they can.
    fn arranges(&self, cx: &App) -> Result<(), &'static str> {
        let now = self.desk.now(cx);
        let boards = self.desk.boards(cx).ok_or("")?;
        boards.may(&self.id, now, |rights| rights.arrange())
    }

    // New cards.

    fn add_to(&mut self, column: &str, cx: &mut Context<Self>) {
        if self.adding.as_ref().is_some_and(|own| own.column == column) {
            self.adding = None;
            return cx.notify();
        }
        let name = self.board(cx).and_then(|board| {
            let own = board.columns.iter().find(|own| own.id == column)?;
            Some(own.name.clone())
        });
        let label = format!("New card in {}", name.unwrap_or_default());
        let field = Field::line(self.desk.id("new.title"), label, cx);
        let follows = field.observe(cx, |this: &mut Self, cx| this.typed(cx));
        self.adding = Some(Adding {
            column: column.to_owned(),
            field,
            known: SharedString::default(),
            _follows: follows,
        });
        self.follow_new_card(cx);
        self.begins = true;
        cx.notify();
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &mut self.adding else {
            return;
        };
        let text = adding.field.value(cx);
        if text == adding.known {
            return;
        }
        adding.known = text.clone();
        let spot = BoardSpot::NewCard(adding.column.clone());
        let (desk, id) = (self.desk.clone(), self.id.clone());
        desk.with(cx, |boards, now| {
            boards.write_board(&id, &spot, text.to_string(), now)
        });
    }

    /// Makes the card, and leaves the field for the next one.
    fn add(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &self.adding else { return };
        let spot = BoardSpot::NewCard(adding.column.clone());
        let column = self.lanes.iter().find(|lane| lane.column == adding.column);
        if let Some(lane) = column {
            // It stands at the end.
            lane.list.scroll_to_end();
        }
        let (desk, id) = (self.desk.clone(), self.id.clone());
        desk.with(cx, |boards, now| boards.save_board(&id, &spot, now));
    }

    // Keys.

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        if modifiers != Modifiers::default() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if let Some(adding) = &self.adding
            && adding.field.focus_handle(cx).is_focused(w)
        {
            if adding.field.is_composing(cx) || event.is_held {
                return;
            }
            match key {
                "enter" => self.add(cx),
                "escape" => self.close_new_card(w, cx),
                _ => return,
            }
            return cx.stop_propagation();
        }
        if key == "escape" && self.words.focus_handle(cx).is_focused(w) {
            if !self.filter.text.is_empty() && !self.words.is_composing(cx) {
                self.clear_filter(cx);
                cx.stop_propagation();
            }
            return;
        }
        let Some((lane, at)) = self.place(w, cx) else {
            return;
        };
        let here = self.lanes[lane].rows[at].key.clone();
        let inside = !self.focus[&here].is_focused(w);
        if key == "escape" && (inside || self.lifted.is_some()) {
            // From what can be done with a card back to the card.
            (self.lifted, self.menu) = (None, None);
            self.target = Some(here);
            cx.stop_propagation();
            return cx.notify();
        }
        // Its buttons have keys of their own.
        if inside {
            return;
        }
        let Key::Card(card) = here else {
            if self.walk(key, lane, at) {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        };
        // Enter and Space arrive as a click.
        if self.lifted.as_ref() == Some(&card) {
            let step = match key {
                "up" => Step::Up,
                "down" => Step::Down,
                "left" => Step::Left,
                "right" => Step::Right,
                "home" => Step::Top,
                "end" => Step::Bottom,
                _ => return,
            };
            self.step(&card, step, cx);
        } else if !self.walk(key, lane, at) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn close_new_card(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let column = self.adding.take().map(|adding| adding.column);
        let lane = self
            .lanes
            .iter()
            .find(|lane| Some(&lane.column) == column.as_ref());
        if let Some(opener) = lane.and_then(|lane| lane.opener.get()) {
            w.focus(opener, cx);
        }
        cx.notify();
    }

    /// Which row has the keyboard, or holds what has it.
    fn place(&self, w: &Window, cx: &App) -> Option<(usize, usize)> {
        let (key, _) = self
            .focus
            .iter()
            .find(|(_, focus)| focus.contains_focused(w, cx))?;
        self.find(key)
    }

    fn find(&self, key: &Key) -> Option<(usize, usize)> {
        let mut lanes = self.lanes.iter().enumerate();
        lanes.find_map(|(lane, own)| {
            let at = own.rows.iter().position(|row| row.key == *key)?;
            Some((lane, at))
        })
    }

    /// The first of these columns that has a card, at the same height.
    fn beside(&self, mut lanes: impl Iterator<Item = usize>, at: usize) -> Option<(usize, usize)> {
        let found = lanes.find(|lane| !self.lanes[*lane].rows.is_empty())?;
        Some((found, at.min(self.lanes[found].rows.len() - 1)))
    }

    /// Goes to another card. False if the key isn't for that.
    fn walk(&mut self, key: &str, lane: usize, at: usize) -> bool {
        let rows = &self.lanes[lane].rows;
        let last = rows.len().saturating_sub(1);
        let to = match key {
            "up" => Some((lane, at.saturating_sub(1))),
            "down" => Some((lane, (at + 1).min(last))),
            "home" => Some((lane, 0)),
            "end" => Some((lane, last)),
            "left" => self.beside((0..lane).rev(), at),
            "right" => self.beside(lane + 1..self.lanes.len(), at),
            _ => return false,
        };
        if let Some((lane, at)) = to {
            self.menu = None;
            self.target = Some(self.lanes[lane].rows[at].key.clone());
        }
        true
    }

    /// From now on the arrow keys move this card, or no longer.
    fn lift(&mut self, card: Id, cx: &mut Context<Self>) {
        let words = if self.lifted.as_ref() == Some(&card) {
            self.lifted = None;
            "Put down."
        } else {
            if let Err(why) = self.arranges(cx) {
                self.desk.host.announce(why, cx);
                return;
            }
            self.lifted = Some(card);
            "Picked up. The arrow keys move the card, and Space puts it down."
        };
        self.desk.host.announce(words, cx);
        cx.notify();
    }

    /// Moves a card, and stays with it.
    fn step(&mut self, card: &Id, step: Step, cx: &mut Context<Self>) {
        self.target = Some(Key::Card(card.clone()));
        let desk = self.desk.clone();
        desk.with(cx, |boards, now| boards.step(card, step, now));
        cx.notify();
    }

    /// Gives the keyboard to the card that is wanted, wherever that is by now.
    fn reach(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((focus, lane, at)) = self.orphan.take()
            && focus.is_focused(w)
            && self.target.is_none()
        {
            let rows = self.lanes.get(lane).map(|lane| &lane.rows);
            let next = rows.and_then(|rows| rows.get(at).or(rows.last()));
            self.target = next.map(|row| row.key.clone());
            if self.target.is_none() {
                w.focus(&self.page.clone(), cx);
            }
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        let Some((lane, at)) = self.find(&target) else {
            // It isn't here yet, or never will be.
            return;
        };
        self.target = None;
        self.lanes[lane].list.scroll_to_reveal_item(at);
        self.across.scroll_to_item(lane);
        if let Some(focus) = self.focus.get(&target) {
            w.focus(focus, cx);
        }
        self.current = Some(target);
    }

    // Drawing.

    fn toolbar(&self, w: &Window, cx: &Context<Self>) -> gpui::Div {
        let colors = self.desk.colors(cx);
        let id = |name: &str| self.desk.id(name);
        let board = self.board(cx);
        let name = board.map(|board| board.name.clone()).unwrap_or_default();
        let name = if name.is_empty() {
            "A board that can’t be read".to_owned()
        } else {
            name
        };
        let about = board.map(|board| board.description.clone());
        let about = about.filter(|about| !about.trim().is_empty());
        let marks = board.map(|board| {
            let private = board.private.then_some("Private");
            let archived = board.archived.then_some("Archived");
            let marks = private.into_iter().chain(archived);
            let marks = marks.map(|mark| {
                let shown = crate::desk::tag(colors, mark);
                crate::desk::read_as(id(&format!("mark.{mark}")), mark, shown)
            });
            marks.collect()
        });
        let marks: Vec<_> = marks.unwrap_or_default();
        let filtered = !self.filter.is_empty();
        let manages = self.desk.boards(cx).is_some_and(|boards| {
            let may = boards.may(&self.id, self.desk.now(cx), |rights| rights.manage());
            may.is_ok()
        });
        let own = self.id.clone();
        let desk = self.desk.clone();
        row()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(
                col()
                    .flex_1()
                    .min_w(kit::space(40))
                    .child(
                        row()
                            .gap_2()
                            .child(kit::title(id("title"), name).min_w_0().truncate())
                            .children(marks),
                    )
                    .children(about.map(|about| kit::note(colors, id("about"), about).truncate())),
            )
            .child(
                div()
                    .w(kit::space(56))
                    .child(self.words.show_bare(colors, w, cx)),
            )
            .child(
                kit::button(colors, id("filters"), "Filter", Kind::Other, true)
                    .aria_label("Filter by people, labels and priority")
                    .aria_expanded(self.filters)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.filters = !this.filters;
                        cx.notify();
                    })),
            )
            .when(filtered, |x| {
                x.child(
                    kit::button(colors, id("filter.clear"), "Show all", Kind::Quiet, true)
                        .on_click(cx.listener(|this, _, _, cx| this.clear_filter(cx))),
                )
            })
            .child(
                kit::button(colors, id("archive"), "Archived cards", Kind::Other, true)
                    .aria_expanded(self.archive)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.archive = !this.archive;
                        cx.notify();
                    })),
            )
            .when(manages, |x| {
                x.child(
                    kit::button(colors, id("settings"), "Settings", Kind::Other, true)
                        .aria_label("Settings of this board")
                        .on_click(move |event, w, cx| desk.go("settings", &own, event, w, cx)),
                )
            })
    }

    /// Whom, which labels and which priorities the filter can have.
    fn choices(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let board = self.board(cx).filter(|_| self.filters)?;
        let colors = self.desk.colors(cx);
        let open = self.open(cx)?;
        // Whoever has a card here, and nobody else.
        let mut people: Vec<Id> = vec![];
        for column in &board.columns {
            let held = open.live().map(|live| live.column(&column.id));
            for card in held.into_iter().flatten() {
                people.extend(card.assignees.iter().cloned());
            }
        }
        people.sort();
        people.dedup();
        let people = people.into_iter().map(|person| {
            let on = self.filter.assignees.contains(&person);
            let id = self.desk.id(&format!("by.person.{person}"));
            toggle(colors, id, self.desk.name(&person, cx), on).on_click(cx.listener(
                move |this, _, _, cx| {
                    if !this.filter.assignees.remove(&person) {
                        this.filter.assignees.insert(person.clone());
                    }
                    this.follow(cx);
                    cx.notify();
                },
            ))
        });
        let people: Vec<_> = people.collect();
        let nobody = toggle(
            colors,
            self.desk.id("by.nobody"),
            "Nobody has it",
            self.filter.unassigned,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.filter.unassigned = !this.filter.unassigned;
            this.follow(cx);
            cx.notify();
        }));
        let labels = board.labels.iter().map(|label| {
            let on = self.filter.labels.contains(&label.id);
            let id = self.desk.id(&format!("by.label.{}", label.id));
            let own = label.id.clone();
            toggle(colors, id, label.name.clone(), on).on_click(cx.listener(
                move |this, _, _, cx| {
                    if !this.filter.labels.remove(&own) {
                        this.filter.labels.insert(own.clone());
                    }
                    this.follow(cx);
                    cx.notify();
                },
            ))
        });
        let labels: Vec<_> = labels.collect();
        let priorities = PRIORITIES.into_iter().map(|priority: Priority| {
            let on = self.filter.priorities.contains(&priority);
            let name = priority_name(priority);
            let id = self.desk.id(&format!("by.priority.{name}"));
            toggle(colors, id, name, on).on_click(cx.listener(move |this, _, _, cx| {
                let chosen = &mut this.filter.priorities;
                match chosen.iter().position(|own| *own == priority) {
                    Some(at) => {
                        chosen.remove(at);
                    }
                    None => chosen.push(priority),
                }
                this.follow(cx);
                cx.notify();
            }))
        });
        let priorities: Vec<_> = priorities.collect();
        let part = |name: &'static str, list: Vec<gpui::Stateful<gpui::Div>>| {
            let id = self.desk.id(&format!("by.{}", name.to_lowercase()));
            col()
                .w(kit::space(48))
                .gap_1()
                .child(kit::section(id, name))
                .children(list)
        };
        let has_labels = !labels.is_empty();
        Some(
            div()
                .id(self.desk.id("choices"))
                .flex()
                .flex_none()
                .flex_wrap()
                .items_start()
                .gap_4()
                .max_h(kit::space(64))
                .overflow_y_scroll()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .child(part("People", people).child(nobody))
                .when(has_labels, |x| x.child(part("Labels", labels)))
                .child(part("Priority", priorities))
                .into_any_element(),
        )
    }

    /// The archived cards, in place of the columns.
    fn archived(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.desk.colors(cx);
        let live = self.open(cx).and_then(Open::live);
        let cards = live.map(aulora_client_board::Live::archived);
        let cards = cards.unwrap_or_default();
        let restores = self.arranges(cx).is_ok();
        let rows = cards.iter().map(|card| {
            let title = title(card);
            let (own, back) = (card.id.clone(), card.id.clone());
            let (desk, restoring) = (self.desk.clone(), self.desk.clone());
            let waits = self.open(cx).is_some_and(|open| open.is_waiting(&card.id));
            let id = |part: &str| self.desk.id(&format!("archived.{part}.{}", card.id));
            row()
                .w_full()
                .gap_2()
                .child(
                    kit::entry(colors, id("open"), title.clone())
                        .flex_1()
                        .min_w_0()
                        .child(kit::text(title.clone()))
                        .on_click(move |event, w, cx| desk.go("card", &own, event, w, cx)),
                )
                .when(restores, |x| {
                    x.child(
                        kit::button(colors, id("restore"), "Restore", Kind::Other, !waits)
                            .aria_label(format!("Restore {title}"))
                            .when(!waits, |x| {
                                x.on_click(move |_, _, cx| {
                                    restoring.with(cx, |boards, now| {
                                        boards.archive_card(&back, false, now)
                                    });
                                })
                            }),
                    )
                })
        });
        let rows: Vec<_> = rows.collect();
        let empty = rows.is_empty().then(|| {
            let id = self.desk.id("archived.none");
            kit::paragraph(id, "No card of this board is archived.")
        });
        col()
            .id(self.desk.id("archived"))
            .size_full()
            .overflow_y_scroll()
            .gap_1()
            .p_4()
            .child(kit::section(
                self.desk.id("archived.title"),
                "Archived cards",
            ))
            .children(empty)
            .children(rows)
            .into_any_element()
    }
}

impl Focusable for BoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        // The columns aren't drawn while the archive is.
        let current = self.current.as_ref().filter(|_| !self.archive);
        let current = current.and_then(|key| self.focus.get(key));
        current.unwrap_or(&self.page).clone()
    }
}

impl Render for BoardView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.over = None;
        }
        self.reach(w, cx);
        if std::mem::take(&mut self.begins)
            && let Some(adding) = &self.adding
        {
            w.focus(&adding.field.focus_handle(cx), cx);
        }
        let colors = self.desk.colors(cx);
        let page = col()
            .id(self.desk.id("page"))
            .size_full()
            .track_focus(&self.page)
            .on_key_down(cx.listener(Self::key));
        let open = self.open(cx);
        let is_reading = open.is_some_and(aulora_boards::Open::is_reading);
        let state = open.map(|open| open.fresh().clone());
        if let Some(aulora_boards::Fresh::Gone(why)) = &state {
            let words = kit::status(colors, self.desk.id("gone"), why.clone(), false);
            return page.p_6().child(words);
        }
        let age = state.and_then(|state| self.desk.age(&state, is_reading, cx));
        let age = age.map(|age| {
            let words = kit::status(colors, self.desk.id("age"), age, false);
            div().flex_none().px_4().py_1().child(words)
        });
        if self.board(cx).is_none() {
            return page.children(age);
        }
        let shown = if self.archive {
            self.archived(cx)
        } else {
            self.columns(w, cx)
        };
        page.child(self.toolbar(w, cx))
            .children(self.choices(cx))
            .children(age)
            .children(strays(&self.desk, &self.id, None, cx))
            .child(div().flex_1().min_h_0().w_full().child(shown))
    }
}

/// The text of a card that is read out as a whole.
pub(crate) fn sentence(parts: impl IntoIterator<Item = String>) -> String {
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod words {
    use super::*;

    #[test]
    fn a_sentence_leaves_out_what_is_not_there() {
        let parts = ["Roof".to_owned(), String::new(), "High".to_owned()];
        assert_eq!(sentence(parts), "Roof, High");
    }
}
