//! A column that scrolls, for fields with buttons and rows below them. None of it is recycled, so
//! that nothing takes a field away from under the keyboard.

use std::cell::Cell;

use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::*;
use crate::host::Host;

/// The screen hears of touches on it with [`Screen::touched`], of scrolling with
/// [`Screen::page_scrolled`], and of each layout with [`Screen::laid_out`].
///
/// [`Screen::touched`]: crate::Screen::touched
/// [`Screen::page_scrolled`]: crate::Screen::page_scrolled
/// [`Screen::laid_out`]: crate::Screen::laid_out
pub struct Page {
    view: Global<View<'static>>,
    layout: Global<LayoutListener<'static>>,
    later: Global<Later<'static>>,
    waiting: Cell<bool>,
}

impl Page {
    /// Adds it to `root`, with all that is on it in `column`.
    pub fn new(
        env: &mut Env,
        host: &Host,
        screen: jint,
        root: &LinearLayout,
        column: &LinearLayout,
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let scroll: ScrollView = PageScroll::new(env, host.id, screen, context)?.into();
        add(env, root, &scroll, MATCH_PARENT, 0, 1.)?;
        let size = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = column.as_ref();
        group.add_view(env, child, &size)?;
        let view: &View = scroll.as_ref();
        let layout = LayoutListener::new(env, host.id, screen)?;
        view.get_view_tree_observer(env)?
            .add_on_global_layout_listener(env, &layout)?;
        let later = Later::new(env, host.id, screen)?;
        Ok(Self {
            view: env.new_global_ref(view)?,
            layout: env.new_global_ref(&layout)?,
            later: env.new_global_ref(&later)?,
            waiting: Cell::new(false),
        })
    }

    pub fn view(&self) -> &View<'static> {
        &self.view
    }

    /// Has the screen's `later` run after everything that waits already, and only once.
    pub fn soon(&self, env: &mut Env) -> Result<()> {
        if !self.waiting.replace(true) {
            self.view.post(env, &self.later)?;
        }
        Ok(())
    }

    /// `later` runs now, so the next `soon` is for another one.
    pub fn ready(&self) {
        self.waiting.set(false);
    }

    pub fn close(&self, env: &mut Env) -> Result<()> {
        self.view.remove_callbacks(env, &self.later)?;
        self.view
            .get_view_tree_observer(env)?
            .remove_on_global_layout_listener(env, &self.layout)
    }
}
