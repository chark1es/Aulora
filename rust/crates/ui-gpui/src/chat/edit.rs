//! Edits a message sent in this session, in a panel above the composer. The
//! panel has its own fields, so the draft and a pending reply stay as they are.
//! Sample rows and live messages never offer it.
use super::*;
#[cfg(test)]
mod tests;

/// An edit in one tab. It is stored with the server and conversation it began
/// in, so it can't reach another one after the tab moves on.
pub(crate) struct Edit {
    /// The row in the conversation's `History`. Those rows never move.
    index: usize,
    /// The whole body the edit started from. Saving over any other is refused.
    before: SharedString,
    /// An inline quote is one line, and has a field of its own.
    quote: Option<Entity<input::TextInput>>,
    text: Entity<input::TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// What an edit needs to continue in another window.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct Unfinished {
    index: usize,
    before: SharedString,
    quote: Option<SharedString>,
    text: SharedString,
}

impl Unfinished {
    /// A reply adds one quoted line above what was written.
    fn new(index: usize, body: &str) -> Self {
        let (quote, text) = match body.split_once('\n') {
            Some((quote, text)) if quote.starts_with("> ") => (Some(quote.to_owned().into()), text),
            _ => (None, body),
        };
        Self {
            index,
            before: body.to_owned().into(),
            quote,
            text: text.to_owned().into(),
        }
    }

    /// The whole message as edited. Clearing the quote removes its line.
    pub(crate) fn body(&self) -> String {
        match &self.quote {
            Some(quote) if !quote.trim().is_empty() => format!("{quote}\n{}", self.text),
            _ => self.text.to_string(),
        }
    }

    pub(crate) fn changed(&self) -> bool {
        self.body() != *self.before
    }
}

impl Edit {
    pub(crate) fn new(tab: Tab, from: Unfinished, cx: &mut Context<Shell>) -> Self {
        let quote = from.quote.map(|text| {
            let field = input::composer(cx, "Edit quote");
            field.update(cx, |f, cx| {
                f.id = view_id(tab, "composer.edit.quote");
                f.placeholder = "Quote".into();
                f.rows = 1;
                f.restore(text, cx);
            });
            field
        });
        let text = input::composer(cx, "Edit message");
        text.update(cx, |f, cx| {
            f.id = view_id(tab, "composer.edit");
            f.restore(from.text, cx);
        });
        // Save follows the text.
        let subscriptions = quote
            .iter()
            .chain([&text])
            .map(|field| cx.observe(field, |_, _, cx| cx.notify()))
            .collect();
        Self {
            index: from.index,
            before: from.before,
            quote,
            text,
            _subscriptions: subscriptions,
        }
    }

    fn unfinished(&self, cx: &App) -> Unfinished {
        let text = |f: &Entity<input::TextInput>| f.read(cx).content.clone();
        Unfinished {
            index: self.index,
            before: self.before.clone(),
            quote: self.quote.as_ref().map(text),
            text: text(&self.text),
        }
    }

    fn fields(&self) -> impl Iterator<Item = &Entity<input::TextInput>> {
        self.quote.iter().chain([&self.text])
    }

    fn body(&self, cx: &App) -> String {
        self.unfinished(cx).body()
    }

    /// As when sending, a quote alone is not a message.
    fn blank(&self, cx: &App) -> bool {
        self.text.read(cx).content.trim().is_empty()
    }

    fn composing(&self, cx: &App) -> bool {
        self.fields().any(|f| f.read(cx).marked_range.is_some())
    }
}

impl Shell {
    /// The Edit button of a row in the tab's `History`, if it was sent here.
    pub(super) fn edit_action(
        &self,
        tab: Tab,
        index: usize,
        shell: WeakEntity<Self>,
        id: SharedString,
    ) -> Option<Control> {
        let key = self.views.editors.get(&tab)?.draft;
        if !self.views.local_history.get(&key)?.can_edit(index) {
            return None;
        }
        let button = strip_control(self.colors(), id, "Edit message", "pen");
        Some(button.on_click(move |_, w, cx| {
            let _ = shell.update(cx, |s, cx| s.start_edit(tab, key, index, w, cx));
        }))
    }

    /// Every edit field this tab holds, also for a conversation it has left.
    pub(crate) fn edit_fields(&self, tab: Tab) -> impl Iterator<Item = &Entity<input::TextInput>> {
        self.views
            .edits
            .iter()
            .filter(move |((owner, _), _)| *owner == tab)
            .flat_map(|(_, edit)| edit.fields())
    }

    /// Everything `edit_fields` covers, to move along with the tab.
    pub(crate) fn unfinished_edits(
        &self,
        tab: Tab,
        cx: &App,
    ) -> Vec<(drafts::DraftKey, Unfinished)> {
        let mut edits: Vec<_> = self
            .views
            .edits
            .iter()
            .filter(|((owner, _), _)| *owner == tab)
            .map(|((_, key), edit)| (*key, edit.unfinished(cx)))
            .collect();
        // A move compares two of these.
        edits.sort_by_key(|((server, route), _)| (*server, route.0));
        edits
    }

    pub(crate) fn start_edit(
        &mut self,
        tab: Tab,
        key: drafts::DraftKey,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.views.editors.get(&tab).is_none_or(|e| e.draft != key) {
            return;
        }
        let history = self.views.local_history.get(&key);
        let Some(history) = history.filter(|history| history.can_edit(index)) else {
            return;
        };
        // One edit at a time. Never drop unsaved text for another row.
        if let Some(open) = self.views.edits.get(&(tab, key))
            && open.body(cx) != *open.before
        {
            let other = open.index != index;
            w.focus(&open.text.focus_handle(cx), cx);
            if other {
                self.announce("Save or cancel your edit first", cx);
            }
            return;
        }
        let from = Unfinished::new(index, &history.messages()[index].body);
        let edit = Edit::new(tab, from, cx);
        w.focus(&edit.text.focus_handle(cx), cx);
        self.views.edits.insert((tab, key), edit);
        cx.notify();
    }

