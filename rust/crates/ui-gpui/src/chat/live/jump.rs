//! The jump control in the status row above the composer, and Esc. Both
//! are ways back to unread messages the reader has not seen yet.
use super::status::count_text;
use super::*;
use crate::chat::timeline::Landing;
use std::rc::Rc;

/// Spoken once in the polite status region when Esc marks the
/// conversation read.
pub(super) const MARKED_READ: &str = "Marked as read";

/// The jump control's accessible description, which screen readers offer
/// as a hint after its name.
pub(super) const ESCAPE_HINT: &str = "Escape marks this conversation as read";

/// Which way the jump control goes. Normally it points toward the oldest
/// unread row: down while that row starts at or below the top of the view,
/// and up while it starts above. While a manual mark holds, it points down
/// while an unread row reaches below the view, and up only after that.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Direction {
    Down,
    Up,
}

/// The jump control's direction, the row it goes to, and how many rows it
/// counts. The count is every unread row, which is what Esc clears.
pub(super) struct Jump {
    pub(super) direction: Direction,
    pub(super) target: usize,
    /// Move down one page: the target row is already at the top and reaches
    /// below the view.
    page: bool,
    pub(super) count: usize,
}

/// The previous row's bottom padding and one line of its text, so the
/// reader can read where they left off.
fn context() -> Pixels {
    row_padding() + d(t::COPY_LINE)
}

impl Timeline {
    /// GPUI's end-of-list anchor, where it reports the item count as the
    /// top and gives no item bounds.
    pub(super) fn at_end(&self) -> bool {
        self.list.logical_scroll_top().item_ix >= self.rows.len()
    }

    /// Moves the scroll anchor and returns where it starts, in pixels from
    /// the top of the content, using measured heights.
    fn start_of(&self, item_ix: usize, offset_in_item: Pixels) -> Pixels {
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item,
        });
        -self.list.scroll_px_offset_for_scrollbar().y
    }

    /// Whether a row starts above the viewport's top edge. At the end anchor
    /// this compares where the row starts with the end scroll offset, using
    /// measured heights, then restores the anchor for the next layout.
    pub(super) fn above(&self, index: usize) -> bool {
        let top = self.list.logical_scroll_top();
        if !self.at_end() {
            return index < top.item_ix || (index == top.item_ix && top.offset_in_item > px(0.));
        }
        let end = self.list.max_offset_for_scrollbar().y;
        let (start, next, total) = (
            self.start_of(index, px(0.)),
            self.start_of(index + 1, px(0.)),
            self.start_of(self.rows.len(), px(0.)),
        );
        self.list.scroll_to_end();
        // A row with no measured height has not painted since it arrived. It
        // was skipped if measured rows follow it, and is new if none do.
        total > start && (next == start || start < end)
    }

    /// Whether any part of a row lies below the viewport. Nothing does at
    /// the end anchor. Elsewhere a row that has not been measured since it
    /// arrived is not on screen yet, so it does.
    fn reaches_below(&self, index: usize) -> bool {
        let bottom = self.list.viewport_bounds().bottom();
        !self.at_end()
            && self
                .list
                .bounds_for_item(index)
                .is_none_or(|row| row.bottom() > bottom)
    }

    /// Whether a row's bottom edge is below the viewport. An unmeasured row
    /// after the top one has not been on screen yet, so its edge is.
    fn ends_below(&self, index: usize) -> bool {
        let top = self.list.logical_scroll_top().item_ix;
        let bottom = self.list.viewport_bounds().bottom();
        !self.at_end()
            && self
                .list
                .bounds_for_item(index)
                .map_or(index > top, |row| row.bottom() > bottom)
    }

    /// Whether landing on a row would raise it: it starts lower than the
    /// line of context under the top of the view. Half a pixel allows for
    /// rounding in a row that has just landed.
    fn below_landing(&self, index: usize) -> bool {
        let landed = self.list.viewport_bounds().top() + context() + px(0.5);
        self.list
            .bounds_for_item(index)
            .is_none_or(|row| row.top() > landed)
    }

    /// Where the control goes from the unread rows, in order. Painting reads
    /// them, so it offers the oldest.
    fn seek(&self, rows: &[usize]) -> Option<(Direction, usize, bool)> {
        let (&first, &last) = (rows.first()?, rows.last()?);
        if self.above(first) {
            Some((Direction::Up, first, false))
        } else if self.reaches_below(last) {
            Some((Direction::Down, first, false))
        } else {
            None
        }
    }

    /// Painting reads nothing while a mark holds, so the control walks down
    /// the run and then offers its start. It lands on the next row that
    /// reaches below the view, or pages through one already at the top, so
    /// no text is skipped.
    fn walk(&self, rows: &[usize]) -> Option<(Direction, usize, bool)> {
        if let Some(&next) = rows.iter().find(|&&row| self.ends_below(row)) {
            return Some((Direction::Down, next, !self.below_landing(next)));
        }
        let &first = rows.first()?;
        self.above(first).then_some((Direction::Up, first, false))
    }

    /// The one way to land on a row, shared by returning, jumping, holding
    /// and revealing. The row goes just below the top of the view with the
    /// last line of the previous message above it. The request stays until
    /// a layout has measured both rows at the current width, and is then
    /// applied once more unless the view has moved.
    pub(super) fn land(&self, index: usize) {
        self.show_with_context(index);
        self.landing.set(Some(Landing {
            index,
            top: self.list.logical_scroll_top(),
            laid_out: false,
        }));
    }

    /// With the previous row unmeasured, as after a width change, the row
    /// starts at the top until the next layout measures it.
    fn show_with_context(&self, index: usize) {
        let Some(previous) = index.checked_sub(1) else {
            self.start_of(index, px(0.));
            return;
        };
        // Only a height at this width counts. The list also keeps the one from
        // the last width, as an estimate.
        let height = self.list.height(previous);
        if height > px(0.) {
            self.start_of(previous, (height - context()).max(px(0.)));
        } else {
            self.start_of(index, px(0.));
        }
    }

    /// Applies a landing again after the layout that measured its rows,
    /// unless the view has moved since.
    pub(super) fn settle_landing(&self) {
        let Some(landing) = self.landing.get().filter(|l| l.laid_out) else {
            return;
        };
        self.landing.set(None);
        if self.list.logical_scroll_top() == landing.top {
            self.show_with_context(landing.index);
        }
    }

    /// Marks a new landing as laid out by this frame. Returns whether one
    /// waits for the next frame.
    pub(super) fn lay_out_landing(&self) -> bool {
        let Some(mut landing) = self.landing.get().filter(|l| !l.laid_out) else {
            return false;
        };
        let current = self.list.logical_scroll_top() == landing.top;
        landing.laid_out = true;
        self.landing.set(current.then_some(landing));
        current
    }
}

