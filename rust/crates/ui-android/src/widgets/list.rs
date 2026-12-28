//! A RecyclerView whose rows Rust fills. It decides what stays in view when the
//! list changes size, and gives keyboard focus back to a row that was recycled.
//! Rows are named by stable ids, so older rows can go in above without moving
//! what is on screen.

use std::cell::Cell;

use aulora_tokens as tokens;
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::*;
use crate::{diagnostics, host::Host};

const FOCUS_BEFORE_DESCENDANTS: jint = 0x2_0000;
const FOCUS_AFTER_DESCENDANTS: jint = 0x4_0000;

/// What stays in view when the keyboard, or anything else, resizes the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follow {
    /// The last row.
    End,
    /// The row with this id, near the top.
    Row(jlong),
    /// Whatever the reader scrolled to.
    Reader,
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
    parked: Cell<Option<jlong>>,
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
        })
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

    /// Goes to the last row, and stays there as the list changes size.
    pub fn follow_end(&self, env: &mut Env, rows: usize) -> Result<()> {
        self.follow.set(Follow::End);
        self.go_to_end(env, rows)
    }

    fn go_to_end(&self, env: &mut Env, rows: usize) -> Result<()> {
        let last = rows.saturating_sub(1) as jint;
        self.layout.scroll_to_position_with_offset(env, last, 0)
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
            Follow::End | Follow::Reader => None,
        }
    }

    /// The oldest row in view, unless the list is at its end.
    pub fn reading(&self, env: &mut Env, rows: usize) -> Result<Option<usize>> {
        let last = self.layout.find_last_visible_item_position(env)?;
        if last < 0 || last as usize + 1 >= rows {
            return Ok(None);
        }
        let first = self.layout.find_first_visible_item_position(env)?;
        Ok(usize::try_from(first).ok())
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
    pub fn scrolled(&self, env: &mut Env, rows: usize, has_older: bool) -> Result<()> {
        const NEAR: jint = 10;
        // A screen reader can jump to a row, which isn't reported as scrolling. A
        // new height is not the reader's doing, so the end is still wanted then.
        if self.follow.get() == Follow::End
            && self.view().get_height(env)? == self.height.get()
            && self.reading(env, rows)?.is_some()
        {
            self.follow.set(Follow::Reader);
        }
        if has_older && !self.waiting.get() {
            let first = self.layout.find_first_visible_item_position(env)?;
            if (0..NEAR).contains(&first) {
                // The adapter can't change while the list is moving.
                self.waiting.set(true);
                self.view().post(env, &self.later)?;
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
        if self.height.replace(height) != height {
            match self.follow.get() {
                Follow::End => self.go_to_end(env, rows)?,
                Follow::Row(id) => self.go_to(env, style, place(id))?,
                Follow::Reader => {}
            }
        }
        self.restore_focus(env)
    }

    /// A row is about to leave the screen. Android would move its focus to the
    /// first control on the screen, so the list takes it instead.
    pub fn row_leaves(&self, env: &mut Env, id: jlong, row: &View) -> Result<()> {
        if !row.has_focus(env)? {
            return Ok(());
        }
        self.parked.set(Some(id));
        let group: &ViewGroup = self.view.as_ref();
        group.set_descendant_focusability(env, FOCUS_BEFORE_DESCENDANTS)?;
        self.view().request_focus(env)?;
        group.set_descendant_focusability(env, FOCUS_AFTER_DESCENDANTS)
    }

    fn restore_focus(&self, env: &mut Env) -> Result<()> {
        let Some(id) = self.parked.get() else {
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
