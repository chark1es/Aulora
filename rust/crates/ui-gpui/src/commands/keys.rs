use super::*;
use aulora_workspace::commands::Chord;

/// The app should quit, after asking about a call in progress (I-14 Window).
/// The shell can't quit by itself, because other windows have a say.
#[derive(Clone, Copy, Debug)]
pub struct QuitRequested;
impl EventEmitter<QuitRequested> for Shell {}

/// This window should close. The app decides what that means (I-14 Window).
#[derive(Clone, Copy, Debug)]
pub struct CloseRequested;
impl EventEmitter<CloseRequested> for Shell {}

/// The keys as the registry writes them. macOS sets the function modifier for
/// the arrow, page and F keys by itself, and only for them is it ignored.
pub(crate) fn chord(key: &str, m: Modifiers) -> Option<Chord> {
    if m.function && key.chars().count() == 1 {
        return None;
    }
    Some(Chord {
        ctrl: m.control,
        alt: m.alt,
        shift: m.shift,
        cmd: m.platform,
        key: key.to_owned(),
    })
}

/// Whether a command has nothing to do with the tabs, so that it works while nobody sees them.
fn leaves_tabs(id: &str) -> bool {
    id.starts_with("server-")
        || id.starts_with("text-")
        || matches!(
            id,
            "quit"
                | "close-window"
                | "minimize"
                | "zoom-window"
                | "full-screen"
                | "mute"
                | "deafen"
                | "leave-call"
        )
}