impl Shell {
    /// The control is offered while the oldest unread row starts above the
    /// view, or while an unread row reaches below it. Rows already on screen
    /// are marked by the New line, so they offer no control.
    pub(super) fn jump_target(&self, tab: Tab) -> Option<Jump> {
        let (live, read, view) = (
            self.live.as_ref()?,
            self.reading()?,
            self.views.timelines.get(&tab)?,
        );
        // Rows are in sequence order.
        let rows: Vec<_> = read
            .unread
            .keys()
            .filter_map(|&seq| live.index_of(seq))
            .collect();
        let (direction, target, page) = if read.holding() {
            view.walk(&rows)?
        } else {
            view.seek(&rows)?
        };
        Some(Jump {
            direction,
            target,
            page,
            count: read.unread.len(),
        })
    }

    /// Lands on the control's row, with the New line above it when it starts
    /// the run, or moves a page down. Unless a mark holds, only rows that
    /// then paint are read, and pressing again continues down. Returns the
    /// row a keyboard press should focus.
    pub(super) fn jump(&mut self, tab: Tab) -> Option<usize> {
        let Jump { target, page, .. } = self.jump_target(tab)?;
        let view = self.views.timelines.get(&tab)?;
        if page {
            return Some(view.page(true, target));
        }
        view.land(target);
        Some(target)
    }

    /// A keyboard user lands on the row the control moved to, whose name
    /// starts "New messages. " when it begins the run. A pointer click
    /// leaves the reader in the composer.
    pub(super) fn activate_latest(
        &mut self,
        tab: Tab,
        keyboard: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.jump(tab);
        let focus = match target {
            Some(index) if keyboard => self.views.timelines[&tab].rows[index].focus.clone(),
            _ => self.editor(tab).focus_handle(cx),
        };
        w.focus(&focus, cx);
        cx.notify();
    }

    /// VoiceOver's VO-Space, Narrator's Invoke, Voice Control and Switch
    /// Control send an accessibility Click. GPUI would otherwise turn it into
    /// a pointer click, so these users land where keyboard users do.
    pub(super) fn assistive_activation(
        &mut self,
        tab: Tab,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_latest(tab, true, w, cx);
    }

    /// When the control or a row disappears under focus, focus moves to
    /// the composer, which is the control's Tab successor. The control goes
    /// when its rows were read elsewhere, Esc cleared them, or access was
    /// denied. A row goes when a snapshot drops it, with any of its actions
    /// that had focus. Their focus handles live until this frame, and GPUI
    /// still holds the last frame's tree, so it knows where focus was.
    ///
    /// An announcement made with the change, such as "No access", would
    /// reach screen readers in the same update as the focus move, which
    /// cuts it off. The status region then stays empty for this frame and
    /// speaks in the next.
    pub(super) fn keep_focus_on_the_conversation(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut lost = None;
        for (&tab, view) in &mut self.views.timelines {
            if std::mem::take(&mut view.retired)
                .iter()
                .any(|h| h.contains_focused(w, cx))
            {
                lost = Some(tab);
            }
        }
        lost = self.close_orphaned_menu(w).or(lost);
        lost = lost.or_else(|| {
            self.views.timelines.iter().find_map(|(&tab, view)| {
                (view.latest.is_focused(w) && self.jump_target(tab).is_none()).then_some(tab)
            })
        });
        let feedback = &mut self.feedback;
        let unspoken = feedback.drawn != feedback.generation && !feedback.announcement.is_empty();
        feedback.drawn = feedback.generation;
        if let Some(tab) = lost {
            w.focus(&self.editor(tab).focus_handle(cx), cx);
            self.feedback.repeating |= unspoken;
        }
    }