    /// Focus goes to the edited Design row, or to the list of a local
    /// conversation. Enter does nothing on either. In the composer, a held or
    /// second Enter would send the draft.
    fn close_edit(
        &mut self,
        tab: Tab,
        key: drafts::DraftKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.views.edits.remove(&(tab, key)) else {
            return;
        };
        cx.notify();
        // The tab may show another conversation by now.
        if self.views.editors.get(&tab).is_none_or(|e| e.draft != key) {
            return;
        }
        let target = if key.1 == DESIGN {
            let view = &self.views.timelines[&tab];
            let index = self.messages.len() + edit.index;
            view.list.scroll_to_reveal_item(index);
            view.rows.get(index).map(|row| &row.focus)
        } else {
            self.views.previews.get(&tab)
        };
        if let Some(target) = target {
            w.focus(target, cx);
        }
    }

    /// Replaces the message unless it has changed since the edit began. A
    /// refused edit stays open with its text. Without a change there is
    /// nothing to save, so the edit just closes.
    pub(crate) fn save_edit(
        &mut self,
        tab: Tab,
        key: drafts::DraftKey,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.views.edits.get(&(tab, key)) else {
            return;
        };
        if edit.composing(cx) || edit.blank(cx) {
            return;
        }
        let (index, before, body) = (edit.index, edit.before.clone(), edit.body(cx));
        if body == *before {
            return self.close_edit(tab, key, w, cx);
        }
        let saved = if let Some(group) = self.shared_chat.clone() {
            // The group has the latest text, even before this window sees it.
            let saved = group.update(cx, |shared, cx| shared.edit(key, index, &before, body, cx));
            self.pull_chat(&group, cx);
            saved
        } else {
            let history = self.views.local_history.get_mut(&key);
            let saved = history.is_some_and(|h| h.replace_sent(index, &before, body));
            if saved {
                self.sync_lists(key, true, cx);
            }
            saved
        };
        if saved {
            self.close_edit(tab, key, w, cx);
            self.speak("Message edited", cx);
        } else {
            self.announce("Not saved. This message has changed.", cx);
        }
    }

    /// Enter in a field saves and Escape cancels. Enter on a button is that
    /// button's.
    fn edit_key(
        &mut self,
        tab: Tab,
        key: drafts::DraftKey,
        stroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.views.edits.get(&(tab, key)) else {
            return;
        };
        if edit.composing(cx) || stroke.modifiers != Modifiers::default() {
            return;
        }
        let typing = edit.fields().any(|f| f.focus_handle(cx).is_focused(w));
        match stroke.key.as_str() {
            "enter" if typing => self.save_edit(tab, key, w, cx),
            "escape" => self.close_edit(tab, key, w, cx),
            _ => return,
        }
        cx.stop_propagation()
    }

    fn edit_status(&self, tab: Tab, stale: bool) -> Control {
        let colors = self.colors();
        let (status, color) = if stale {
            (
                "This message has changed. Cancel, then edit it again.",
                colors.text,
            )
        } else {
            ("Editing message", colors.text_muted)
        };
        div()
            .id("edit-status")
            .stable(view_id(tab, "edit-status"))
            .role(Role::Status)
            // VoiceOver reads the value, others the label.
            .aria_label(status)
            .aria_value(status)
            .a11y_synthetic_children(|b| b.parent_node().set_live(accesskit::Live::Polite))
            .flex_1()
            .min_w_0()
            .text_size(fs(FontSize::Tiny))
            .text_color(c(color))
            .child(status)
    }

    pub(super) fn edit_panel(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Option<Control> {
        let key = self.views.editors.get(&tab)?.draft;
        let edit = self.views.edits.get(&(tab, key))?;
        let colors = self.colors();
        let current = self.views.local_history[&key].messages().get(edit.index);
        let stale = current.is_none_or(|message| *message.body != *edit.before);
        let focused = edit.fields().any(|f| f.focus_handle(cx).is_focused(w));
        let save = view_id(tab, "Save edit");
        Some(
            channel::composer_frame(colors, "edit-message", focused)
                .stable(view_id(tab, "edit-message"))
                .role(Role::Group)
                .aria_label("Edit message")
                .mb_2()
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    this.edit_key(tab, key, &e.keystroke, w, cx)
                }))
                .when_some(edit.quote.as_ref(), |x, quote| {
                    x.child(
                        div()
                            .text_color(c(colors.rail_text))
                            .child(input::themed(quote, colors, cx)),
                    )
                })
                .child(input::themed(&edit.text, colors, cx))
                .child(
                    row()
                        .gap_1()
                        .child(self.edit_status(tab, stale))
                        .child(
                            button(colors, "Cancel edit", "x")
                                .stable(view_id(tab, "Cancel edit"))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.close_edit(tab, key, w, cx)
                                })),
                        )
                        .child(if stale || edit.blank(cx) {
                            disabled_button(colors, save, "Save edit", "check")
                        } else {
                            button(colors, "Save edit", "check").stable(save).on_click(
                                cx.listener(move |this, _, w, cx| this.save_edit(tab, key, w, cx)),
                            )
                        }),
                ),
        )
    }
}
