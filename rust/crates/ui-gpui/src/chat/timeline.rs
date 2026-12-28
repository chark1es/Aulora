use super::*;
mod paging;
pub(super) use paging::Paging;

pub(crate) struct Timeline {
    pub server: usize,
    pub(super) thread: Option<usize>,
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
    /// A Page Up waiting for a layout to measure the rows above the view.
    pub(super) paging: std::cell::Cell<Option<Paging>>,
    /// Whether a layout has drawn rows of this view since the current
    /// frame began, or since a Page Up estimate.
    pub(super) drawn: std::cell::Cell<bool>,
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
    /// "More actions" in live Design, where it opens the message menu.
    pub more: Opener,
    pub label: SharedString,
    pub timestamp: SharedString,
    pub base: SharedString,
}

impl Row {
    fn new(tab: Tab, msg: &Message, cx: &App) -> Self {
        let prefix = if tab == DESIGN {
            String::new()
        } else {
            format!("view.{}.", tab.0)
        };
        let base = format!("{prefix}row.{}", msg.id);
        let timestamp = if (996..=1000).contains(&msg.id) {
            &msg.time[..5]
        } else {
            &msg.time[msg.time.len().saturating_sub(5)..]
        };
        Self {
            focus: cx.focus_handle().tab_stop(true),
            more: Opener::new(cx),
            label: Self::label(msg),
            timestamp: timestamp.into(),
            base: base.into(),
        }
    }

    fn label(msg: &Message) -> SharedString {
        format!("{}, {}. {}", PEOPLE[msg.author].1, msg.time, msg.body).into()
    }

    /// Made when drawn, since only the rows in view need them.
    pub(super) fn id(&self, name: &str) -> SharedString {
        format!("{}.{name}", self.base).into()
    }
}

impl Timeline {
    pub(crate) fn new(
        tab: Tab,
        server: usize,
        messages: &[Message],
        tail: &[Message],
        cx: &Context<Shell>,
    ) -> Self {
        let rows: Vec<_> = messages
            .iter()
            .chain(tail)
            .map(|m| Row::new(tab, m, cx))
            .collect();
        let list = ListState::new(0, px(120.));
        let keys = messages.iter().chain(tail).map(Message::key);
        list.splice_rows(
            0..0,
            keys.zip(rows.iter().map(|row| Some(row.focus.clone()))),
        );
        Self {
            server,
            thread: None,
            list,
            tail_focused: false,
            rows,
            shell: cx.weak_entity(),
            tick: cx.focus_handle().tab_stop(true),
            tick_id: view_id(tab, "tick"),
            latest: cx.focus_handle().tab_stop(true),
            landing: Default::default(),
            retired: Vec::new(),
            paging: Default::default(),
            drawn: Default::default(),
        }
    }
    pub(super) fn insert(&mut self, tab: Tab, index: usize, msg: &Message, cx: &App) {
        let row = Row::new(tab, msg, cx);
        self.list
            .splice_rows(index..index, [(msg.key(), Some(row.focus.clone()))]);
        self.rows.insert(index, row);
    }
    /// Follow an edited message. Its row keeps its focus and place.
    pub(super) fn update(&mut self, index: usize, msg: &Message) {
        self.rows[index].label = Row::label(msg);
        self.list.revise(index);
    }
}

/// The first of `count` places that fits, looking outwards from `near`. Rows
/// rarely move far, so this doesn't depend on the length of the conversation.
pub(super) fn nearest(count: usize, near: usize, fits: impl Fn(usize) -> bool) -> Option<usize> {
    let near = near.min(count.checked_sub(1)?);
    (0..count).find_map(|away| {
        let after = Some(near + away).filter(|i| *i < count);
        let mut both = [near.checked_sub(away), after].into_iter().flatten();
        both.find(|i| fits(*i))
    })
}

impl Shell {
    /// Keys on a focused message, following the list and feed convention:
    /// Up and Down move by one message, Home and End go to the first and
    /// last loaded message, and Page Up and Page Down scroll by a viewport
    /// and focus the first message that starts in view. Keys with a
    /// modifier pass on, so Ctrl+Page Up still switches tabs. The composer's
    /// caret keys are unaffected. `near` is where the row was when it was
    /// drawn. Returns whether the key was handled.
    pub(crate) fn row_key(
        &mut self,
        tab: Tab,
        row: &FocusHandle,
        near: usize,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        // macOS reports the arrow and page keys with the function modifier.
        if (Modifiers {
            function: false,
            ..key.modifiers
        }) != Modifiers::default()
        {
            return false;
        }
        let view = &self.views.timelines[&tab];
        // A snapshot can drop or shift rows after this one rendered.
        let index = nearest(view.rows.len(), near, |i| &view.rows[i].focus == row);
        let Some(index) = index else {
            return false;
        };
        let last = view.rows.len() - 1;
        let list = &view.list;
        let target = match key.key.as_str() {
            "up" => index.checked_sub(1),
            "down" => (index < last).then_some(index + 1),
            "home" => Some(0),
            "end" => Some(last),
            "pageup" | "pagedown" => Some(view.page(key.key == "pagedown", index)),
            _ => None,
        };
        // Up and Down on "More actions" open its menu (I-4).
        if matches!(key.key.as_str(), "up" | "down") && view.rows[index].more.focus.is_focused(w) {
            return false;
        }
        let Some((target, row)) = target.and_then(|t| Some((t, view.rows.get(t)?))) else {
            return false;
        };
        match key.key.as_str() {
            "home" => list.scroll_to(ListOffset::default()),
            "end" => list.scroll_to_end(),
            "up" | "down" => list.scroll_to_reveal_item(target),
            _ => {}
        }
        w.focus(&row.focus, cx);
        w.refresh();
        true
    }
}