    /// Esc in the composer, timeline or jump control of a displayed Design
    /// view marks the conversation read and clears the New line, as in
    /// Slack and Discord. It is an explicit act, so inference still needs
    /// painted bodies. The status region says so once. Returns false, so
    /// Esc propagates, when there is nothing to clear.
    pub(crate) fn escape_marks_read(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.live.is_none() || self.reading().is_none_or(|r| !r.has_unread_state()) {
            return false;
        }
        let inside = self.views.timelines.iter().find_map(|(&tab, view)| {
            let on_control = view.latest.is_focused(w);
            (self.showing_design(tab)
                && (on_control
                    || self.editor(tab).focus_handle(cx).is_focused(w)
                    || view.rows.iter().any(|r| r.focus.contains_focused(w, cx))))
            .then_some((tab, on_control))
        });
        let Some((tab, on_control)) = inside else {
            return false;
        };
        self.reading_mut().mark_read();
        let arrivals = &mut self.live.as_mut().unwrap().arrivals;
        if on_control {
            // Screen readers cut off a live-region change that arrives with
            // a focus move, so the confirmation follows a frame later.
            arrivals.marked_read_after_focus();
            w.focus(&self.editor(tab).focus_handle(cx), cx);
        } else {
            arrivals.marked_read();
        }
        cx.notify();
        true
    }

    pub(in crate::chat) fn latest(&self, tab: Tab, cx: &Context<Self>) -> Option<Control> {
        let colors = self.colors();
        let jump = self.jump_target(tab)?;
        let text = count_text(jump.count);
        let (name, glyph) = match jump.direction {
            Direction::Down => ("Jump to new messages", "down"),
            Direction::Up => ("Jump to earlier new messages", "up"),
        };
        let shell = cx.weak_entity();
        let control = control(colors, "latest", format!("{text}. {name}"))
            .stable(view_id(tab, "latest"))
            .debug_selector(|| view_id(tab, "latest").to_string())
            .track_focus(&self.views.timelines[&tab].latest)
            .aria_description(ESCAPE_HINT)
            .h(s(6))
            .px_2()
            .gap_1()
            .bg(c(colors.surface_2))
            // Graphite: 01g keeps Ember for focus and for-you items, and
            // these are plain unread messages.
            .text_color(c(colors.text))
            .hover(|x| x.bg(c(colors.surface_3)))
            .child(tiny(text).font_weight(weight(Weight::Semibold)))
            .child(icon(colors, glyph))
            .on_click(cx.listener(move |shell, e: &ClickEvent, w, cx| {
                shell.activate_latest(tab, e.is_keyboard(), w, cx)
            }));
        // A matched listener stops GPUI's synthesized mouse click.
        Some(on_assistive(
            control,
            view_id(tab, "latest"),
            ASSISTIVE_ACTION,
            Rc::new(move |_, w, cx| {
                let _ = shell.update(cx, |shell, cx| shell.assistive_activation(tab, w, cx));
            }),
        ))
    }
}

/// The accessibility action the control handles itself.
pub(super) const ASSISTIVE_ACTION: accesskit::Action = accesskit::Action::Click;

type A11yListener = Rc<dyn Fn(Option<&accesskit::ActionData>, &mut Window, &mut App)>;

/// An accessibility action listener as GPUI holds it.
pub(super) struct Assistive {
    pub(super) action: accesskit::Action,
    pub(super) listener: A11yListener,
}

#[cfg(test)]
thread_local! {
    /// What each rendered control registered with GPUI, by stable ID. Only
    /// the registered closure owns it, so the entry is live only while
    /// GPUI keeps that registration. GPUI 0.3.0 has no public way to send
    /// an AccessKit action, so tests call exactly what GPUI would.
    pub(super) static REGISTERED: std::cell::RefCell<HashMap<SharedString, std::rc::Weak<Assistive>>> =
        Default::default();
}

/// Registers `listener` for `action` on a control. The closure GPUI keeps
/// is the only owner of the registration that tests can reach.
fn on_assistive(
    control: Control,
    id: SharedString,
    action: accesskit::Action,
    listener: A11yListener,
) -> Control {
    let registered = Rc::new(Assistive { action, listener });
    #[cfg(test)]
    REGISTERED.with_borrow_mut(|r| r.insert(id, Rc::downgrade(&registered)));
    #[cfg(not(test))]
    let _ = id;
    control.on_a11y_action(registered.action, move |data, w, cx| {
        (registered.listener)(data, w, cx)
    })
}
