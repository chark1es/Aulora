//! The Launch board. Every view of a server's board draws the same cards, and
//! keeps its own filter, new card and scroll position.
use super::*;
use aulora_board::{Board, Card, CardId, Column};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[cfg(test)]
mod tests;

/// Below this the columns stack, because a card's owner and buttons no longer
/// fit side by side.
const WIDE: f32 = t::space(160);
const COLUMN_MAX: f32 = t::space(100);
/// How each column is written in a control's ID.
const KEYS: [&str; Column::ALL.len()] = ["todo", "doing", "done"];

/// A place keyboard focus can be, to scroll into view once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Header(Column),
    Form(Column),
    Card(CardId, Column),
}

pub(super) struct View {
    filter: Entity<input::TextInput>,
    title: Entity<input::TextInput>,
    /// The column whose new card form is open. Closing it keeps the text.
    pub(super) adding: Option<Column>,
    openers: [FocusHandle; Column::ALL.len()],
    /// Each card's back and forward buttons. They outlive the column a card is
    /// drawn in, so focus follows the card.
    moves: RefCell<HashMap<CardId, [FocusHandle; 2]>>,
    /// Scrolls the stacked columns together.
    page: ScrollHandle,
    /// Scroll each column when they are side by side.
    lists: [ScrollHandle; Column::ALL.len()],
    revealed: Rc<Cell<Option<Spot>>>,
    result: Option<(CardId, FocusHandle)>,
}

impl View {
    pub(super) fn new(tab: Tab, cx: &mut Context<Shell>) -> Self {
        let field = |cx: &mut Context<Shell>, id: &'static str, placeholder: &'static str| {
            let field = input::field(cx, id, placeholder);
            field.update(cx, |f, _| f.id = stable(tab, id));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        Self {
            filter: field(cx, "filter", "Filter cards"),
            title: field(cx, "title", "New card"),
            adding: None,
            openers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            moves: RefCell::default(),
            page: ScrollHandle::new(),
            lists: std::array::from_fn(|_| ScrollHandle::new()),
            revealed: Rc::default(),
            result: None,
        }
    }

    /// The text fields, so that window shortcuts can leave a composition alone.
    pub(super) fn fields(&self) -> [&Entity<input::TextInput>; 2] {
        [&self.filter, &self.title]
    }

    fn handles(&self, id: CardId, cx: &App) -> [FocusHandle; 2] {
        self.moves
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)))
            .clone()
    }

    /// Where the keyboard is. A press must not scroll the button away from
    /// under the pointer, so pointer focus doesn't count.
    fn spot(&self, board: &Board, w: &Window, cx: &App) -> Option<Spot> {
        if let Some((id, handle)) = &self.result
            && handle.is_focused(w)
        {
            return Some(Spot::Card(*id, board.card(*id)?.column));
        }
        if !w.last_input_was_keyboard() {
            return None;
        }
        if let Some(column) = self.adding
            && self.title.focus_handle(cx).is_focused(w)
        {
            return Some(Spot::Form(column));
        }
        if let Some(i) = self.openers.iter().position(|h| h.is_focused(w)) {
            return Some(Spot::Header(Column::ALL[i]));
        }
        let moves = self.moves.borrow();
        let (&id, _) = moves
            .iter()
            .find(|(_, handles)| handles.iter().any(|h| h.is_focused(w)))?;
        Some(Spot::Card(id, board.card(id)?.column))
    }
}

fn stable(tab: Tab, name: impl std::fmt::Display) -> SharedString {
    format!("board.{}.{name}", tab.0).into()
}

struct DragCard {
    server: usize,
    id: CardId,
    from: Column,
}
/// The card under the pointer during a drag.
struct Ghost(SharedString, Colors);
impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.1;
        div()
            .max_w(s(60))
            .p_2()
            .rounded(s(1))
            .bg(c(colors.surface_3))
            .border_1()
            .border_color(c(colors.accent))
            .text_color(c(colors.text))
            .shadow(elevation(colors))
            .child(self.0.clone())
    }
}

/// What every part of one drawn board reads.
struct Frame<'a> {
    server: usize,
    tab: Tab,
    colors: Colors,
    view: &'a View,
    board: &'a Board,
    query: &'a str,
    wide: bool,
    spot: Option<Spot>,
}

