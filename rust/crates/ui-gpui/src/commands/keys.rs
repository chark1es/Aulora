use super::*;
impl Shell {
    pub(crate) fn call_key(&mut self, mute: bool, cx: &mut Context<Self>) {
        let message = if mute {
            self.muted = !self.muted;
            if self.muted {
                "Microphone muted"
            } else {
                "Microphone on"
            }
        } else {
            self.deafened = !self.deafened;
            if self.deafened {
                "Deafened"
            } else {
                "Sound on"
            }
        };
        self.announce(message, cx)
    }
    /// For changes already visible on screen, announce without a second visual cue.
    pub(crate) fn speak(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.announce(message, cx);
        self.feedback.toast = None;
    }
    pub(crate) fn announce(&mut self, message: &'static str, cx: &mut Context<Self>) {
        let feedback = &mut self.feedback;
        feedback.generation += 1;
        let generation = feedback.generation;
        feedback.repeating = feedback.announcement == message;
        feedback.announcement = message;
        feedback.toast = Some(message);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            let _ = this.update(cx, |this, cx| {
                let feedback = &mut this.feedback;
                if feedback.generation == generation {
                    feedback.announcement = "";
                    feedback.repeating = false;
                    feedback.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn digit(&mut self, n: usize, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let mac = cfg!(target_os = "macos");
        if exact(m, !mac, mac, false, mac) && n < 7 {
            self.visit(FEATURES[n], true, false, false, w, cx)
        } else if exact(m, true, false, !mac, mac) && n < 4 {
            self.switch_server(n, w, cx)
        } else if exact(m, false, !mac, false, mac) && !self.detached {
            let l = self.workspace.current();
            let count = self.capacity(l, self.pane_width(l.id, w));
            let index = if n == 8 {
                l.tabs().len() - 1
            } else if n < count {
                navigation::tabs::visible_index(l, count, n)
            } else {
                return true;
            };
            self.command(Command::SelectTab(l.tabs()[index]), w, cx)
        } else {
            return false;
        }
        true
    }
    fn global(&mut self, key: &str, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let plain = m == Modifiers::default();
        if self.call && modified(m, true) && matches!(key, "m" | "d") {
            self.call_key(key == "m", cx);
            return true;
        }
        if (key == "k" && modified(m, m.shift)) || (key == "t" && modified(m, false)) {
            self.palette(key == "t", w, cx);
            return true;
        }
        if (key == "f" && modified(m, true)) || (cfg!(windows) && key == "e" && modified(m, false))
        {
            self.dismiss(w, cx);
            w.focus(&self.search.focus_handle(cx), cx);
            return true;
        }
        if self.popup.is_some()
            && self.menu().is_none()
            && !m.control
            && !m.platform
            && !m.alt
            && (key.len() == 1 || key == "space")
        {
            return false;
        }
        if self.popup.is_some() && self.popup_key(key, m, w, cx) {
            return true;
        }
        if self.popup.is_none() && self.lookup_key(key, m, w, cx) {
            return true;
        }
        if plain
            && matches!(key, "up" | "down")
            && let Some(menu) = self.focused_opener(w)
        {
            self.open_menu(menu, Some(key == "up"), w, cx);
            return true;
        }
        if let Ok(n @ 1..=9) = key.parse() {
            return self.digit(n - 1, m, w, cx);
        }
        self.workspace_key(key, m, w, cx)
    }
    fn adjacent_pane(
        &mut self,
        previous: bool,
        wrap: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .columns(self.width(w))
            .adjacent(self.workspace.focused(), previous, wrap);
        self.command(Command::Focus(pane), w, cx)
    }
    fn workspace_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mac = cfg!(target_os = "macos");
        let plain = m == Modifiers::default();
        match key {
            "n" if modified(m, true) && self.shared_chat.is_some() => self.move_to_window(cx),
            "t" if modified(m, true) => self.reopen_tab(w, cx),
            "tab" if exact(m, true, false, m.shift, false) => self.cycle(m.shift, w, cx),
            "pageup" | "pagedown" if !mac && modified(m, false) => {
                self.cycle(key == "pageup", w, cx)
            }
            "[" | "]" if mac && modified(m, true) => self.cycle(key == "[", w, cx),
            "[" | "]" if mac && modified(m, false) => self.history(key == "]", w, cx),
            "left" | "right" if !mac && exact(m, false, true, false, false) => {
                self.history(key == "right", w, cx)
            }
            "left" | "right" if mac && exact(m, false, true, false, true) => {
                self.adjacent_pane(key == "left", false, w, cx)
            }
            "f6" if plain
                || m == Modifiers::shift()
                || mac && m.function && !m.control && !m.alt && !m.platform =>
            {
                self.adjacent_pane(m.shift, true, w, cx);
                self.record("f6", Point::default(), w, cx)
            }
            "w" if modified(m, false) && !self.detached => {
                let t = self
                    .focused_tab(w)
                    .unwrap_or(self.workspace.current().active());
                self.command(Command::Close(t), w, cx);
                self.record("ctrl-w", Point::default(), w, cx)
            }
            "\\" if modified(m, false) => self.show_other(self.workspace.focused(), w, cx),
            "tab" if m == Modifiers::shift() => {
                w.focus_prev(cx);
                self.record("shift-tab", Point::default(), w, cx);
            }
            "tab" if plain => {
                w.focus_next(cx);
                self.record("tab", Point::default(), w, cx);
            }
            _ => return false,
        }
        true
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let active = self.workspace.current().active();
        if (cfg!(windows) && m.control && m.alt)
            || [self.editor(active), &self.query, &self.search]
                .into_iter()
                .chain(self.views.filters.get(&active))
                .chain(self.edit_fields(active))
                .chain(
                    self.views
                        .boards
                        .get(&active)
                        .into_iter()
                        .flat_map(board::View::fields),
                )
                .chain(
                    self.views
                        .notes
                        .get(&active)
                        .into_iter()
                        .flat_map(notes::View::fields),
                )
                .chain(
                    self.views
                        .schedules
                        .get(&active)
                        .into_iter()
                        .flat_map(schedule::View::fields),
                )
                .chain(self.views.finds.get(&active).map(|find| &find.field))
                .any(|f| f.focus_handle(cx).is_focused(w) && f.read(cx).marked_range.is_some())
        {
            return;
        }
        if self.global(key, m, w, cx) {
            cx.stop_propagation();
            return;
        }
        if m != Modifiers::default() {
            return;
        }
        match key {
            "escape" if self.directory_overlay.take().is_some() => {
                w.focus(&self.views.toggles[&self.workspace.current().active()], cx);
                cx.notify()
            }
            "escape" if self.escape_marks_read(w, cx) => {}
            "up" | "down" | "pageup" | "pagedown" if self.scroll_document(key, w, cx) => {}
            _ if self.split_key(key, w, cx) => {}
            _ if self.diagnostic(key, w, cx) => {}
            _ => return,
        }
        cx.stop_propagation()
    }
}
