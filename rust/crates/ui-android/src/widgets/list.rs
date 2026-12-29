//! A RecyclerView whose rows Rust fills. It decides what stays in view when the
//! list changes size, and gives keyboard focus back to a row that was recycled.
//! Rows are named by stable ids, so older rows can go in above without moving
//! what is on screen.

use std::{cell::Cell, time::Duration};

use aulora_tokens as tokens;
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::*;
use crate::{diagnostics, host::Host};

/// What a view without an id has.
const NO_ID: jint = -1;
const FOCUS_BEFORE_DESCENDANTS: jint = 0x2_0000;
const FOCUS_AFTER_DESCENDANTS: jint = 0x4_0000;

/// What stays in view when the keyboard, or anything else, resizes the list.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Follow {
    /// The last row.
    End,
    /// The row with this id, near the top.
    Row(jlong),
    /// A place inside the row with this id: how much of it is above the list.
    Inside(jlong, f32),
    /// Whatever the reader scrolled to.
    Reader,
}

/// Where someone reads: a row, and how much of it is above the list, from 0 to 1. Rows
/// change their height with the width of the screen, so this isn't in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub row: usize,
    pub above: f32,
}

/// One change of a list whose rows have ids of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Removed(usize, usize),
    Inserted(usize, usize),
    Changed(usize, usize),
}

/// What turns `old` into `new`. Each row is an id, and something that differs when the row
/// does. The parts at both ends that have the same ids stay where they are.
fn changes<T: PartialEq>(old: &[(jlong, T)], new: &[(jlong, T)]) -> Vec<Change> {
    let same = |pair: &(&(jlong, T), &(jlong, T))| pair.0.0 == pair.1.0;
    let start = old.iter().zip(new).take_while(same).count();
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let ends = old_rest.iter().rev().zip(new_rest.iter().rev());
    let end = ends.take_while(same).count();
    let mut out = vec![];
    if old_rest.len() > end {
        out.push(Change::Removed(start, old_rest.len() - end));
    }
    if new_rest.len() > end {
        out.push(Change::Inserted(start, new_rest.len() - end));
    }
    let kept = (0..start).map(|at| (at, at)).chain(
        (1..=end)
            .rev()
            .map(|back| (old.len() - back, new.len() - back)),
    );
    for (before, after) in kept {
        if old[before].1 == new[after].1 {
            continue;
        }
        match out.last_mut() {
            Some(Change::Changed(first, count)) if *first + *count == after => *count += 1,
            _ => out.push(Change::Changed(after, 1)),
        }
    }
    out
}

pub struct List {
    view: Global<RecyclerView<'static>>,
    layout: Global<LinearLayoutManager<'static>>,
    adapter: Global<RowAdapter<'static>>,
    listener: Global<LayoutListener<'static>>,
    /// Loads older rows once the list lets its adapter change.
    later: Global<Later<'static>>,
    waiting: Cell<bool>,
    follow: Cell<Follow>,
    /// The list's height at the last layout.
    height: Cell<jint>,
    /// A row that had keyboard focus when it scrolled away. The list itself holds
    /// the focus until the row is back.
    /// With the number of the control in the row.
    parked: Cell<Option<(jlong, jint)>>,
    /// The place inside a row still has to be found, once the row is laid out.
    settling: Cell<bool>,
}

impl List {
    /// Adds the list to `root`, with `name` for screen readers. A list that keeps
    /// to its end starts there.
    pub fn new(
        env: &mut Env,
        host: &Host,
        screen: jint,
        root: &LinearLayout,
        spoken: &str,
        keeps_end: bool,
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let list = RecyclerView::new(env, context)?;
        name(env, list.as_ref(), spoken)?;
        // Rows would otherwise fade out and in on every change.
        list.set_item_animator(env, ItemAnimator::null())?;
        let layout = LinearLayoutManager::new(env, context)?;
        layout.set_stack_from_end(env, keeps_end)?;
        list.set_layout_manager(env, &layout)?;
        let scroll = ScrollListener::new(env, host.id, screen)?;
        list.add_on_scroll_listener(env, &scroll)?;
        let view: &View = list.as_ref();
        let listener = LayoutListener::new(env, host.id, screen)?;
        view.get_view_tree_observer(env)?
            .add_on_global_layout_listener(env, &listener)?;
        let adapter = RowAdapter::new(env, host.id, screen)?;
        let rows: &Adapter = adapter.as_ref();
        rows.set_has_stable_ids(env, true)?;
        let later = Later::new(env, host.id, screen)?;
        add(env, root, &list, MATCH_PARENT, 0, 1.)?;
        let follow = if keeps_end {
            Follow::End
        } else {
            Follow::Reader
        };
        Ok(Self {
            view: env.new_global_ref(&list)?,
            layout: env.new_global_ref(&layout)?,
            adapter: env.new_global_ref(&adapter)?,
            listener: env.new_global_ref(&listener)?,
            later: env.new_global_ref(&later)?,
            waiting: Cell::new(false),
            follow: Cell::new(follow),
            height: Cell::new(0),
            parked: Cell::new(None),
            settling: Cell::new(false),
        })
    }

