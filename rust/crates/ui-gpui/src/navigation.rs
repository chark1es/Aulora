use super::*;
use aulora_workspace::Leaf;
mod tabs;

pub fn title(tab: Tab) -> &'static str {
    match tab {
        DESIGN => "design-review",
        BOARD => "Launch board",
        GENERAL => "general",
        NOTES => "Field trip",
        ROADMAP => "Q3 roadmap",
        GUIDE => "Field guide.pdf",
        _ => unreachable!("unknown fixture view"),
    }
}
struct Drag(Tab);
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(title(self.0))
            .p_2()
            .rounded_md()
            .bg(c(t::ACCENT_SOFT))
            .text_color(c(t::ACCENT_TEXT))
    }
}
fn badge(count: &'static str) -> Div {
    tiny(count)
        .bg(c(t::ACCENT_SOFT))
        .text_color(c(t::ACCENT_TEXT))
        .font_weight(weight(Weight::Bold))
        .px_1()
        .rounded_md()
}
fn presence(name: &str, units: u16) -> Div {
    let dot = div()
        .absolute()
        .bottom_0()
        .right_0()
        .size(s(3))
        .rounded_full()
        .border(px(t::STATUS_BORDER))
        .border_color(c(t::SURFACE_1));
    div()
        .relative()
        .size(s(units))
        .child(avatar(name, units))
        .child(match name {
            "liv" => dot.child(
                div()
                    .size_full()
                    .rounded_full()
                    .border_2()
                    .border_color(c(t::TEXT_MUTED))
                    .bg(c(t::SURFACE_1)),
            ),
            "nina" => dot.bg(c(t::IDLE)).child(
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
    item.bg(c(t::ACCENT_SOFT))
        .text_color(c(t::ACCENT_TEXT))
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
fn search() -> Control {
    control("search", "Search Ridgeline Studio")
        .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
        .w(px(440.))
        .h(s(8))
        .rounded_lg()
        .border_color(c(t::CONTROL))
        .bg(c(t::SURFACE_1))
        .px_3()
        .gap_2()
        .child(icon("search"))
        .child("Search Ridgeline Studio")
        .child(spacer())
        .child(tiny("Ctrl K"))
}
fn window_controls() -> Div {
    row()
        .gap_4()
        .child(button("Notifications", "bell"))
        .child(div().w(px(1.)).h(s(4)).bg(c(t::BORDER)))
        .child(button("Minimize", "minus").on_click(|_, w, _| w.minimize_window()))
        .child(button("Maximize or restore", "maximize").on_click(|_, w, _| w.zoom_window()))
        .child(button("Close window", "x").on_click(|_, w, _| w.remove_window()))
}
fn server(i: usize, name: &'static str) -> Div {
    row()
        .relative()
        .child(
            control(name, name)
                .role(Role::Tab)
                .aria_selected(i == 0)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(4)
                .when(i != 0, |x| x.hover(|x| x.bg(c(t::SURFACE_3))))
                .size(s(10))
                .rounded(px(12.))
                .bg(c(t::SURFACE_2))
                .text_color(c(t::RAIL_TEXT))
                .when(i == 0, |x| x.hover(|x| x.text_color(c(t::TEXT))))
                .when(i == 0, |x| {
                    x.border_color(c(t::CONTROL))
                        .bg(c(t::ACCENT_SOFT))
                        .text_color(c(t::ACCENT_TEXT))
                })
                .child(bold(name).font_family(t::DISPLAY)),
        )
        .when(i == 1 || i == 3, |x| {
            x.child(
                div()
                    .absolute()
                    .left(-s(2))
                    .w(s(1))
                    .h(s(2))
                    .rounded_full()
                    .bg(c(t::RAIL_TEXT)),
            )
        })
}
fn item(name: &'static str) -> Control {
    control(name, name)
        .hover(|x| x.text_color(c(t::TEXT)))
        .justify_start()
        .w_full()
        .px_2()
        .gap_3()
        .h(s(8))
        .rounded_lg()
}
fn group(name: &'static str, id: &'static str) -> Div {
    row()
        .w_full()
        .px_2()
        .h(s(9))
        .gap_2()
        .text_color(c(t::TEXT_MUTED))
        .child(icon("down").size(s(3)))
        .child(tiny(name).font_weight(weight(Weight::Semibold)))
        .child(spacer())
        .child(button(id, "plus"))
}
fn account() -> Div {
    row()
        .h(s(16))
        .flex_none()
        .px_4()
        .gap_2()
        .border_t_1()
        .border_color(c(t::BORDER))
        .child(
            div()
                .id("self-status")
                .stable("self-status")
                .role(Role::Status)
                .aria_label("Eli Rowan, online")
                .child(presence("eli", 9)),
        )
        .child(
            col()
                .child(bold("Eli Rowan").text_color(c(t::TEXT)))
                .child(tiny("Online")),
        )
        .child(spacer())
        .child(button("Mute", "mic"))
        .child(button("Settings", "settings"))
}
impl Shell {
    pub(super) fn chrome(&self, cx: &Context<Self>) -> Div {
        row()
            .h(s(12))
            .flex_none()
            .px_4()
            .bg(c(t::RAIL))
            .text_color(c(t::TEXT_MUTED))
            .border_b_1()
            .border_color(c(t::BORDER))
            .child(
                row()
                    .w(px(260.))
                    .gap_2()
                    .child(art("aulora").size(s(6)))
                    .child(heading("Aulora").text_color(c(t::TEXT)))
                    .child(drag())
                    .child(
                        button("Toggle sidebar", "side")
                            .aria_expanded(self.sidebar)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar = !this.sidebar;
                                cx.notify()
                            })),
                    ),
            )
            .child(drag())
            .child(button("Back", "left"))
            .child(button("Forward", "right").mx_2())
            .child(search())
            .child(drag())
            .child(div().w(px(154.)))
            .child(window_controls())
    }
    pub(super) fn rail(&self) -> Control {
        col()
            .id("servers")
            .role(Role::Navigation)
            .aria_label("Servers")
            .h_full()
            .w(s(16))
            .flex_none()
            .bg(c(t::RAIL))
            .items_center()
            .gap_4()
            .pt_4()
            .child(
                tab_group("server-tabs", "Servers").gap_4().children(
                    ["RS", "NB", "FW", "OT"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, name)| server(i, name)),
                ),
            )
            .child(
                control("Add server", "Add server")
                    .size(s(10))
                    .rounded(px(12.))
                    .border_dashed()
                    .border_color(c(t::CONTROL))
                    .bg(c(t::RAIL))
                    .child(icon("plus")),
            )
    }

    fn channel(&self, i: usize, name: &'static str, cx: &Context<Self>) -> Control {
        let open = |t| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.command(Command::Activate(t), w, cx)
            })
        };
        let active = title(self.workspace.current().active()) == name;
        item(name)
            .role(Role::Tab)
            .aria_selected(active)
            .aria_size_of_set(6)
            .aria_position_in_set(i + 1)
            .child(icon(if name == "studio-leads" {
                "lock"
            } else {
                "hash"
            }))
            .child(name)
            .child(spacer())
            .when(active, selected_item)
            .when(name == "design-review", |x| {
                x.child(icon("wave").text_color(c(t::SECONDARY)))
                    .on_click(open(DESIGN))
            })
            .when(name == "general", |x| {
                x.font_weight(weight(Weight::Bold))
                    .child(div().size(s(2)).rounded_full().bg(c(t::RAIL_TEXT)))
                    .on_click(open(GENERAL))
            })
            .when(name == "engineering", |x| {
                x.font_weight(weight(Weight::Bold)).child(badge("2"))
            })
    }
    fn chat_directory(&self, directory: Div, cx: &Context<Self>) -> Div {
        directory
            .child(group("Channels", "Add channel"))
            .child(
                tab_group("channel-tabs", "Channels").children(
                    [
                        "general",
                        "announcements",
                        "design-review",
                        "engineering",
                        "product",
                        "studio-leads",
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| self.channel(i, name, cx)),
                ),
            )
            .child(div().h(s(3)))
            .child(group("Direct messages", "New direct message"))
            .children(
                [
                    ("mira", "Mira Solen", "online"),
                    ("theo", "Theo Park", "online"),
                    ("nina", "Nina Vale", "idle"),
                    ("liv", "Liv Chen", "offline"),
                ]
                .into_iter()
                .map(|(image, name, status)| {
                    item(name)
                        .aria_description(status)
                        .gap_2()
                        .child(presence(image, 5))
                        .child(name)
                        .child(spacer())
                        .when(image == "theo", |x| x.child(badge("1")))
                }),
            )
    }
    fn directory(&self, section: &'static str, cx: &Context<Self>) -> Div {
        let open = |t| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.command(Command::Activate(t), w, cx)
            })
        };
        let directory = col()
            .pt_4()
            .mt_4()
            .px_3()
            .border_t_1()
            .border_color(c(t::BORDER))
            .child(
                bold(section)
                    .ml_2()
                    .mb_1()
                    .text_color(c(t::TEXT))
                    .font_family(t::DISPLAY)
                    .text_size(fs(FontSize::Copy)),
            );
        if section == "Chat & Calls" {
            return self.chat_directory(directory, cx);
        }
        let tabs = match section {
            "Drive" => vec![ROADMAP, GUIDE],
            "Notes" => vec![NOTES],
            _ => vec![BOARD],
        };
        directory.child(tab_group("directory-tabs", section).children(
            tabs.iter().copied().enumerate().map(|(i, tab)| {
                item(title(tab))
                    .child(icon("notes"))
                    .child(title(tab))
                    .role(Role::Tab)
                    .aria_selected(tab == self.workspace.current().active())
                    .aria_size_of_set(tabs.len())
                    .aria_position_in_set(i + 1)
                    .when(tab == self.workspace.current().active(), selected_item)
                    .on_click(open(tab))
            }),
        ))
    }
    fn sections(section: &str, cx: &Context<Self>) -> Control {
        let open = |t| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.command(Command::Activate(t), w, cx)
            })
        };
        tab_group("section-tabs", "Sections").children(
            [
                ("chat", "Chat & Calls", Some(DESIGN)),
                ("video", "Meetings", None),
                ("board", "Board", Some(BOARD)),
                ("notes", "Notes", Some(NOTES)),
                ("github", "GitHub", None),
                ("calendar", "Calendar", None),
                ("storage", "Drive", Some(ROADMAP)),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (glyph, name, target))| {
                item(name)
                    .role(Role::Tab)
                    .aria_selected(section == name)
                    .aria_size_of_set(7)
                    .aria_position_in_set(i + 1)
                    .when(section == name, selected_item)
                    .child(icon(glyph))
                    .child(name)
                    .child(spacer())
                    .when(glyph == "chat", |x| x.child(badge("3")))
                    .when_some(target, |x, t| x.on_click(open(t)))
            }),
        )
    }
    pub(super) fn sidebar(&self, cx: &Context<Self>) -> Control {
        let section = match self.workspace.current().active() {
            BOARD => "Board",
            NOTES => "Notes",
            ROADMAP | GUIDE => "Drive",
            _ => "Chat & Calls",
        };
        let directory = self.directory(section, cx);
        col()
            .id("sidebar")
            .role(Role::Navigation)
            .aria_label("Ridgeline Studio")
            .h_full()
            .w(px(t::SIDEBAR_WIDTH))
            .flex_none()
            .bg(c(t::SURFACE_1))
            .text_color(c(t::RAIL_TEXT))
            .child(
                col()
                    .id("directory")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        col()
                            .px_3()
                            .pt_2()
                            .child(
                                item("Ridgeline Studio")
                                    .h(s(12))
                                    .child(
                                        bold("Ridgeline Studio")
                                            .text_size(fs(FontSize::Copy))
                                            .font_family(t::DISPLAY)
                                            .text_color(c(t::TEXT)),
                                    )
                                    .child(spacer())
                                    .child(icon("switch")),
                            )
                            .child(Self::sections(section, cx)),
                    )
                    .child(directory),
            )
            .child(account())
    }
}
