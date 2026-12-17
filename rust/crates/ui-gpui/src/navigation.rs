use super::*;
use aulora_workspace::Leaf;
pub(super) mod tabs;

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
        _ => unreachable!(),
    }
}
pub fn glyph(tab: Tab) -> &'static str {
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
struct Drag(Tab);
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(title(self.0))
            .p_2()
            .rounded_md()
            .bg(c(t::ACCENT))
            .text_color(c(t::ON_ACCENT))
    }
}
pub(super) fn badge(count: &'static str) -> Div {
    tiny(count)
        .bg(c(t::ACCENT))
        .text_color(c(t::ON_ACCENT))
        .font_weight(weight(Weight::Bold))
        .w(s(5))
        .h(s(5))
        .text_center()
        .rounded_full()
}
pub(super) fn presence(name: &str, units: u16) -> Div {
    let dot = div()
        .absolute()
        .bottom_0()
        .right_0()
        .size(s(3))
        .when(units == 4, |x| x.size(s(2)).right(-s(1)))
        .rounded_full()
        .border(px(t::STATUS_BORDER))
        .border_color(c(t::SURFACE_1));
    div()
        .relative()
        .size(s(units))
        .child(avatar(name, units))
        .child(match name {
            "offline" => dot.child(
                div()
                    .size_full()
                    .rounded_full()
                    .border_2()
                    .border_color(c(t::TEXT_MUTED))
                    .bg(c(t::SURFACE_1)),
            ),
            "liv" => dot.bg(c(t::IDLE)).child(
                div()
                    .absolute()
                    .left(px(3.))
                    .top(-px(2.))
                    .size(s(2))
                    .rounded_full()
                    .bg(c(t::SURFACE_1)),
            ),
            _ => dot.bg(c(t::SUCCESS)),
        })
}
fn tab_group(id: &'static str, name: &'static str) -> Control {
    col()
        .id(id)
        .role(Role::TabList)
        .aria_label(name)
        .aria_orientation(accesskit::Orientation::Vertical)
}
fn selected_item(item: Control) -> Control {
    item.bg(c(t::SURFACE_3))
        .text_color(c(t::TEXT))
        .font_weight(weight(Weight::Semibold))
}
fn drag() -> Div {
    spacer()
        .h_full()
        .on_mouse_down(MouseButton::Left, |e, w, _| {
            if e.click_count == 2 {
                w.zoom_window()
            } else {
                w.start_window_move()
            }
        })
}
pub(super) fn monogram(name: &'static str) -> Div {
    tiny(name)
        .size(s(6))
        .bg(c(t::SURFACE_3))
        .rounded(s(1))
        .text_center()
        .line_height(s(6))
        .text_color(c(t::RAIL_TEXT))
        // 01g `.monogram`: 700 in the display face.
        .font_family(t::DISPLAY)
        .font_weight(weight(Weight::Bold))
}
pub(super) fn dot() -> Div {
    div().size(s(2)).bg(c(t::TEXT)).rounded_full()
}
fn notch() -> Div {
    div()
        .absolute()
        .left(-s(2))
        .w(px(2.))
        .h(s(5))
        .bg(c(t::TEXT))
        .rounded_full()
}
fn search(field: &Entity<input::TextInput>, cx: &Context<Shell>) -> Div {
    let handle = field.focus_handle(cx);
    row()
        .w(px(440.))
        .min_w(s(12))
        .h(s(8))
        .rounded(s(1))
        .border_1()
        .border_color(c(t::CONTROL))
        .bg(c(t::SURFACE_1))
        .px_2()
        .gap_2()
        .child(icon("search").ml_1())
        .child(spacer().min_w_0().child(field.clone()))
        .child(tiny(if cfg!(target_os = "macos") {
            "⇧⌘F"
        } else {
            "Ctrl+Shift+F"
        }))
        .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx))
}
impl Shell {
    fn server_switch(&self, cx: &Context<Self>) -> Control {
        let (abbr, name) = SERVERS[self.server];
        self.opener(
            control(
                "server",
                [
                    "Ridgeline Studio, switch server",
                    "North Bay, switch server",
                    "Open Trail, switch server",
                    "Fieldwork, switch server",
                ][self.server],
            ),
            Menu::Servers,
            cx,
        )
        .gap_2()
        .h(s(8))
        .px_1()
        .child(monogram(abbr))
        .child(label(name).font_weight(weight(Weight::Semibold)))
        .child(icon("down").when(self.menu() == Some(Menu::Servers), |x| {
            x.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
        }))
        .when(self.menu() == Some(Menu::Servers), |x| {
            x.bg(c(t::SURFACE_2))
        })
    }
    fn elsewhere(&self, cx: &Context<Self>) -> Control {
        self.opener(
            control(
                "elsewhere",
                "Other servers: North Bay, 2 mentions. Open Trail, unread",
            ),
            Menu::Elsewhere,
            cx,
        )
        .gap_1()
        .px_1()
        .child(
            monogram("NB")
                .border_1()
                .border_color(c(t::CONTROL))
                .bg(c(t::BG)),
        )
        .child(badge("2"))
    }
    fn history_button(&self, forward: bool, cx: &Context<Self>) -> Control {
        let (name, glyph) = if forward {
            ("Forward", "right")
        } else {
            ("Back", "left")
        };
        let history = self.views.history.get(&self.workspace.current().active());
        if !self.detached
            && history.is_some_and(|(back, next)| !(if forward { next } else { back }).is_empty())
        {
            // 01g `.window { color: var(--text-muted) }`: same ink as disabled.
            muted_button(name, glyph)
                .on_click(cx.listener(move |this, _, w, cx| this.history(forward, w, cx)))
        } else {
            disabled_button(name.into(), name, glyph)
        }
    }
    pub(super) fn chrome(&self, cx: &Context<Self>) -> Div {
        row()
            .h(s(12))
            .flex_none()
            .pl_4()
            .border_b_1()
            .border_color(c(t::BORDER))
            .text_color(c(t::TEXT_MUTED))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_1()
                    .child(art("aulora").size(s(6)).mr_2())
                    .when(!self.server_list, |x| x.child(self.elsewhere(cx)))
                    .child(self.server_switch(cx).text_color(c(t::TEXT)))
                    .child(drag())
                    .child(self.history_button(false, cx))
                    .child(self.history_button(true, cx).mr_4()),
            )
            .child(search(&self.search, cx))
            .child(
                row()
                    .flex_1()
                    .h_full()
                    .child(drag())
                    .child(
                        button("Minimize", "minus")
                            .size(s(12))
                            .on_click(|_, w, _| w.minimize_window()),
                    )
                    .child(
                        button("Maximize or restore", "maximize")
                            .size(s(12))
                            .on_click(|_, w, _| w.zoom_window()),
                    )
                    .child(
                        button("Close window", "x")
                            .size(s(12))
                            .on_click(|_, w, _| w.remove_window()),
                    ),
            )
    }
    fn server_tile(
        &self,
        i: usize,
        id: &'static str,
        name: &'static str,
        cx: &Context<Self>,
    ) -> Control {
        // 01g: a 40px button around a 36px monogram.
        let tile = row()
            .relative()
            .justify_center()
            .size(s(9))
            .rounded(s(2))
            .bg(c(t::SURFACE_2))
            .text_color(c(t::RAIL_TEXT))
            .child(bold(id).font_family(t::DISPLAY))
            .when(i == self.server, |x| {
                x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT))
            })
            .when(i == 1, |x| {
                x.child(badge("2").absolute().right(-s(2)).top(-s(2)))
            })
            .when(i == 2, |x| x.child(dot().absolute().right_0().top_0()));
        control(id, name)
            .relative()
            .role(Role::Tab)
            .aria_selected(i == self.server)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(4)
            .size(s(10))
            .rounded(s(2))
            .child(tile)
            .when(i == self.server, |x| x.child(notch()))
            .when(i == 1, |x| x.aria_label("North Bay, 2 mentions"))
            .when(i == 2, |x| x.aria_label("Open Trail, unread"))
            .on_click(cx.listener(move |this, _, w, cx| this.switch_server(i, w, cx)))
    }
    pub(super) fn servers(&self, cx: &Context<Self>) -> Control {
        tab_group("servers", "Servers")
            .w(px(t::SERVER_WIDTH))
            .h_full()
            .flex_none()
            .pt_3()
            .items_center()
            .gap_2()
            .bg(c(t::RAIL))
            .border_r_1()
            .border_color(c(t::BORDER))
            .children(
                SERVERS
                    .into_iter()
                    .enumerate()
                    .map(|(i, (id, name))| self.server_tile(i, id, name, cx)),
            )
            .child(
                control("Join or create a server", "Join or create a server")
                    .group("icon-button")
                    .hover(|x| x.bg(c(t::SURFACE_3)))
                    .size(s(10))
                    .rounded(s(2))
                    .child(
                        icon("plus")
                            .size(s(5))
                            .group_hover("icon-button", |x| x.text_color(c(t::TEXT))),
                    ),
            )
    }
    fn feature_button(i: usize, route: Tab) -> Control {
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
            name,
            match route {
                DESIGN => "Chat and Calls, 4 for you, more unread",
                MEETINGS => "Meetings, Roadmap sync starts at 11:00",
                GITHUB => "GitHub, 2 review requests",
                _ => name,
            },
        )
    }
    fn tile(&self, i: usize, route: Tab, cx: &Context<Self>) -> Control {
        let current = !self.detached
            && feature(self.views.routes[&self.workspace.current().active()]) == route;
        Self::feature_button(i, route)
            .role(Role::Tab)
            .aria_selected(current)
            .aria_size_of_set(7)
            .aria_position_in_set(i + 1)
            .relative()
            .flex_col()
            .size(s(11))
            .rounded(s(2))
            .hover(|x| x.bg(c(t::SURFACE_2)))
            .when(current, |x| x.bg(c(t::SURFACE_3)).child(notch()))
            .child(
                icon(glyph(route))
                    .size(s(5))
                    .when(current, |x| x.text_color(c(t::TEXT))),
            )
            .when(route == MEETINGS, |x| {
                x.child(
                    tiny("11:00")
                        .font_weight(weight(Weight::Bold))
                        .line_height(s(4)),
                )
            })
            .when(matches!(route, DESIGN | GITHUB), |x| {
                x.child(
                    badge(if route == DESIGN { "4" } else { "2" })
                        .absolute()
                        .right(-s(1))
                        .top(-s(1)),
                )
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
    pub(super) fn rail(&self, cx: &Context<Self>) -> Div {
        col()
            .w(px(t::RAIL_WIDTH))
            .h_full()
            .flex_none()
            .items_center()
            .pt_3()
            .pb_4()
            .gap_4()
            .bg(c(t::RAIL))
            .text_color(c(t::RAIL_TEXT))
            .child(
                tab_group("features", "Features").gap_2().children(
                    FEATURES
                        .into_iter()
                        .enumerate()
                        .map(|(i, r)| self.tile(i, r, cx)),
                ),
            )
            .child(spacer())
            .when(self.call, |x| x.child(self.calls(cx)))
            .child(
                self.opener(
                    control("account", "Eli Rowan, online. Account and status"),
                    Menu::Account,
                    cx,
                )
                .size(s(9))
                .child(presence("eli", 9)),
            )
    }
    fn calls(&self, cx: &Context<Self>) -> Div {
        let call = |id, glyph| {
            control(id, id)
                .size(s(12))
                .child(icon(glyph).size(s(5)).text_color(c(t::SECONDARY_TEXT)))
        };
        col()
            .rounded(s(2))
            .bg(c(t::CALL))
            .text_color(c(t::SECONDARY_TEXT))
            .child(
                control(
                    "return",
                    "Return to the call in #design-review, 12 minutes 48 seconds",
                )
                .w(s(12))
                .h(s(14))
                .flex_col()
                .child(icon("wave").size(s(5)).text_color(c(t::SECONDARY)))
                .child(tiny("12:48"))
                .on_click(
                    cx.listener(|this, _, w, cx| this.visit(DESIGN, false, false, false, w, cx)),
                ),
            )
            .child(
                call("Mute", "mic")
                    .aria_toggled(self.muted.into())
                    .on_click(cx.listener(|this, _, _, cx| this.call_key(true, cx))),
            )
            .child(
                call("Deafen", "headphones")
                    .aria_toggled(self.deafened.into())
                    .on_click(cx.listener(|this, _, _, cx| this.call_key(false, cx))),
            )
            .child(call("Leave call", "hangup").on_click(cx.listener(Self::leave_call)))
    }
    pub(super) fn leave_call(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.call = false;
        self.feedback.toast = None;
        w.focus(&self.target(self.workspace.current().active(), cx), cx);
        cx.notify()
    }
}
mod directory;
