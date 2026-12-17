use super::*;
use aulora_workspace::Leaf;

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
impl Shell {
    pub(super) fn chrome(&self, cx: &Context<Self>) -> Div {
        let drag = || {
            spacer()
                .h_full()
                .on_mouse_down(MouseButton::Left, |e, w, _| {
                    if e.click_count == 2 {
                        w.zoom_window()
                    } else {
                        w.start_window_move()
                    }
                })
        };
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
            .child(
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
                    .child(tiny("Ctrl K")),
            )
            .child(drag())
            .child(div().w(px(154.)))
            .child(
                row()
                    .gap_4()
                    .child(button("Notifications", "bell"))
                    .child(div().w(px(1.)).h(s(4)).bg(c(t::BORDER)))
                    .child(button("Minimize", "minus").on_click(|_, w, _| w.minimize_window()))
                    .child(
                        button("Maximize or restore", "maximize")
                            .on_click(|_, w, _| w.zoom_window()),
                    )
                    .child(button("Close window", "x").on_click(|_, w, _| w.remove_window())),
            )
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
                        .map(|(i, name)| {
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
                        }),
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

    pub(super) fn sidebar(&self, cx: &Context<Self>) -> Control {
        let section = match self.workspace.current().active() {
            BOARD => "Board",
            NOTES => "Notes",
            ROADMAP | GUIDE => "Drive",
            _ => "Chat & Calls",
        };
        let item = |name: &'static str| {
            control(name, name)
                .hover(|x| x.text_color(c(t::TEXT)))
                .justify_start()
                .w_full()
                .px_2()
                .gap_3()
                .h(s(8))
                .rounded_lg()
        };
        let group = |name: &'static str, id| {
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
        };
        let open = |t| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.command(Command::Activate(t), w, cx)
            })
        };
        let mut directory = col()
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
            directory = directory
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
                        .map(|(i, name)| {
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
                        }),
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
                );
        } else {
            let tabs = match section {
                "Drive" => vec![ROADMAP, GUIDE],
                "Notes" => vec![NOTES],
                _ => vec![BOARD],
            };
            directory = directory.child(tab_group("directory-tabs", section).children(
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
            ));
        }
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
                            .child(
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
                                    .map(
                                        |(i, (glyph, name, target))| {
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
                                        },
                                    ),
                                ),
                            ),
                    )
                    .child(directory),
            )
            .child(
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
                    .child(button("Settings", "settings")),
            )
    }

    pub(super) fn strip(&self, leaf: &Leaf, w: &Window, cx: &Context<Self>) -> Control {
        let focused = leaf.id == self.workspace.focused();
        let pane = leaf.id;
        let end = leaf.tabs().len();
        row()
            .id(("strip", pane.0 as usize))
            .role(Role::TabList)
            .key_context("TabStrip")
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                if !e.keystroke.modifiers.alt
                    || !e.keystroke.modifiers.shift
                    || !matches!(key, "left" | "right")
                {
                    return;
                }
                let leaf = this.workspace.root().leaf(pane).unwrap();
                if let Some((i, &tab)) = leaf
                    .tabs()
                    .iter()
                    .enumerate()
                    .find(|(_, t)| this.tabs[t].is_focused(w) || this.closes[t].is_focused(w))
                {
                    let at = if key == "left" {
                        i.saturating_sub(1)
                    } else {
                        i + 2
                    };
                    this.command(Command::Move(tab, at), w, cx);
                    if key == "left" {
                        this.record("alt-shift-left", Point::default(), w, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .aria_label(if pane == CHAT {
                "Chat tabs"
            } else {
                "Drive tabs"
            })
            .h(s(11))
            .flex_none()
            .bg(c(if focused { t::SURFACE_1 } else { t::BG }))
            .when(focused, |x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(2.), c(t::ACCENT_SOFT).into()).inset(),
                ])
            })
            .border_b_1()
            .border_color(c(t::BORDER))
            .text_color(c(t::TEXT_MUTED))
            .child(
                row()
                    .id("tabs")
                    .track_scroll(&self.strips[&pane])
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .children(leaf.tabs().iter().copied().enumerate().map(|(index, tab)| {
                        let active = tab == leaf.active();
                        let name = title(tab);
                        let glyph = match tab {
                            DESIGN | GENERAL => "hash",
                            BOARD => "board",
                            _ => "notes",
                        };
                        row()
                            .relative()
                            .id(("tab", tab.0 as usize))
                            .group("tab")
                            .h_full()
                            .flex_none()
                            .pr_1()
                            .border_r_1()
                            .border_color(c(t::BORDER))
                            .when(active, |x| {
                                x.bg(c(if focused { t::ACCENT_SOFT } else { t::CHAT }))
                            })
                            .when(!active, |x| x.hover(|x| x.bg(c(t::SURFACE_3))))
                            .drag_over::<Tab>(|x, _, _, _| {
                                x.border_l_2().border_color(c(t::ACCENT))
                            })
                            .on_drop(cx.listener(move |this, source: &Tab, w, cx| {
                                if source.pane() == pane {
                                    this.command(Command::Move(*source, index), w, cx)
                                }
                            }))
                            .child(
                                control("activate", name)
                                    .stable(format!("tab.{}", tab.0))
                                    .debug_selector(|| format!("tab.{}", tab.0))
                                    .track_focus(&self.tabs[&tab])
                                    .role(Role::Tab)
                                    .aria_selected(active)
                                    .aria_size_of_set(end)
                                    .aria_position_in_set(index + 1)
                                    .h(s(8))
                                    .ml_1()
                                    .hover(|x| x.text_color(c(t::TEXT)))
                                    .px_2()
                                    .gap_2()
                                    .text_size(fs(FontSize::Tiny))
                                    .when(active, |x| x.font_weight(weight(Weight::Semibold)))
                                    .when(active && focused, |x| x.text_color(c(t::TEXT)))
                                    .child(
                                        icon(glyph).when(active && focused, |x| {
                                            x.text_color(c(t::ACCENT))
                                        }),
                                    )
                                    .child(
                                        label(name).truncate().when(!active, |x| x.max_w(px(82.))),
                                    )
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, w, cx| {
                                            this.command(Command::SelectTab(tab), w, cx);
                                            if tab == BOARD
                                                && let Some(pos) = event.mouse_position()
                                            {
                                                this.record("board", pos, w, cx);
                                            }
                                        },
                                    ))
                                    .on_drag(tab, |id, _, _, cx| cx.new(|_| Drag(*id))),
                            )
                            .child(
                                control("close", format!("Close {name}"))
                                    .stable(format!("close.{}", tab.0))
                                    .debug_selector(|| format!("close.{}", tab.0))
                                    .track_focus(&self.closes[&tab])
                                    .when(!active, |x| {
                                        x.absolute().right_1().occlude().bg(c(t::SURFACE_3))
                                    })
                                    .hover(|x| {
                                        x.opacity(1.).bg(c(t::SURFACE_3)).text_color(c(t::TEXT))
                                    })
                                    .when(
                                        !active
                                            && !self.tabs[&tab].is_focused(w)
                                            && !self.closes[&tab].is_focused(w),
                                        |x| x.opacity(0.).group_hover("tab", |x| x.opacity(1.)),
                                    )
                                    .size(s(6))
                                    .child(icon("x").size(s(3)))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.command(Command::Close(tab), w, cx)
                                    })),
                            )
                            .when(active, |x| {
                                x.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .w_full()
                                        .h(px(if focused { 4. } else { 2. }))
                                        .bg(c(if focused {
                                            t::TAB_ACTIVE_FOCUSED
                                        } else {
                                            t::TAB_ACTIVE_UNFOCUSED
                                        })),
                                )
                            })
                    })),
            )
            .when(self.strips[&pane].max_offset().x > px(0.), |x| {
                x.child(tiny("…").text_color(c(t::ACCENT_TEXT)))
            })
            .child(
                button("New tab", "plus")
                    .stable(format!("strip.{}.plus", pane.0))
                    .drag_over::<Tab>(|x, _, _, _| x.border_l_2().border_color(c(t::ACCENT)))
                    .on_drop(cx.listener(move |this, source: &Tab, w, cx| {
                        if source.pane() == pane {
                            this.command(Command::Move(*source, end), w, cx)
                        }
                    })),
            )
            .child(spacer())
            .child(
                button("Focus other pane", "split")
                    .stable(format!("strip.{}.split", pane.0))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.command(
                            Command::Focus(if pane == CHAT { DRIVE } else { CHAT }),
                            w,
                            cx,
                        )
                    })),
            )
            .child(
                button("Next tab", "down")
                    .stable(format!("strip.{}.down", pane.0))
                    .mr_2()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let leaf = this.workspace.root().leaf(pane).unwrap();
                        let tabs = leaf.tabs();
                        let i = tabs.iter().position(|t| *t == leaf.active()).unwrap();
                        this.command(Command::Activate(tabs[(i + 1) % tabs.len()]), w, cx)
                    })),
            )
    }
}
