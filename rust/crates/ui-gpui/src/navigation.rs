use super::*;
use aulora_workspace::Leaf;
pub(super) mod tabs;

/// The title of a sample destination.
pub fn title(tab: Tab) -> &'static str {
    match tab {
        DESIGN => "design-review",
        BOARD => "Launch board",
        THEO => "Theo Park",
        GENERAL => "general",
        NOTES => "Field trip itinerary and packing list",
        ROADMAP => "Q3 roadmap",
        GUIDE => "Ridgeline field guide.pdf",
        MEETINGS => "Meetings",
        GITHUB => "GitHub",
        CALENDAR => "Calendar",
        INBOX => "For you",
        Tab(11) => "announcements",
        Tab(12) => "engineering",
        Tab(13) => "product",
        Tab(14) => "studio-leads",
        Tab(15) => "Mira Solen",
        Tab(16) => "Nina Vale",
        Tab(17) => "Liv Chen",
        // Registered features name their own routes. See `features::title_of`.
        _ => "",
    }
}
pub fn glyph(tab: Tab) -> &'static str {
    if let Some(glyph) = features::glyph_of(tab) {
        return glyph;
    }
    match feature(tab) {
        BOARD => "board",
        MEETINGS => "video",
        NOTES => "notes",
        GITHUB => "github",
        CALENDAR => "calendar",
        ROADMAP => "storage",
        _ => "chat",
    }
}
struct Drag(SharedString, Colors);
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let colors = self.1;
        label(self.0.clone())
            .p_2()
            .rounded_md()
            .bg(c(colors.accent))
            .text_color(c(colors.on_accent))
    }
}
/// Room for two digits, as in 01g.
pub(super) fn badge(colors: Colors, count: u32) -> Div {
    let count = if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    };
    tiny(count)
        .bg(c(colors.accent))
        .text_color(c(colors.on_accent))
        .font_weight(weight(Weight::Bold))
        .w(s(5))
        .h(s(5))
        .text_center()
        .rounded_full()
}
/// A picture with a dot that has a shape of its own for each state, so that
/// it doesn't take the color to tell them apart.
pub(super) fn presence(colors: Colors, name: &str, units: u16, state: profile::Presence) -> Div {
    presence_of(colors, avatar(name, units).into_any_element(), units, state)
}
pub(super) fn presence_of(
    colors: Colors,
    face: AnyElement,
    units: u16,
    state: profile::Presence,
) -> Div {
    use profile::Presence::{Away, DoNotDisturb, Offline, Online};
    let dot = div()
        .absolute()
        .bottom_0()
        .right_0()
        .size(s(3))
        .when(units == 4, |x| x.size(s(2)).right(-s(1)))
        .rounded_full()
        .border(d(t::STATUS_BORDER))
        .border_color(c(colors.surface_1));
    div()
        .relative()
        .size(s(units))
        .child(face)
        .child(match state {
            Offline => dot.child(
                div()
                    .size_full()
                    .rounded_full()
                    .border_2()
                    .border_color(c(colors.text_muted))
                    .bg(c(colors.surface_1)),
            ),
            Away => dot.bg(c(colors.away)).child(
                div()
                    .absolute()
                    .left(d(3.))
                    .top(-d(2.))
                    .size(s(2))
                    .rounded_full()
                    .bg(c(colors.surface_1)),
            ),
            DoNotDisturb => dot
                .flex()
                .items_center()
                .justify_center()
                .bg(c(colors.danger))
                .child(div().w(relative(0.6)).h(d(2.)).bg(c(colors.surface_1))),
            Online => dot.bg(c(colors.success)),
        })
}
fn tab_group(id: &'static str, name: &'static str) -> Control {
    col()
        .id(id)
        .role(Role::TabList)
        .aria_label(name)
        .aria_orientation(accesskit::Orientation::Vertical)
}
/// What a window has below its title bar, in design units.
fn room_below_title(w: &Window) -> f32 {
    w.viewport_size().height.as_f32() / zoom() - t::space(12)
}
/// Tiles that scroll where there isn't room for all of them.
#[derive(Default)]
pub(super) struct Column {
    scroll: ScrollHandle,
    /// The tile last scrolled to, and the room there was.
    revealed: std::cell::Cell<Option<(usize, i32)>>,
}
impl Column {
    /// Brings a tile into view when the keyboard reaches it, and again when
    /// the room changes, but doesn't hold it there against the wheel.
    fn reveal<'a>(&self, tiles: impl IntoIterator<Item = &'a FocusHandle>, room: f32, w: &Window) {
        let focused = tiles.into_iter().position(|tile| tile.is_focused(w));
        let place = focused.map(|i| (i, room as i32));
        if self.revealed.replace(place) != place
            && let Some(i) = focused
            && w.last_input_was_keyboard()
        {
            self.scroll.scroll_to_item(i);
        }
    }
}
fn selected_item(colors: Colors, item: Control) -> Control {
    item.bg(c(colors.surface_3))
        .text_color(c(colors.text))
        .font_weight(weight(Weight::Semibold))
}
/// Part of the title bar that moves the window. Windows moves it by itself,
/// also on a double click, once it is told where the title bar is.
fn drag() -> Div {
    let area = spacer().h_full();
    #[cfg(target_os = "windows")]
    let area = area.window_control_area(WindowControlArea::Drag);
    area.on_mouse_down(MouseButton::Right, |e, w, cx| {
        if w.window_controls().window_menu {
            w.show_window_menu(e.position);
            cx.stop_propagation();
        }
    })
    // Mouse only: every system has keys of its own to move a window.
    .on_mouse_down(MouseButton::Left, |e, w, _| {
        if e.click_count == 2 && cfg!(target_os = "macos") {
            // Zoom, minimize or nothing, as set in System Settings.
            w.titlebar_double_click()
        } else if e.click_count == 2 {
            w.zoom_window()
        } else {
            w.start_window_move()
        }
    })
}
pub(super) fn dot(colors: Colors) -> Div {
    div().size(s(2)).bg(c(colors.text)).rounded_full()
}
fn notch(colors: Colors) -> Div {
    div()
        .absolute()
        .left(-s(2))
        .w(px(2.))
        .h(s(5))
        .bg(c(colors.text))
        .rounded_full()
}
fn search_width() -> Pixels {
    d(440.)
}