impl Shell {
    pub(crate) fn call_key(&mut self, mute: bool, cx: &mut Context<Self>) {
        let mut call = self.call_state(cx);
        let (switch, request): (_, fn(bool) -> CallRequest) = if mute {
            (&mut call.muted, CallRequest::Mute)
        } else {
            (&mut call.deafened, CallRequest::Deafen)
        };
        *switch = !*switch;
        let request = request(*switch);
        if !self.ask_call(request, cx) {
            self.change_call(|now| *now = call, cx);
        }
        let message = match (mute, call.muted, call.deafened) {
            (true, true, _) => "Microphone muted",
            (true, false, _) => "Microphone on",
            (false, _, true) => "Deafened",
            (false, _, false) => "Sound on",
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
    /// Runs a command whose key was pressed. False if it does nothing here, so
    /// that the key goes on to what has focus.
    pub(crate) fn run(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let number = |prefix: &str| -> Option<usize> { id.strip_prefix(prefix)?.parse().ok() };
        if self.stands_in(cx).is_some() && !leaves_tabs(id) {
            return false;
        }
        if let Some(n) = number("tab-") {
            self.select_visible(Some(n - 1), w, cx);
            return !self.detached;
        }
        if let Some(n) = number("feature-") {
            self.visit(FEATURES[n - 1], true, false, false, w, cx);
            return true;
        }
        if let Some(n) = number("server-") {
            let nth = self.profile.read(cx).shown().nth(n - 1);
            let Some((slot, _)) = nth else {
                return false;
            };
            self.switch_server(slot, w, cx);
            return true;
        }
        match id {
            "last-tab" => {
                self.select_visible(None, w, cx);
                return !self.detached;
            }
            "jump" | "new-tab" => self.palette(id == "new-tab", w, cx),
            "search" => {
                self.dismiss(w, cx);
                w.focus(&self.search.focus_handle(cx), cx);
            }
            "find" => self.start_find(w, cx),
            "find-next" | "find-previous" => return self.repeat_find(id == "find-next", w, cx),
            "move-tab" if self.shared_chat.is_some() => self.move_to_window(cx),
            "reopen-tab" => self.reopen_tab(w, cx),
            "next-tab" | "previous-tab" => self.cycle(id == "previous-tab", w, cx),
            "back" | "forward" => self.history(id == "forward", w, cx),
            "next-pane" | "previous-pane" => {
                // F6 goes round. The arrows on macOS stop at the edge (I-14).
                let previous = id == "previous-pane";
                self.adjacent_pane(previous, !self.arrow_pane, w, cx);
                self.record("f6", Point::default(), w, cx)
            }
            "close-tab" if !self.detached => {
                let t = self
                    .focused_tab(w)
                    .unwrap_or(self.workspace.current().active());
                self.command(Command::Close(t), w, cx);
                self.record("ctrl-w", Point::default(), w, cx)
            }
            // Closing always closes the frontmost thing on macOS, but holding
            // the key stops at the empty pane (I-14 Nothing).
            "close-tab" if cfg!(target_os = "macos") => {
                if !self.held {
                    cx.emit(CloseRequested);
                }
            }
            "close-window" => cx.emit(CloseRequested),
            "minimize" => w.minimize_window(),
            "zoom-window" => w.zoom_window(),
            "leave-call" if self.call_state(cx).active => self.end_call(w, cx),
            "other-pane" => self.show_other(self.workspace.focused(), w, cx),
            "split-left" | "split-right" | "pane-left" | "pane-right" if !self.detached => {
                let tab = self
                    .focused_tab(w)
                    .unwrap_or(self.workspace.current().active());
                let left = id.ends_with("left");
                if id.starts_with("split") {
                    self.split_beside(tab, left, w, cx);
                } else {
                    self.move_to_pane(tab, left, w, cx);
                }
            }
            "text-larger" | "text-smaller" | "text-reset" => {
                let larger = (id != "text-reset").then_some(id == "text-larger");
                settings::Settings::step_text(larger, cx);
                self.announce(settings::text_size_name(cx), cx);
            }
            "full-screen" => w.toggle_fullscreen(),
            "settings" | "diagnostics" | "updates" => self.open_feature(id, w, cx),
            "quit" => cx.emit(QuitRequested),
            _ => return false,
        }
        true
    }

    /// A menu item or the tray, which can be chosen at any time. While the
    /// palette is open it takes only what its own keys could do (I-6), and an
    /// open menu closes first (I-4). A question holds everything but Quit,
    /// which brings that question to the front.
    pub fn run_command(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.has_cover() {
            // The question holds everything but Quit here as well.
            if !w.has_active_prompt() || id == "quit" {
                self.run_covered(id, w, cx);
            }
            return;
        }
        // The microphone can't wait for an answer.
        if matches!(id, "mute" | "deafen") {
            if self.call_state(cx).active {
                self.call_key(id == "mute", cx);
            }
            return;
        }
        if w.has_active_prompt() && id != "quit" {
            return;
        }
        if self.covered() && !matches!(id, "jump" | "new-tab" | "search" | "quit" | "full-screen") {
            return;
        }
        if self.menu().is_some() {
            self.dismiss(w, cx);
        }
        self.arrow_pane = false;
        self.held = false;
        self.run(id, w, cx);
    }

    fn open_feature(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        let home = aulora_workspace::Route::home(id).ok();
        if let Some(route) = home.and_then(|route| features::resolve(&route)) {
            self.visit(route, false, false, false, w, cx);
        }
    }

    /// The nth tab in the strip, or the last one of all (I-7).
    fn select_visible(&mut self, n: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        let l = self.workspace.current();
        let count = self.capacity(l, self.pane_width(l.id, w));
        let index = match n {
            None => l.tabs().len() - 1,
            Some(n) if n < count => navigation::tabs::visible_index(l, count, n),
            Some(_) => return,
        };
        self.command(Command::SelectTab(l.tabs()[index]), w, cx)
    }

    fn global(&mut self, key: &str, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let plain = m == Modifiers::default();
        let command =
            chord(key, m).and_then(|it| settings::Settings::get(cx).keymap().command(&it));
        // Outside a call these keys are not bound (I-15).
        let in_call = self.call_state(cx).active;
        let command = command.filter(|id| in_call || !matches!(*id, "mute" | "deafen"));
        self.arrow_pane = matches!(key, "left" | "right");
        match command {
            Some(id @ ("mute" | "deafen")) => {
                self.call_key(id == "mute", cx);
                return true;
            }
            Some(id @ ("jump" | "new-tab" | "search")) => return self.run(id, w, cx),
            _ => {}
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
        if let Some(id) = command {
            return self.run(id, w, cx);
        }
        if self.context_key(key, m, w, cx) {
            return true;
        }
        match key {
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
    pub(crate) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        self.held = e.is_held;
        // Before anything else that Escape closes.
        if key == "escape" && transfer::cancel(w, cx) {
            return cx.stop_propagation();
        }
        if self.has_cover() {
            return self.cover_key(key, m, w, cx);
        }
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