    /// The screen gets every touch from now on, before the rows do. See [`Screen::touched`].
    ///
    /// [`Screen::touched`]: crate::Screen::touched
    pub fn watch_touches(&self, env: &mut Env, host: &Host, screen: jint) -> Result<()> {
        let listener = SwipeListener::new(env, host.id, screen)?;
        self.view.add_on_item_touch_listener(env, &listener)
    }

    pub fn view(&self) -> &View<'static> {
        self.view.as_ref()
    }

    fn rows(&self) -> &Adapter<'static> {
        self.adapter.as_ref()
    }

    /// Asks for the rows. The screen has to be the current one by now.
    pub fn fill(&self, env: &mut Env) -> Result<()> {
        self.view.set_adapter(env, self.rows())
    }

    /// Lets go of every row and listener.
    pub fn close(&self, env: &mut Env) -> Result<()> {
        let view = self.view();
        view.remove_callbacks(env, &self.later)?;
        view.get_view_tree_observer(env)?
            .remove_on_global_layout_listener(env, &self.listener)?;
        self.view.clear_on_scroll_listeners(env)?;
        self.view.set_adapter(env, Adapter::null())
    }

    /// Any row may be different now, and there may be more or fewer.
    pub fn changed(&self, env: &mut Env) -> Result<()> {
        self.rows().notify_data_set_changed(env)
    }

    /// Tells Android which rows differ, so that the others keep their views, their focus
    /// and their place.
    pub fn update<T: PartialEq>(
        &self,
        env: &mut Env,
        old: &[(jlong, T)],
        new: &[(jlong, T)],
    ) -> Result<()> {
        for change in changes(old, new) {
            let rows = self.rows();
            match change {
                Change::Removed(at, count) => {
                    rows.notify_item_range_removed(env, at as jint, count as jint)?;
                }
                Change::Inserted(at, count) => {
                    rows.notify_item_range_inserted(env, at as jint, count as jint)?;
                }
                Change::Changed(at, count) => {
                    rows.notify_item_range_changed(env, at as jint, count as jint)?;
                }
            }
        }
        Ok(())
    }

    /// A row has gone to another place because somebody carries it. The others only make room,
    /// and the list doesn't scroll. Android would follow the row if it was the first one in view.
    pub fn carried(&self, env: &mut Env, from: usize, to: usize) -> Result<()> {
        let first = self.layout.find_first_visible_item_position(env)?;
        let row = self.layout.find_view_by_position(env, first)?;
        let top = if row.is_null() { 0 } else { row.get_top(env)? };
        self.rows()
            .notify_item_moved(env, from as jint, to as jint)?;
        if first < 0 {
            return Ok(());
        }
        self.layout.scroll_to_position_with_offset(env, first, top)
    }

    /// Scrolls for a finger that carries a row, by so many pixels. Nothing if there is no more
    /// in that direction.
    pub fn scroll_by(&self, env: &mut Env, down: jint) -> Result<bool> {
        if down == 0 || !self.view().can_scroll_vertically(env, down)? {
            return Ok(false);
        }
        self.view().scroll_by(env, 0, down)?;
        Ok(true)
    }

    /// `count` older rows are now above the ones there were.
    pub fn grew_above(&self, env: &mut Env, count: usize) -> Result<()> {
        diagnostics::count(|counts| &counts.pages);
        self.rows()
            .notify_item_range_inserted(env, 0, count as jint)
    }

    /// The place of a row, or of a view inside one. Nothing if the list no longer
    /// shows it.
    pub fn position(&self, env: &mut Env, view: &View) -> Result<Option<usize>> {
        let row = self.view.find_containing_item_view(env, view)?;
        if row.is_null() {
            return Ok(None);
        }
        let position = self.view.get_child_adapter_position(env, &row)?;
        Ok(usize::try_from(position).ok())
    }

    /// How far the list is below the top of the window.
    pub fn top(&self, env: &mut Env) -> Result<jint> {
        place_of(env, self.view()).map(|(_, top)| top)
    }

    /// The rows that are laid out: their places in the list, and where each begins and ends, from
    /// the top of the window.
    pub fn stands(&self, env: &mut Env) -> Result<Vec<(usize, jint, jint)>> {
        let top = self.top(env)?;
        let group: &ViewGroup = self.view.as_ref();
        let mut stands = Vec::new();
        for index in 0..group.get_child_count(env)? {
            let row = group.get_child_at(env, index)?;
            let position = self.view.get_child_adapter_position(env, &row)?;
            // One that has just been taken out has none.
            if let Ok(position) = usize::try_from(position) {
                let begin = top + row.get_top(env)?;
                stands.push((position, begin, begin + row.get_height(env)?));
            }
        }
        Ok(stands)
    }

    /// Goes to the last row, and stays there as the list changes size.
    pub fn follow_end(&self, env: &mut Env, rows: usize) -> Result<()> {
        self.follow.set(Follow::End);
        self.go_to_end(env, rows)
    }

    /// The end of the last row, which can be taller than the list. With an offset, Android
    /// would go to its beginning.
    fn go_to_end(&self, env: &mut Env, rows: usize) -> Result<()> {
        let last = rows.saturating_sub(1) as jint;
        self.layout.scroll_to_position(env, last)
    }

    /// Keeps a row in view until the reader scrolls, without moving to it now.
    pub fn hold(&self, id: jlong) {
        self.follow.set(Follow::Row(id));
    }

    /// Goes to a row and keeps it in view until the reader scrolls. It ends up
    /// near the top, below a sliver of the row before it.
    pub fn hold_at(
        &self,
        env: &mut Env,
        style: &Style,
        id: jlong,
        position: Option<usize>,
    ) -> Result<()> {
        self.hold(id);
        // Ends a fling, which would carry on past the row.
        self.view.stop_scroll(env)?;
        self.go_to(env, style, position)
    }

    /// Goes back to where someone read, and keeps that in view until they scroll.
    pub fn hold_inside(
        &self,
        env: &mut Env,
        style: &Style,
        (id, above): (jlong, f32),
        position: Option<usize>,
    ) -> Result<()> {
        self.follow.set(Follow::Inside(id, above));
        self.settling.set(true);
        self.go_to(env, style, position)
    }

    /// The row is laid out now, so its height is known.
    fn settle(&self, env: &mut Env, position: Option<usize>, above: f32) -> Result<()> {
        let Some(position) = position else {
            return Ok(());
        };
        let row = self.layout.find_view_by_position(env, position as jint)?;
        if row.is_null() {
            // It came to the list later than the others, and is out of view.
            return self
                .layout
                .scroll_to_position_with_offset(env, position as jint, 0);
        }
        self.settling.set(false);
        let hidden = (row.get_height(env)? as f32 * above).round() as jint;
        self.layout
            .scroll_to_position_with_offset(env, position as jint, -hidden)
    }

    fn go_to(&self, env: &mut Env, style: &Style, position: Option<usize>) -> Result<()> {
        let Some(position) = position else {
            return Ok(());
        };
        // In a list as short as a landscape keyboard leaves, the row comes first.
        let top = style.px(tokens::space(6)).min(self.height.get() / 4);
        self.layout
            .scroll_to_position_with_offset(env, position as jint, top)
    }

    /// The row that the list keeps in view, if it isn't the reader's choice.
    pub fn held(&self) -> Option<jlong> {
        match self.follow.get() {
            Follow::Row(id) => Some(id),
            Follow::End | Follow::Inside(..) | Follow::Reader => None,
        }
    }

    /// The oldest row in view, unless the list is at its end. The end of the last row
    /// counts, not its beginning, because it can be taller than the list.
    pub fn reading(&self, env: &mut Env) -> Result<Option<Place>> {
        const DOWN: jint = 1;
        if !self.view().can_scroll_vertically(env, DOWN)? {
            return Ok(None);
        }
        self.place(env)
    }

    /// The first row in view, wherever the list is. Nothing if it has no rows.
    pub fn place(&self, env: &mut Env) -> Result<Option<Place>> {
        let first = self.layout.find_first_visible_item_position(env)?;
        let Ok(position) = usize::try_from(first) else {
            return Ok(None);
        };
        let row = self.layout.find_view_by_position(env, first)?;
        let above = if row.is_null() {
            0.
        } else {
            let height = row.get_height(env)?.max(1);
            (-row.get_top(env)?).clamp(0, height) as f32 / height as f32
        };
        Ok(Some(Place {
            row: position,
            above,
        }))
    }

    /// The last row whose end is in view, or was. One that is taller than the list counts
    /// only once someone has reached its end.
    pub fn last_ended(&self, env: &mut Env) -> Result<Option<usize>> {
        let last = self.layout.find_last_visible_item_position(env)?;
        let row = self.layout.find_view_by_position(env, last)?;
        if last < 0 || row.is_null() {
            return Ok(None);
        }
        let end = row.get_top(env)? + row.get_height(env)?;
        let ended = end <= self.view().get_height(env)?;
        Ok(usize::try_from(if ended { last } else { last - 1 }).ok())
    }

    /// Has the screen's `later` run soon, once its rows may change.
    pub fn soon(&self, env: &mut Env) -> Result<()> {
        if !self.waiting.replace(true) {
            self.view().post(env, &self.later)?;
        }
        Ok(())
    }

    /// Has the screen's `later` run after this time, and perhaps before for something else.
    pub fn after(&self, env: &mut Env, wait: Duration) -> Result<()> {
        // Never too early, because Android counts whole milliseconds.
        let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX - 1) + 1;
        self.view().post_delayed(env, &self.later, wait).map(drop)
    }

    /// The reader scrolls by touch, by keyboard, or with a screen reader. Going to
    /// a row from here doesn't count as scrolling.
    pub fn scroll_state(&self, env: &mut Env, state: jint) -> Result<()> {
        const SCROLL_STATE_IDLE: jint = 0;
        if state == SCROLL_STATE_IDLE {
            return self.restore_focus(env);
        }
        self.follow.set(Follow::Reader);
        Ok(())
    }

    /// Runs after every movement. Asks for older rows when the top is near.
    pub fn scrolled(&self, env: &mut Env, has_older: bool) -> Result<()> {
        const NEAR: jint = 10;
        // A screen reader can jump to a row, which isn't reported as scrolling. A
        // new height is not the reader's doing, so the end is still wanted then.
        if self.follow.get() == Follow::End
            && self.view().get_height(env)? == self.height.get()
            && self.reading(env)?.is_some()
        {
            self.follow.set(Follow::Reader);
        }
        if has_older && !self.waiting.get() {
            let first = self.layout.find_first_visible_item_position(env)?;
            if (0..NEAR).contains(&first) {
                // The adapter can't change while the list is moving.
                self.soon(env)?;
            }
        }
        Ok(())
    }

    /// What `scrolled` asked for can happen now.
    pub fn ready(&self) {
        self.waiting.set(false);
    }

    /// Runs after each layout. `place` finds the row with an id. Layouts that keep
    /// the list's height leave the scroll position alone.
    pub fn laid_out(
        &self,
        env: &mut Env,
        style: &Style,
        rows: usize,
        place: impl FnOnce(jlong) -> Option<usize>,
    ) -> Result<()> {
        let height = self.view().get_height(env)?;
        let resized = self.height.replace(height) != height;
        match self.follow.get() {
            Follow::End if resized => self.go_to_end(env, rows)?,
            Follow::Row(id) if resized => self.go_to(env, style, place(id))?,
            Follow::Inside(id, above) if resized || self.settling.get() => {
                self.settle(env, place(id), above)?;
            }
            _ => {}
        }
        self.restore_focus(env)
    }

    /// A row is about to leave the screen. Android would move its focus to the
    /// first control on the screen, so the list takes it instead.
    pub fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        if !row.has_focus(env)? {
            return Ok(());
        }
        // The row itself, or a button in it.
        let focused = row.find_focus(env)?;
        let control = if focused.is_null() {
            NO_ID
        } else {
            focused.get_id(env)?
        };
        self.parked.set(Some((id, control)));
        let group: &ViewGroup = self.view.as_ref();
        group.set_descendant_focusability(env, FOCUS_BEFORE_DESCENDANTS)?;
        self.view().request_focus(env)?;
        group.set_descendant_focusability(env, FOCUS_AFTER_DESCENDANTS)
    }

    fn restore_focus(&self, env: &mut Env) -> Result<()> {
        let Some((id, control)) = self.parked.get() else {
            return Ok(());
        };
        if !self.view().is_focused(env)? {
            // Someone went on to another control.
            self.parked.set(None);
            return Ok(());
        }
        let holder = self.view.find_view_holder_for_item_id(env, id)?;
        if holder.is_null() {
            return Ok(());
        }
        self.parked.set(None);
        let row = holder.item_view(env)?;
        if control != NO_ID {
            let control = row.find_view_by_id(env, control)?;
            if !control.is_null() && control.request_focus(env)? {
                return Ok(());
            }
        }
        row.request_focus(env)?;
        Ok(())
    }

    /// A line between rows.
    pub fn divide(&self, env: &mut Env, host: &Host) -> Result<()> {
        let context: &Context = host.activity.as_ref();
        let line = GradientDrawable::new(env)?;
        line.set_color(env, argb(host.style.palette.border))?;
        let thin = host.style.px(1.);
        line.set_size(env, thin, thin)?;
        let lines = DividerItemDecoration::new(env, context, VERTICAL)?;
        lines.set_drawable(env, &line)?;
        self.view.add_item_decoration(env, &lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(ids: &[(jlong, char)]) -> Vec<(jlong, char)> {
        ids.to_vec()
    }

    /// Does to `old` what Android does with the changes, in the same order.
    fn apply(old: &[(jlong, char)], new: &[(jlong, char)]) -> Vec<(jlong, char)> {
        let mut list = old.to_vec();
        for change in changes(old, new) {
            match change {
                Change::Removed(at, count) => drop(list.drain(at..at + count)),
                Change::Inserted(at, count) => {
                    let added = new[at..at + count].iter().copied();
                    list.splice(at..at, added);
                }
                Change::Changed(at, count) => {
                    list[at..at + count].copy_from_slice(&new[at..at + count]);
                }
            }
        }
        list
    }

    #[test]
    fn only_the_rows_that_differ_are_touched() {
        let old = rows(&[(1, 'a'), (2, 'b'), (3, 'c'), (4, 'd')]);
        assert!(changes(&old, &old).is_empty());
        let renamed = rows(&[(1, 'a'), (2, 'x'), (3, 'y'), (4, 'd')]);
        assert_eq!(changes(&old, &renamed), [Change::Changed(1, 2)]);
        let gone = rows(&[(1, 'a'), (3, 'c'), (4, 'd')]);
        assert_eq!(changes(&old, &gone), [Change::Removed(1, 1)]);
        let more = rows(&[(1, 'a'), (2, 'b'), (3, 'c'), (4, 'd'), (5, 'e')]);
        assert_eq!(changes(&old, &more), [Change::Inserted(4, 1)]);
        assert_eq!(
            changes(&old, &[]),
            [Change::Removed(0, 4)],
            "an empty list has nothing at its ends"
        );
    }

    #[test]
    fn the_changes_always_lead_to_the_new_list() {
        let lists = [
            rows(&[]),
            rows(&[(1, 'a')]),
            rows(&[(1, 'z'), (2, 'b'), (3, 'c')]),
            rows(&[(3, 'c'), (2, 'b'), (1, 'a')]),
            rows(&[(1, 'a'), (9, 'n'), (3, 'q')]),
            rows(&[(7, 'g'), (1, 'a'), (2, 'b'), (3, 'c'), (8, 'h')]),
        ];
        for old in &lists {
            for new in &lists {
                assert_eq!(apply(old, new), *new, "{old:?} to {new:?}");
            }
        }
    }
}
