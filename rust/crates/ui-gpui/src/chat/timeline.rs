use super::*;

pub(crate) struct Timeline {
    pub list: ListState,
    pub(super) tail_focused: bool,
    pub rows: Vec<Row>,
    pub(super) shell: WeakEntity<Shell>,
    pub tick: FocusHandle,
    pub tick_id: SharedString,
    /// The jump control's focus, so focus can move on when it disappears.
    pub(super) latest: FocusHandle,
    /// A landing waiting for the layout that measures its rows.
    pub(super) landing: std::cell::Cell<Option<Landing>>,
    /// Focus handles of rows removed since the last frame, kept until it
    /// checks whether one of them had focus.
    pub(super) retired: Vec<FocusHandle>,
}

/// A request to put a row just below the top of the view. Heights change
/// when the width does, so it is applied again after the next layout.
#[derive(Clone, Copy)]
pub(super) struct Landing {
    pub(super) index: usize,
    /// The scroll position the request set. Any other means the reader or
    /// following has moved the view since.
    pub(super) top: ListOffset,
    pub(super) laid_out: bool,
}

pub(crate) struct Row {
    pub focus: FocusHandle,
    pub label: SharedString,
    pub timestamp: SharedString,
    pub base: SharedString,
    ids: HashMap<&'static str, SharedString>,
}

impl Row {
    fn new(tab: Tab, msg: &Message, cx: &App) -> Self {
        let prefix = if tab == DESIGN {
            String::new()
        } else {
            format!("view.{}.", tab.0)
        };
        let base = format!("{prefix}row.{}", msg.id);
        let mut ids = HashMap::with_capacity(if msg.attachment || msg.reactions {
            9
        } else {
            3
        });
        for name in ["React", "Reply", "More actions"] {
            ids.insert(name, format!("{base}.{name}").into());
        }
        if msg.attachment || msg.reactions {
            for name in ["heart", "flame", "eyes", "Add reaction", "guide", "replies"] {
                ids.insert(name, format!("{base}.{name}").into());
            }
        }
        let timestamp = if (996..=1000).contains(&msg.id) {
            &msg.time[..5]
        } else {
            &msg.time[msg.time.len().saturating_sub(5)..]
        };
        Self {
            focus: cx.focus_handle().tab_stop(true),
            label: format!("{}, {}. {}", PEOPLE[msg.author].1, msg.time, msg.body).into(),
            timestamp: timestamp.into(),
            base: base.into(),
            ids,
        }
    }

    pub(super) fn id(&self, name: &str) -> SharedString {
        self.ids[name].clone()
    }
}

impl Timeline {
    pub(crate) fn new(tab: Tab, messages: &[Message], cx: &Context<Shell>) -> Self {
        let rows: Vec<_> = messages.iter().map(|m| Row::new(tab, m, cx)).collect();
        let list = ListState::new(0, ListAlignment::Bottom, px(120.));
        list.splice_focusable(0..0, rows.iter().map(|r| Some(r.focus.clone())));
        Self {
            list,
            tail_focused: false,
            rows,
            shell: cx.weak_entity(),
            tick: cx.focus_handle().tab_stop(true),
            tick_id: view_id(tab, "tick"),
            latest: cx.focus_handle().tab_stop(true),
            landing: Default::default(),
            retired: Vec::new(),
        }
    }
    pub(super) fn insert(&mut self, tab: Tab, index: usize, msg: &Message, cx: &App) {
        let row = Row::new(tab, msg, cx);
        self.list
            .splice_focusable(index..index, [Some(row.focus.clone())]);
        self.rows.insert(index, row);
    }
}

impl Shell {
    /// Keys on a focused message, following the list and feed convention:
    /// Up and Down move by one message, Home and End go to the first and
    /// last loaded message, and Page Up and Page Down scroll by a viewport
    /// and focus the first message that starts in view. The composer's
    /// caret keys are unaffected. Returns whether the key was handled.
    pub(crate) fn row_key(
        &mut self,
        tab: Tab,
        index: usize,
        key: &str,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let view = &self.views.timelines[&tab];
        let Some(last) = view.rows.len().checked_sub(1) else {
            return false;
        };
        let list = &view.list;
        let target = match key {
            "up" => index.checked_sub(1),
            "down" => (index < last).then_some(index + 1),
            "home" => Some(0),
            "end" => Some(last),
            "pageup" | "pagedown" => Some(view.page(key == "pagedown")),
            _ => None,
        };
        let Some(target) = target else {
            return false;
        };
        match key {
            "home" => list.scroll_to(ListOffset::default()),
            "end" => list.scroll_to_end(),
            "up" | "down" => list.scroll_to_reveal_item(target),
            _ => {}
        }
        w.focus(&view.rows[target].focus, cx);
        w.refresh();
        true
    }
}

impl Timeline {
    /// Scrolls by one viewport and returns the first row that starts in
    /// view. This also works from GPUI's end-of-list anchor.
    fn page(&self, down: bool) -> usize {
        let list = &self.list;
        let height = list.viewport_bounds().size.height;
        let offset = list.scroll_px_offset_for_scrollbar().y;
        let max = list.max_offset_for_scrollbar().y;
        let moved = if down {
            offset - height
        } else {
            offset + height
        };
        list.set_offset_from_scrollbar(point(px(0.), moved.clamp(-max, px(0.))));
        let top = list.logical_scroll_top();
        let first = top.item_ix + usize::from(top.offset_in_item > px(0.));
        first.min(self.rows.len() - 1)
    }
}
