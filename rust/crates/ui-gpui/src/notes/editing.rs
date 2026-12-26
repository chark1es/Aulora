use super::*;

impl Shell {
    pub(super) fn toggle_note(&mut self, entry: EntryId, cx: &mut Context<Self>) {
        let server = self.server;
        self.notes.update(cx, |notes, cx| {
            if notes[server].toggle(entry) {
                cx.notify()
            }
        });
        cx.notify()
    }

    pub(super) fn add_note(
        &mut self,
        tab: Tab,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = &self.views.notes[&tab];
        let field = view.add_field(section).clone();
        if field.read(cx).marked_range.is_some() {
            return;
        }
        let text = field.read(cx).content.clone();
        let server = self.server;
        let added = self.notes.update(cx, |notes, cx| {
            let added = notes[server].add(section, &text).is_some();
            if added {
                cx.notify()
            }
            added
        });
        if !added {
            return;
        }
        // The new entry pushes this field down, so bring it back into view.
        view.focused.take();
        field.update(cx, |f, cx| f.reset(w, cx));
        w.focus(&field.focus_handle(cx), cx);
        self.speak(words(section).added, cx);
    }

    pub(super) fn edit_note(
        &mut self,
        tab: Tab,
        entry: EntryId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notes = &self.notes.read(cx)[self.server];
        let (Some(section), Some(old)) = (notes.section(entry), notes.get(entry)) else {
            return;
        };
        let text = SharedString::from(old.text().to_owned());
        let view = self.views.notes.get_mut(&tab).unwrap();
        view.editing = Some(Edit {
            entry,
            before: text.clone(),
            seen: text.clone(),
        });
        view.field.update(cx, |f, cx| {
            f.placeholder = words(section).edit.into();
            f.reset(w, cx);
            f.restore(text, cx);
        });
        w.focus(&view.field.focus_handle(cx), cx);
        cx.notify()
    }

    /// Copies a committed change from the edit field to the note. While the
    /// field is blank the note keeps the text from before the edit.
    pub(super) fn sync_note(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let Some(view) = self.views.notes.get_mut(&tab) else {
            return;
        };
        let field = view.field.read(cx);
        if field.marked_range.is_some() {
            return;
        }
        let content = field.content.clone();
        let Some(edit) = view.editing.as_mut().filter(|edit| edit.seen != content) else {
            return;
        };
        edit.seen = content.clone();
        let text = if content.trim().is_empty() {
            edit.before.clone()
        } else {
            content
        };
        let entry = edit.entry;
        self.write_note(entry, &text, cx)
    }

    fn write_note(&self, entry: EntryId, text: &str, cx: &mut Context<Self>) {
        let server = self.server;
        self.notes.update(cx, |notes, cx| {
            if notes[server].edit(entry, text) {
                cx.notify()
            }
        });
        cx.notify()
    }

    fn focus_note(&self, tab: Tab, entry: EntryId, w: &mut Window, cx: &mut Context<Self>) {
        let handles = self.views.notes[&tab].handles(entry, cx);
        w.focus(&handles.text, cx);
        cx.notify()
    }

    /// Enter saves and Escape puts the old text back. Both return to the entry.
    /// Enter on a blank field removes it.
    pub(super) fn note_key(
        &mut self,
        tab: Tab,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = &self.views.notes[&tab].field;
        if field.read(cx).marked_range.is_some() || e.keystroke.modifiers != Modifiers::default() {
            return;
        }
        let save = match e.keystroke.key.as_str() {
            // Enter on Remove is that button's.
            "enter" if field.focus_handle(cx).is_focused(w) => true,
            "escape" => false,
            _ => return,
        };
        self.sync_note(tab, cx);
        let view = self.views.notes.get_mut(&tab).unwrap();
        let Some(edit) = view.editing.take() else {
            return;
        };
        let typed = edit.seen.trim();
        if save && typed.is_empty() {
            self.remove_note(tab, edit.entry, w, cx);
        } else {
            // Leave a later change from another window alone.
            let notes = &self.notes.read(cx)[self.server];
            if !save && notes.get(edit.entry).is_some_and(|x| x.text() == typed) {
                self.write_note(edit.entry, &edit.before, cx);
            }
            self.focus_note(tab, edit.entry, w, cx);
        }
        cx.stop_propagation()
    }

    pub(super) fn remove_note(
        &mut self,
        tab: Tab,
        entry: EntryId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let server = self.server;
        let notes = &self.notes.read(cx)[server];
        let section = notes.section(entry);
        let next = notes.neighbor(entry);
        self.notes.update(cx, |notes, cx| {
            if notes[server].remove(entry) {
                cx.notify()
            }
        });
        self.views.notes.get_mut(&tab).unwrap().editing = None;
        if let Some(next) = next {
            self.focus_note(tab, next, w, cx);
        } else if let Some(section) = section {
            let field = self.views.notes[&tab].add_field(section);
            w.focus(&field.focus_handle(cx), cx);
        }
        self.speak("Entry removed", cx)
    }

    /// Scrolls with the keyboard from anywhere but a text field.
    pub(super) fn scroll_note(
        &mut self,
        tab: Tab,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = &self.views.notes[&tab];
        if e.keystroke.modifiers != Modifiers::default()
            || view
                .fields()
                .into_iter()
                .any(|field| field.focus_handle(cx).is_focused(w))
        {
            return;
        }
        let end = -view.scroll.max_offset().y;
        let page = view.scroll.bounds().size.height;
        let mut offset = view.scroll.offset();
        offset.y = match e.keystroke.key.as_str() {
            "up" => offset.y + s(10),
            "down" => offset.y - s(10),
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => end,
            _ => return,
        }
        .clamp(end, px(0.));
        view.scroll.set_offset(offset);
        cx.notify();
        cx.stop_propagation()
    }
}