impl Frame<'_> {
    fn filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn field(&self, field: &Entity<input::TextInput>, w: &Window, cx: &App) -> Div {
        let colors = self.colors;
        let handle = field.focus_handle(cx);
        row()
            .flex_1()
            .min_w_0()
            .h(s(8))
            .px_2()
            .gap_2()
            .rounded(s(1))
            .bg(c(colors.surface_1))
            .border_1()
            .border_color(c(colors.control))
            .when(handle.is_focused(w), |x| x.shadow(ring(colors)))
            // Mouse only: the field in it takes the keyboard itself.
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                w.focus(&handle, cx);
                w.prevent_default();
            })
    }

    fn text(&self, field: &Entity<input::TextInput>, cx: &App) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .child(input::themed(field, self.colors, cx))
    }

    /// Doubles as the notice that nothing here is saved.
    fn status(&self) -> Control {
        let text: SharedString = if self.filtering() {
            let cards = self.board.cards();
            let found = cards.iter().filter(|card| card.matches(self.query)).count();
            format!("{found} of {} cards", cards.len()).into()
        } else {
            "This session only".into()
        };
        tiny(text.clone())
            .id("status")
            .stable(stable(self.tab, "status"))
            .role(Role::Status)
            // UIA and AT-SPI use the label, VoiceOver uses the value.
            .aria_label(text.clone())
            .aria_value(text)
            .a11y_synthetic_children(|builder| {
                let node = builder.parent_node();
                node.set_live(accesskit::Live::Polite);
                #[cfg(test)]
                {
                    mirror_id(node);
                    node.set_role_description(format!("{:?}", node.live().unwrap()));
                }
            })
            .flex_none()
            .text_color(c(self.colors.text_muted))
    }

    fn toolbar(&self, w: &Window, cx: &Context<Shell>) -> Div {
        let (tab, colors) = (self.tab, self.colors);
        let filter = &self.view.filter;
        row()
            .h(s(12))
            .flex_none()
            .px_3()
            .gap_3()
            .border_b_1()
            .border_color(c(colors.border))
            .child(
                self.field(filter, w, cx)
                    .max_w(s(72))
                    .child(icon(colors, "search"))
                    .child(self.text(filter, cx))
                    .when(!self.query.is_empty(), |x| {
                        x.child(
                            muted_button(colors, "Clear filter", "x")
                                .stable(stable(tab, "clear"))
                                .size(s(6))
                                .mr(-s(1))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.clear_board_filter(tab, w, cx)
                                })),
                        )
                    }),
            )
            .child(self.status().ml_auto())
    }

    /// Scrolls the focused part into view in the frame that first draws it
    /// there. Later frames leave the reader's own scrolling alone.
    fn tracker(&self, spot: Spot, scroll: &ScrollHandle) -> Option<Div> {
        if self.spot != Some(spot) || self.view.revealed.get() == Some(spot) {
            return None;
        }
        let revealed = self.view.revealed.clone();
        let scroll = scroll.clone();
        let tracker = canvas(
            move |part, w, cx| {
                revealed.set(Some(spot));
                let view = scroll.bounds();
                // The inset tracker measures inside the card border. Keep the border visible too.
                let part = part.dilate(px(1.));
                let shift = if part.top() < view.top() || part.size.height > view.size.height {
                    view.top() - part.top()
                } else if part.bottom() > view.bottom() {
                    view.bottom() - part.bottom()
                } else {
                    return;
                };
                let mut offset = scroll.offset();
                offset.y = (offset.y + shift).clamp(-scroll.max_offset().y, px(0.));
                scroll.set_offset(offset);
                // This frame already placed the cards at the old offset.
                w.defer(cx, |w, _| w.refresh());
            },
            |_, _, _, _| (),
        );
        Some(div().absolute().inset_0().child(tracker.size_full()))
    }

    /// Side by side, headers and forms stay put above the scrolling cards.
    fn page_tracker(&self, spot: Spot) -> Option<Div> {
        if self.wide {
            None
        } else {
            self.tracker(spot, &self.view.page)
        }
    }

    fn header(&self, column: Column, count: &str, cx: &Context<Shell>) -> Div {
        let (tab, colors) = (self.tab, self.colors);
        let open = self.view.adding == Some(column);
        row()
            .relative()
            .h(s(8))
            .flex_none()
            .gap_2()
            .child(label(column.title()).font_weight(weight(Weight::Semibold)))
            .child(tiny(count.to_owned()).text_color(c(colors.text_muted)))
            .child(spacer())
            .child(
                muted_button(colors, "Add a card", if open { "x" } else { "plus" })
                    .stable(stable(tab, format_args!("{}.add", KEYS[column as usize])))
                    .aria_label(format!("Add a card to {}", column.title()))
                    .aria_expanded(open)
                    .track_focus(&self.view.openers[column as usize])
                    .on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.toggle_card_form(tab, column, w, cx)
                        }),
                    ),
            )
            .children(self.page_tracker(Spot::Header(column)))
    }

    fn form(&self, column: Column, w: &Window, cx: &Context<Shell>) -> Div {
        let (tab, colors) = (self.tab, self.colors);
        let title = &self.view.title;
        let id = stable(tab, "save");
        row()
            .relative()
            .flex_none()
            .gap_1()
            .child(self.field(title, w, cx).child(self.text(title, cx)))
            .child(if title.read(cx).content.trim().is_empty() {
                disabled_button(colors, id, "Add card", "check")
            } else {
                button(colors, "Add card", "check")
                    .stable(id)
                    .on_click(cx.listener(move |this, _, w, cx| this.add_card(tab, w, cx)))
            })
            .children(self.page_tracker(Spot::Form(column)))
    }

    /// The buttons that move a card one column, back then forward.
    fn moves(&self, card: &Card, w: &Window, cx: &Context<Shell>) -> Vec<Control> {
        let (tab, colors, id) = (self.tab, self.colors, card.id);
        let handles = self.view.handles(id, cx);
        [false, true]
            .into_iter()
            .filter_map(|forward| {
                let to = card.column.beside(forward)?;
                let (name, key, glyph) = match (forward, self.wide) {
                    (false, true) => ("Move back", "back", "left"),
                    (true, true) => ("Move forward", "forward", "right"),
                    (false, false) => ("Move back", "back", "up"),
                    (true, false) => ("Move forward", "forward", "down"),
                };
                // Another view can move the card and take away the focused
                // button. The one that is left then takes over its focus.
                let other = &handles[usize::from(!forward)];
                let handle = if card.column.beside(!forward).is_none() && other.is_focused(w) {
                    other
                } else {
                    &handles[usize::from(forward)]
                };
                Some(
                    muted_button(colors, name, glyph)
                        .stable(stable(tab, format_args!("card.{}.{key}", id.0)))
                        .aria_label(format!("Move {} to {}", card.title, to.title()))
                        .track_focus(handle)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.step_card(tab, id, forward, w, cx)
                        })),
                )
            })
            .collect()
    }

    fn card(&self, card: &Card, w: &Window, cx: &Context<Shell>) -> Control {
        let colors = self.colors;
        let id = stable(self.tab, format_args!("card.{}", card.id.0));
        let selector = id.to_string();
        let ghost: SharedString = card.title.clone().into();
        let scroll = if self.wide {
            &self.view.lists[card.column as usize]
        } else {
            &self.view.page
        };
        col()
            .relative()
            .id(("card", card.id.0))
            .stable(id)
            .debug_selector(move || selector)
            .role(Role::ListItem)
            .aria_label(match card.owner {
                Some(owner) => format!("{}, {owner}", card.title),
                None => card.title.clone(),
            })
            .flex_none()
            .gap_1()
            .p_2()
            .rounded(s(1))
            .bg(c(colors.surface_2))
            .border_1()
            .border_color(c(colors.border))
            .when_some(
                self.view.result.as_ref().filter(|(id, _)| *id == card.id),
                |x, (_, handle)| {
                    x.track_focus(handle)
                        .focus(|x| x.border_color(c(colors.focus)))
                },
            )
            .cursor_grab()
            .hover(|x| x.border_color(c(colors.control)))
            .on_drag(
                DragCard {
                    server: self.server,
                    id: card.id,
                    from: card.column,
                },
                move |_, _, _, cx| cx.new(|_| Ghost(ghost.clone(), colors)),
            )
            .child(div().w_full().child(card.title.clone()))
            .child(
                row()
                    .gap_2()
                    .when_some(card.owner, |x, owner| {
                        x.children(
                            chat::PEOPLE
                                .iter()
                                .find(|(_, name)| *name == owner)
                                .map(|(image, _)| avatar(image, 5)),
                        )
                        .child(
                            tiny(owner)
                                .min_w_0()
                                .truncate()
                                .text_color(c(colors.text_muted)),
                        )
                    })
                    .child(spacer())
                    .child(row().flex_none().children(self.moves(card, w, cx))),
            )
            .children(self.tracker(Spot::Card(card.id, card.column), scroll))
    }

    fn column(&self, column: Column, w: &Window, cx: &Context<Shell>) -> Control {
        let colors = self.colors;
        let key = KEYS[column as usize];
        let all = || {
            let cards = self.board.cards().iter();
            cards.filter(move |card| card.column == column)
        };
        let total = all().count();
        let shown: Vec<_> = all().filter(|card| card.matches(self.query)).collect();
        let count = if self.filtering() {
            format!("{} of {total}", shown.len())
        } else {
            total.to_string()
        };
        let size = shown.len();
        let noun = if total == 1 { "card" } else { "cards" };
        let list = col()
            .id("cards")
            .stable(stable(self.tab, key))
            .role(Role::List)
            .aria_label(format!("{}, {count} {noun}", column.title()))
            .gap_2()
            .children(shown.into_iter().enumerate().map(|(i, card)| {
                self.card(card, w, cx)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(size)
            }));
        let server = self.server;
        col()
            .id(("column", column as usize))
            .debug_selector(|| format!("column.{key}"))
            .p_1()
            .gap_2()
            .rounded(s(1))
            .can_drop(move |drag, _, _| {
                drag.downcast_ref::<DragCard>()
                    .is_some_and(|drag| drag.server == server && drag.from != column)
            })
            .drag_over::<DragCard>(move |x, _, _, _| x.bg(c(colors.accent_soft)))
            .on_drop(cx.listener(move |this, drag: &DragCard, _, cx| {
                if drag.server == this.server {
                    this.move_card(drag.id, column, cx);
                }
            }))
            .child(self.header(column, &count, cx))
            .when(self.view.adding == Some(column), |x| {
                x.child(self.form(column, w, cx))
            })
            .map(|x| {
                if self.wide {
                    x.flex_1().min_w_0().max_w(d(COLUMN_MAX)).h_full().child(
                        list.flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.view.lists[column as usize]),
                    )
                } else {
                    x.flex_none().child(list)
                }
            })
    }

    fn columns(&self, w: &Window, cx: &Context<Shell>) -> Control {
        let columns = Column::ALL.map(|column| self.column(column, w, cx));
        // With each column's own padding, cards line up with the toolbar.
        let body = div()
            .id("columns")
            .flex()
            .flex_1()
            .min_h_0()
            .p_2()
            .children(columns);
        if self.wide {
            body.gap_1()
        } else {
            body.flex_col()
                .gap_2()
                .overflow_y_scroll()
                .track_scroll(&self.view.page)
        }
    }
}