/// Server name, disclosure, history buttons and space to drag the window.
const HISTORY: f32 = 260.;
/// The search field when it is down to its icon, and one window button.
const SEARCH_MIN: f32 = t::space(12);
const WINDOW_BUTTON: f32 = t::space(12);
/// Below this, Close is the only window button. The others have keys and the
/// title bar's double click.
const NARROW: f32 = 360.;

fn narrow(width: Pixels) -> bool {
    width.as_f32() / zoom() < NARROW
}

/// The least width of the title bar's left side, and that of the window's
/// buttons. The left side gives way first, so that Close always fits.
fn title_sides(width: Pixels) -> (Pixels, Pixels) {
    let buttons = if narrow(width) { 1. } else { 3. } * WINDOW_BUTTON;
    let left = width.as_f32() / zoom() - t::space(4) - SEARCH_MIN - buttons;
    (d(left.clamp(0., HISTORY)), d(buttons))
}

/// The rail without its features, during a call: the call, the account and the
/// space around them. With one more tile there is just enough for it all.
const RAIL_PINNED: f32 = t::space(71);
const TILE: f32 = t::space(11);

/// Mirror the title bar's two flexible sides. On the narrowest windows
/// keep enough room for a result title and its count.
pub(super) fn search_bounds(width: Pixels) -> (Pixels, Pixels) {
    let (history, buttons) = title_sides(width);
    let start = s(4) + history;
    let left = ((width - search_width() + s(4)) / 2.).max(start);
    let available = (width - left - buttons).min(search_width());
    let panel = available.max(s(72)).min(width - s(2));
    (left.min(width - panel - s(1)).max(s(1)), panel)
}

