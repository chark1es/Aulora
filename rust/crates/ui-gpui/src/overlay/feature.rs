//! A menu that a feature opens for one of its rows. It reads, looks and closes like the shell's
//! own (I-4).
use super::{
    render::{item_ring, menu_rule, popover_shadow},
    *,
};
use gpui::{DismissEvent, EventEmitter};

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// One line of a [`ContextMenu`].
#[derive(Clone)]
pub struct MenuEntry {
    label: SharedString,
    apart: bool,
    run: Run,
}

impl MenuEntry {
    /// `run` is called once the menu is gone and the keyboard is back where it was.
    pub fn new(
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            apart: false,
            run: Rc::new(run),
        }
    }

    /// With a line above it, because something of another kind begins here.
    #[must_use]
    pub fn apart(mut self) -> Self {
        self.apart = true;
        self
    }
}

/// Whether this key asks for the menu of what has the keyboard.
pub fn asks_for_menu(event: &KeyDownEvent) -> bool {
    let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
    key == "menu" && m == Modifiers::default() || key == "f10" && m == Modifiers::shift()
}

/// Draw it as the last child of what it belongs to, and drop it when it says [`DismissEvent`].
pub struct ContextMenu {
    host: features::Host,
    name: SharedString,
    entries: Vec<(MenuEntry, FocusHandle)>,
    focus: FocusHandle,
    /// What had the keyboard before.
    origin: Option<FocusHandle>,
    at: Option<Point<Pixels>>,
    prefix: String,
    last: Instant,
    _leaves: Subscription,
}

impl EventEmitter<DismissEvent> for ContextMenu {}

impl ContextMenu {
    /// `at` is where someone clicked. Without it, the menu is below what comes before it, which
    /// has to be in a block of its own. Give it at least one entry. It has the keyboard at once.
    pub fn open(
        host: &features::Host,
        name: impl Into<SharedString>,
        entries: Vec<MenuEntry>,
        at: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let origin = w.focused(cx);
        let entries: Vec<_> = entries
            .into_iter()
            .map(|entry| (entry, cx.focus_handle()))
            .collect();
        if let Some((_, first)) = entries.first() {
            w.focus(first, cx);
        }
        let focus = cx.focus_handle();
        cx.new(|cx| Self {
            _leaves: cx.on_focus_out(&focus, w, |_, _, _, cx| cx.emit(DismissEvent)),
            host: host.clone(),
            name: name.into(),
            entries,
            focus,
            origin,
            at,
            prefix: String::new(),
            last: Instant::now(),
        })
    }

    /// A click elsewhere takes the keyboard right after this.
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(origin) = self.origin.take() {
            w.focus(&origin, cx);
        }
        cx.emit(DismissEvent);
    }

    fn choose(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((entry, _)) = self.entries.get(at) else {
            return;
        };
        let run = entry.run.clone();
        self.close(w, cx);
        run(w, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let m = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let key = event.keystroke.key.as_str();
        // What isn't for the menu goes on to the shell, from where the keyboard was.
        if m != Modifiers::default() || matches!(key, "tab" | "f6") {
            return self.close(w, cx);
        }
        cx.stop_propagation();
        let count = self.entries.len().max(1);
        let here = self.entries.iter().position(|(_, one)| one.is_focused(w));
        let here = here.unwrap_or(0);
        let next = match key {
            "escape" => return self.close(w, cx),
            "down" => (here + 1) % count,
            "up" => (here + count - 1) % count,
            "home" => 0,
            "end" => count - 1,
            _ if key.chars().count() == 1 => match self.named(key, here) {
                Some(next) => next,
                None => return,
            },
            // The entry itself takes Enter and the space bar.
            _ => return,
        };
        if let Some((_, one)) = self.entries.get(next) {
            w.focus(one, cx);
        }
        cx.notify();
    }

    /// The next entry that begins with what someone types.
    fn named(&mut self, key: &str, here: usize) -> Option<usize> {
        if self.last.elapsed() > Duration::from_millis(500) || self.prefix == key {
            self.prefix.clear();
        }
        // More letters can still mean the same entry.
        let first = usize::from(self.prefix.is_empty());
        self.prefix.push_str(key);
        self.last = Instant::now();
        let count = self.entries.len();
        let mut all = (first..first + count).map(|step| (here + step) % count);
        all.find(|at| {
            let label = self.entries[*at].0.label.to_lowercase();
            label.starts_with(&self.prefix)
        })
    }
}

impl Render for ContextMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = self.host.control_id("menu");
        let mut lines = vec![];
        for (at, (entry, focus)) in self.entries.iter().enumerate() {
            if entry.apart {
                lines.push(menu_rule(colors, at).into_any_element());
            }
            let own = SharedString::from(format!("{id}.{at}"));
            lines.push(
                row()
                    .id(own.clone())
                    .stable(own)
                    .role(Role::MenuItem)
                    .aria_label(entry.label.clone())
                    .track_focus(focus)
                    .focus_visible(|x| item_ring(colors, x))
                    .flex_none()
                    .cursor_pointer()
                    .rounded(s(1))
                    .w_full()
                    .h(s(10))
                    .justify_start()
                    .px_3()
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .child(label(entry.label.clone()).min_w_0().truncate())
                    .on_click(cx.listener(move |this, _, w, cx| this.choose(at, w, cx)))
                    .into_any_element(),
            );
        }
        let panel = col()
            .id(id.clone())
            .stable(id)
            .role(Role::Menu)
            .aria_label(self.name.clone())
            .track_focus(&self.focus)
            .occlude()
            .w(s(68))
            .p_1()
            .rounded(s(2))
            .border_1()
            .border_color(c(colors.border))
            .bg(c(colors.surface_2))
            .text_color(c(colors.text))
            .shadow(popover_shadow(colors))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.close(w, cx)))
            .children(lines);
        let place = gpui::anchored().snap_to_window_with_margin(s(1));
        let place = match self.at {
            Some(at) => place.position(at),
            None => place,
        };
        gpui::deferred(place.child(panel)).with_priority(1)
    }
}