impl Shell {
    /// Focus the card itself, without making a move button the default action.
    pub(super) fn reveal_card(
        &mut self,
        tab: Tab,
        id: CardId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.boards.get_mut(&tab) else {
            return;
        };
        let Some(card) = self.boards.read(cx)[self.server].card(id) else {
            return;
        };
        if !card.matches(&view.filter.read(cx).content) {
            view.filter.update(cx, |f, cx| f.reset(w, cx));
        }
        view.revealed.set(None);
        let handle = cx.focus_handle();
        w.focus(&handle, cx);
        view.result = Some((id, handle));
        cx.notify();
    }

    pub(super) fn board(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let view = &self.views.boards[&tab];
        let board = &self.boards.read(cx)[self.server];
        let spot = view.spot(board, w, cx);
        if spot.is_none() {
            view.revealed.set(None);
        }
        let frame = Frame {
            server: self.server,
            tab,
            colors,
            view,
            board,
            query: &view.filter.read(cx).content,
            wide: width >= WIDE,
            spot,
        };
        col().flex_1().min_h_0().child(
            col()
                .id("board")
                .stable(format!("preview.{}", tab.0))
                .track_focus(&self.views.previews[&tab])
                .role(Role::Article)
                .aria_label(navigation::title(self.views.routes[&tab]))
                .flex_1()
                .min_h_0()
                .bg(c(colors.chat))
                .focus_visible(|x| {
                    x.shadow(vec![
                        BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
                            .spread_radius(px(2.))
                            .inset(),
                    ])
                })
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    if this.board_key(tab, &e.keystroke, w, cx) {
                        cx.stop_propagation()
                    }
                }))
                .child(frame.toolbar(w, cx))
                .child(frame.columns(w, cx)),
        )
    }

    fn board_key(
        &mut self,
        tab: Tab,
        stroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.views.boards.get(&tab) else {
            return false;
        };
        if view
            .fields()
            .iter()
            .any(|f| f.read(cx).marked_range.is_some())
        {
            return false;
        }
        if stroke.modifiers != Modifiers::default() {
            return false;
        }
        let naming = view.title.focus_handle(cx).is_focused(w);
        let filtering =
            view.filter.focus_handle(cx).is_focused(w) && !view.filter.read(cx).content.is_empty();
        match stroke.key.as_str() {
            "enter" if naming => self.add_card(tab, w, cx),
            "escape" if naming => self.close_card_form(tab, w, cx),
            "escape" if filtering => self.clear_board_filter(tab, w, cx),
            _ => return false,
        }
        true
    }

    fn clear_board_filter(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.boards.get(&tab) else {
            return;
        };
        let filter = view.filter.clone();
        filter.update(cx, |f, cx| f.reset(w, cx));
        w.focus(&filter.focus_handle(cx), cx);
    }

    fn toggle_card_form(
        &mut self,
        tab: Tab,
        column: Column,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.boards.get_mut(&tab) else {
            return;
        };
        if view.adding == Some(column) {
            return self.close_card_form(tab, w, cx);
        }
        view.adding = Some(column);
        let field = view.title.clone();
        field.update(cx, |f, cx| {
            f.placeholder = format!("New card in {}", column.title()).into();
            cx.notify()
        });
        w.focus(&field.focus_handle(cx), cx);
        cx.notify()
    }

    fn close_card_form(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.boards.get_mut(&tab) else {
            return;
        };
        if let Some(column) = view.adding.take() {
            w.focus(&view.openers[column as usize], cx);
            cx.notify()
        }
    }

    /// Adds the typed card and leaves the form open for the next one.
    fn add_card(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.views.boards.get(&tab) else {
            return;
        };
        let Some(column) = view.adding else { return };
        let field = view.title.clone();
        let input = field.read(cx);
        if input.marked_range.is_some() {
            return;
        }
        let title = input.content.clone();
        let server = self.server;
        let shown = self.boards.update(cx, |boards, cx| {
            let board = &mut boards[server];
            let id = board.add(column, &title)?;
            cx.notify();
            board.card(id).cloned()
        });
        let Some(card) = shown else { return };
        // A filter that hides the new card would make it look lost.
        if !card.matches(&view.filter.read(cx).content) {
            view.filter.update(cx, |f, cx| f.reset(w, cx));
        }
        view.lists[column as usize].set_offset(Point::default());
        field.update(cx, |f, cx| f.reset(w, cx));
        w.focus(&field.focus_handle(cx), cx);
        self.speak("Card added", cx);
    }

    fn move_card(&mut self, id: CardId, to: Column, cx: &mut Context<Self>) -> bool {
        let server = self.server;
        let moved = self.boards.update(cx, |boards, cx| {
            let moved = boards[server].move_to(id, to);
            if moved {
                cx.notify()
            }
            moved
        });
        if moved {
            self.speak(
                match to {
                    Column::Todo => "Moved to To do",
                    Column::Doing => "Moved to In progress",
                    Column::Done => "Moved to Done",
                },
                cx,
            )
        }
        moved
    }

    /// Moves a card one column and keeps focus on it, on the same button while
    /// the card can go further.
    fn step_card(
        &mut self,
        tab: Tab,
        id: CardId,
        forward: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let card = self.boards.read(cx)[self.server].card(id);
        let Some(to) = card.and_then(|card| card.column.beside(forward)) else {
            return;
        };
        if !self.move_card(id, to, cx) {
            return;
        }
        let Some(view) = self.views.boards.get(&tab) else {
            return;
        };
        view.lists[to as usize].set_offset(Point::default());
        let onward = to.beside(forward).is_some() == forward;
        w.focus(&view.handles(id, cx)[usize::from(onward)], cx);
    }
}