fn search(colors: Colors, field: &Entity<input::TextInput>, cx: &Context<Shell>) -> Div {
    let handle = field.focus_handle(cx);
    row()
        .w(search_width())
        .min_w(d(SEARCH_MIN))
        .h(s(8))
        .rounded(s(1))
        .border_1()
        .border_color(c(colors.control))
        .bg(c(colors.surface_1))
        .px_2()
        .gap_2()
        .child(icon(colors, "search").ml_1())
        .child(spacer().min_w_0().child(input::themed(field, colors, cx)))
        // Mouse only: the field in it takes the keyboard itself.
        .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx))
}
impl Shell {
    fn server_switch(&self, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let name = self.server_info(cx).name.clone();
        self.opener(
            control(colors, "server", format!("{name}, switch server")),
            Menu::Servers,
            cx,
        )
        .gap_2()
        .h(s(8))
        .px_1()
        // A long name gives way to the buttons beside it.
        .min_w_0()
        .flex_shrink_1()
        .debug_selector(|| "server".into())
        .child(
            label(name)
                .min_w_0()
                .truncate()
                .font_weight(weight(Weight::Semibold)),
        )
        .child(
            icon(colors, "down")
                .flex_none()
                .when(self.menu() == Some(Menu::Servers), |x| {
                    x.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
                }),
        )
        .when(self.menu() == Some(Menu::Servers), |x| {
            x.bg(c(colors.surface_2))
        })
    }
    /// What this window shows of a server besides letters.
    pub fn pictures_of(&self, server: &str, cx: &App) -> profile::Pictures {
        let all = &self.profile.read(cx).pictures;
        all.get(server).cloned().unwrap_or_default()
    }
    /// Who is signed in to the server that is shown, and how they are.
    pub(super) fn face(&self, units: u16, cx: &App) -> Div {
        let colors = self.colors();
        let account = self.account(cx);
        if self.server_info(cx).account.is_none() {
            return presence(colors, "eli", units, account.presence);
        }
        if let Some(face) = self.pictures_of(&self.server_info(cx).id, cx).face {
            let face = img(face)
                .size(s(units))
                .rounded_full()
                .object_fit(ObjectFit::Cover);
            return presence_of(colors, face.into_any_element(), units, account.presence);
        }
        let first = account.name.chars().next();
        let letter = first.map(|it| it.to_uppercase().to_string());
        let face = row()
            .size(s(units))
            .justify_center()
            .rounded_full()
            .bg(c(colors.surface_3))
            .child(bold(letter.unwrap_or_default()));
        presence_of(colors, face.into_any_element(), units, account.presence)
    }
    fn history_button(&self, forward: bool, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let (name, glyph) = if forward {
            ("Forward", "right")
        } else {
            ("Back", "left")
        };
        let history = self.views.history.get(&self.workspace.current().active());
        if !self.detached
            && self.stands_in(cx).is_none()
            && history.is_some_and(|(back, next)| !(if forward { next } else { back }).is_empty())
        {
            muted_button(colors, name, glyph)
                .on_click(cx.listener(move |this, _, w, cx| this.history(forward, w, cx)))
        } else {
            disabled_button(colors, name.into(), name, glyph)
        }
    }
    /// Uses the system's own window buttons, which macOS puts at the left.
    pub fn use_system_buttons(&mut self, cx: &mut Context<Self>) {
        self.system_buttons = true;
        cx.notify();
    }
    /// The buttons this window needs to draw: none where the system or its
    /// window manager draws them, and only what the compositor can do.
    fn window_buttons(&self, w: &Window, cx: &Context<Self>) -> Vec<Control> {
        let colors = self.colors();
        // GPUI's test windows also report `Server`, so ask only in the app.
        let theirs = cfg!(target_os = "linux")
            && self.shared_chat.is_some()
            && matches!(w.window_decorations(), Decorations::Server);
        if self.system_buttons || theirs {
            return vec![];
        }
        let can = w.window_controls();
        let room = !narrow(w.viewport_size().width);
        // As tall as the bar inside its border, or they would stand out at the
        // top.
        let mut buttons = vec![];
        if can.minimize && room {
            buttons.push(
                button(colors, "Minimize", "minus")
                    .w(d(WINDOW_BUTTON))
                    .h_full()
                    .on_click(|_, w, _| w.minimize_window()),
            );
        }
        if can.maximize && room {
            buttons.push(
                button(colors, "Maximize or restore", "maximize")
                    .w(d(WINDOW_BUTTON))
                    .h_full()
                    .on_click(|_, w, _| {
                        // Leave full screen first, or nothing would happen.
                        if w.is_fullscreen() {
                            w.toggle_fullscreen()
                        } else {
                            w.zoom_window()
                        }
                    }),
            );
        }
        buttons.push(
            button(colors, "Close window", "x")
                .w(d(WINDOW_BUTTON))
                .h_full()
                .debug_selector(|| "close-window".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseRequested))),
        );
        buttons
    }
    /// The title bar of a window that shows only its cover.
    pub(super) fn bare_chrome(&self, w: &Window, cx: &Context<Self>) -> Div {
        row()
            .h(s(12))
            .flex_none()
            .border_b_1()
            .border_color(c(self.colors().border))
            .text_color(c(self.colors().text_muted))
            .child(drag())
            .children(self.window_buttons(w, cx))
    }
    pub(super) fn chrome(&self, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        // macOS hides its buttons in full screen.
        let inset = self.system_buttons && !w.is_fullscreen();
        let width = w.viewport_size().width;
        let has_tabs = self.stands_in(cx).is_none();
        row()
            .h(s(12))
            .flex_none()
            .pl_4()
            .when(inset, |x| x.pl(px(80.)))
            .border_b_1()
            .border_color(c(colors.border))
            .text_color(c(colors.text_muted))
            .child(
                row()
                    .flex_1()
                    .min_w(title_sides(width).0)
                    .overflow_hidden()
                    .gap_1()
                    .child(self.server_switch(cx).text_color(c(colors.text)))
                    .child(drag())
                    .child(self.history_button(false, cx))
                    .child(self.history_button(true, cx).mr(if narrow(width) {
                        s(1)
                    } else {
                        s(4)
                    })),
            )
            .when(has_tabs, |x| x.child(search(colors, &self.search, cx)))
            .child(
                row()
                    .flex_1()
                    .h_full()
                    .child(drag())
                    .children(self.window_buttons(w, cx)),
            )
    }
    /// `i` is its slot, and `place` where it stands.
    fn server_tile(
        &self,
        i: usize,
        place: usize,
        server: &profile::Server,
        cx: &Context<Self>,
    ) -> Control {
        let colors = self.colors();
        // 01g: a 40px button around a 36px monogram.
        let tile = row()
            .relative()
            .justify_center()
            .size(s(9))
            .rounded(s(2))
            .bg(c(colors.surface_2))
            .text_color(c(colors.rail_text))
            .child(match self.pictures_of(&server.id, cx).logo {
                Some(logo) => img(logo)
                    .size_full()
                    .rounded(s(2))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => bold(server.monogram.clone())
                    .font_family(t::DISPLAY)
                    .into_any_element(),
            })
            .when(i == self.server, |x| {
                x.bg(c(colors.surface_3)).text_color(c(colors.text))
            })
            .when(server.for_you > 0, |x| {
                x.child(
                    badge(colors, server.for_you)
                        .absolute()
                        .right(-s(2))
                        .top(-s(2)),
                )
            })
            .when(server.for_you == 0 && server.unread, |x| {
                x.child(dot(colors).absolute().right_0().top_0())
            });
        control(colors, server.id.clone(), server.label())
            .relative()
            .role(Role::Tab)
            .aria_selected(i == self.server)
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.profile.read(cx).servers.len())
            .track_focus(&self.server_tiles[i])
            .debug_selector(|| format!("server.{place}"))
            .size(s(10))
            .rounded(s(2))
            .child(tile)
            .when(i == self.server, |x| x.child(notch(colors)))
            .on_click(cx.listener(move |this, _, w, cx| this.switch_server(i, w, cx)))
    }
    /// An account can have more servers than fit, and large text leaves room
    /// for fewer.
    pub(super) fn servers(&self, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let servers = self.profile.read(cx).shown().enumerate();
        let servers: Vec<_> = servers.collect();
        let tiles = servers.iter().map(|(_, (i, _))| &self.server_tiles[*i]);
        let tiles = tiles.chain([&self.join_server]);
        self.server_column.reveal(tiles, room_below_title(w), w);
        tab_group("servers", "Servers")
            .debug_selector(|| "servers".into())
            .w(d(t::SERVER_WIDTH))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .track_scroll(&self.server_column.scroll)
            .py_3()
            .items_center()
            .gap_2()
            .bg(c(colors.rail))
            .border_r_1()
            .border_color(c(colors.border))
            .children(
                servers
                    .into_iter()
                    .map(|(place, (i, server))| self.server_tile(i, place, server, cx)),
            )
            .child(
                control(colors, "Join or create a server", "Join or create a server")
                    .track_focus(&self.join_server)
                    .debug_selector(|| "join-server".into())
                    .group("icon-button")
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .size(s(10))
                    .rounded(s(2))
                    .child(
                        icon(colors, "plus")
                            .size(s(5))
                            .group_hover("icon-button", |x| x.text_color(c(colors.text))),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AccountRequest::Add))),
            )
    }
    /// What waits in a feature. The sample's numbers are for its first server.
    fn feature_badge<'a>(&self, route: Tab, cx: &'a App) -> Option<&'a profile::Badge> {
        let route = features::route_of(route)?;
        self.profile.read(cx).badges.get(route.feature())
    }
    fn feature_button(colors: Colors, i: usize, badge: Option<&profile::Badge>) -> Control {
        let name = [
            "Chat & Calls",
            "Meetings",
            "Board",
            "Notes",
            "GitHub",
            "Calendar",
            "Drive",
        ][i];
        control(
            colors,
            name,
            badge.map_or_else(|| name.into(), |badge| badge.label.clone()),
        )
    }
    fn tile(&self, i: usize, route: Tab, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let current = !self.detached
            && feature(self.views.routes[&self.workspace.current().active()]) == feature(route);
        let waiting = self.feature_badge(route, cx);
        let count = waiting.map_or(0, |badge| badge.count);
        Self::feature_button(colors, i, waiting)
            .track_focus(&self.tiles[i])
            .debug_selector(|| format!("feature.{i}"))
            .role(Role::Tab)
            .aria_selected(current)
            .aria_size_of_set(7)
            .aria_position_in_set(i + 1)
            .relative()
            .flex_col()
            .size(d(TILE))
            .rounded(s(2))
            .hover(|x| x.bg(c(colors.surface_2)))
            .when(current, |x| x.bg(c(colors.surface_3)).child(notch(colors)))
            .child(
                icon(colors, glyph(route))
                    .size(s(5))
                    .when(current, |x| x.text_color(c(colors.text))),
            )
            .when(route == MEETINGS, |x| {
                x.child(
                    tiny("11:00")
                        .font_weight(weight(Weight::Bold))
                        .line_height(s(4)),
                )
            })
            .when(!current && count > 0, |x| {
                x.child(badge(colors, count).absolute().right(-s(1)).top(-s(1)))
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                this.visit(
                    route,
                    true,
                    commands::primary(e.modifiers()),
                    e.modifiers().shift,
                    w,
                    cx,
                )
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, w, cx| this.visit(route, true, true, false, w, cx)),
            )
    }
    /// The call and the account stay in sight however large the text is. The
    /// features scroll in what is left.
    pub(super) fn rail(&self, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let room = room_below_title(w);
        let in_call = self.call_state(cx).active;
        // Each opens a tab, and nobody would see it.
        let has_tabs = self.stands_in(cx).is_none();
        let compact = in_call && room < RAIL_PINNED + t::space(3) + TILE;
        self.rail_column.reveal(&self.tiles, room, w);
        let gap = if compact { s(2) } else { s(4) };
        col()
            .w(d(t::RAIL_WIDTH))
            .h_full()
            .flex_none()
            .items_center()
            .pb(gap)
            .gap(gap)
            .bg(c(colors.rail))
            .text_color(c(colors.rail_text))
            .child(
                tab_group("features", "Features")
                    .debug_selector(|| "features".into())
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .overflow_y_scroll()
                    .track_scroll(&self.rail_column.scroll)
                    .pt(if compact { s(1) } else { s(3) })
                    .gap_2()
                    .children(
                        FEATURES
                            .into_iter()
                            .enumerate()
                            .filter(|_| has_tabs)
                            .map(|(i, r)| self.tile(i, r, cx)),
                    )
                    .when(compact, |x| x.child(self.return_to_call(cx))),
            )
            .when(in_call, |x| x.child(self.calls(compact, cx)))
            .child(
                self.opener(
                    control(colors, "account", {
                        let account = self.account(cx);
                        let presence = account.presence.name();
                        format!("{}, {presence}. Account and status", account.name)
                    }),
                    Menu::Account,
                    cx,
                )
                .size(s(9))
                .debug_selector(|| "account".into())
                .child({ self.face(9, cx) }),
            )
    }
    fn return_to_call(&self, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let real = self.call.read(cx).real.as_ref();
        let (place, (clock, words)) = match real {
            Some(call) => (call.place.clone(), menus::duration(call.elapsed)),
            None => (
                "#design-review".into(),
                ("12:48".into(), "12 minutes 48 seconds".into()),
            ),
        };
        control(
            colors,
            "return",
            format!("Return to the call in {place}, {words}"),
        )
        .w(s(12))
        .h(s(14))
        .flex_col()
        .text_color(c(colors.secondary_text))
        .child(
            icon(colors, "wave")
                .size(s(5))
                .text_color(c(colors.secondary)),
        )
        .child(tiny(clock))
        .on_click(cx.listener(|this, _, w, cx| {
            let real = this.call.read(cx).real.as_ref();
            let Some((server, route)) = real.map(|it| (it.server.clone(), it.route.clone())) else {
                return this.visit(DESIGN, false, false, false, w, cx);
            };
            // The account or the channel can be gone, and then there is nothing to show.
            if let (Some(server), Some(route)) =
                (this.server_index(&server, cx), features::resolve(&route))
            {
                this.switch_server(server, w, cx);
                this.visit(route, false, false, false, w, cx);
            }
        }))
    }
    fn calls(&self, compact: bool, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let state = self.call_state(cx);
        let size = if compact { s(9) } else { s(12) };
        let call = |id: &'static str, glyph: &str| {
            control(colors, id, id)
                .debug_selector(|| id.into())
                .size(size)
                .child(
                    icon(colors, glyph)
                        .size(s(5))
                        .text_color(c(colors.secondary_text)),
                )
        };
        col()
            .flex_none()
            .rounded(s(2))
            .bg(c(colors.call))
            // Without the room, this is the last of the features instead.
            .when(!compact, |x| x.child(self.return_to_call(cx)))
            .child(
                call("Mute", "mic")
                    .aria_toggled(state.muted.into())
                    .on_click(cx.listener(|this, _, _, cx| this.call_key(true, cx))),
            )
            .child(
                call("Deafen", "headphones")
                    .aria_toggled(state.deafened.into())
                    .on_click(cx.listener(|this, _, _, cx| this.call_key(false, cx))),
            )
            .child(call("Leave call", "hangup").on_click(cx.listener(Self::leave_call)))
    }
    pub(super) fn leave_call(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.end_call(w, cx);
    }
    pub(super) fn end_call(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.ask_call(CallRequest::Leave, cx) {
            return;
        }
        self.change_call(|call| *call = CallState::default(), cx);
        self.feedback.toast = None;
        w.focus(&self.target(self.workspace.current().active(), cx), cx);
        cx.notify()
    }
}
mod directory;
