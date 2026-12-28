use super::*;

/// New tab, the other pane and All tabs, at the end of a strip.
const TOOLS: f32 = t::space(23);
/// All tabs alone, with its margin.
const ALL_TABS: f32 = t::space(9);
/// The least of a tab that still shows its icon and its Close button.
const TAB_MIN: f32 = t::space(10);

/// Whether the strip has room only for the current tab and All tabs, which
/// then offers the other two buttons.
pub(crate) fn compact_strip(width: f32) -> bool {
    width < TOOLS + TAB_MIN
}

impl Shell {
    fn reorder_tab(
        &mut self,
        pane: Pane,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = e.keystroke.key.as_str();
        if !commands::exact(e.keystroke.modifiers, false, true, true, false)
            || !matches!(key, "left" | "right" | "up" | "down")
        {
            return;
        }
        let leaf = self.workspace.root().leaf(pane).unwrap();
        if let Some((i, &tab)) =
            leaf.tabs().iter().enumerate().find(|(_, t)| {
                self.views.tabs[t].is_focused(w) || self.views.closes[t].is_focused(w)
            })
        {
            if matches!(key, "up" | "down") {
                self.split_tab(tab, pane, key == "up", w, cx);
                cx.stop_propagation();
                return;
            }
            let at = if key == "left" {
                i.saturating_sub(1)
            } else {
                i + 2
            };
            self.command(Command::Move(tab, pane, at), w, cx);
            if key == "left" {
                self.record("alt-shift-left", Point::default(), w, cx);
            }
            cx.stop_propagation();
        }
    }
    fn tab_label(colors: Colors, button: Control, route: Tab, name: SharedString) -> Control {
        button
            .when(route == THEO, |x| {
                x.child(presence(colors, "theo", 4, profile::Presence::Online))
            })
            .when(route != THEO, |x| {
                x.child(icon(
                    colors,
                    if feature(route) == DESIGN {
                        "hash"
                    } else {
                        glyph(route)
                    },
                ))
            })
            .child(label(name).truncate())
    }
    fn tab_button(
        &self,
        leaf: &Leaf,
        index: usize,
        tab: Tab,
        w: &Window,
        cx: &Context<Self>,
    ) -> Control {
        let colors = self.colors();
        let focused = leaf.id == self.workspace.focused();
        let end = leaf.tabs().len();
        let active = tab == leaf.active();
        let route = self.views.routes[&tab];
        let name = self.tab_title(tab);
        let dragged = name.clone();
        Self::tab_label(
            colors,
            control(
                colors,
                "activate",
                if route == THEO {
                    "Theo Park, 1 direct message".into()
                } else {
                    name.clone()
                },
            )
            .stable(format!("tab.{}", tab.0))
            .debug_selector(|| format!("tab.{}", tab.0))
            .track_focus(&self.views.tabs[&tab])
            .role(Role::Tab)
            .aria_selected(active)
            .aria_size_of_set(end)
            .aria_position_in_set(index + 1)
            .h(s(8))
            .flex_1()
            .min_w_0()
            .justify_start()
            .pl_3()
            .gap_2()
            .text_size(fs(FontSize::Tiny))
            .font_weight(weight(if active {
                Weight::Semibold
            } else {
                Weight::Medium
            }))
            .when(active, |x| {
                x.text_color(c(if focused {
                    colors.text
                } else {
                    colors.rail_text
                }))
            }),
            route,
            name,
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
            this.command(Command::SelectTab(tab), w, cx);
            if tab == BOARD
                && let Some(pos) = event.mouse_position()
            {
                this.record("board", pos, w, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                this.open_tab_menu(tab, e.position, w, cx);
                cx.stop_propagation();
            }),
        )
        .on_drag(
            DragTab {
                source: cx.weak_entity(),
                window: w.window_handle(),
                server: self.server,
                tab,
            },
            move |drag, _, _, cx| {
                transfer::begin(drag, cx);
                cx.new(|_| Drag(dragged.clone(), colors))
            },
        )
    }
    fn close_button(&self, tab: Tab, active: bool, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let name = self.tab_title(tab);
        control(colors, "close", format!("Close {name}"))
            .stable(format!("close.{}", tab.0))
            .debug_selector(|| format!("close.{}", tab.0))
            .track_focus(&self.views.closes[&tab])
            .group("icon-button")
            .hover(|x| {
                x.opacity(1.)
                    .bg(c(colors.surface_3))
                    .text_color(c(colors.text))
            })
            .when(
                !active
                    && !self.views.tabs[&tab].is_focused(w)
                    && !self.views.closes[&tab].is_focused(w),
                |x| x.opacity(0.).group_hover("tab", |x| x.opacity(1.)),
            )
            .size(s(7))
            .child(
                icon(colors, "x")
                    .size(s(3))
                    .group_hover("icon-button", |x| x.text_color(c(colors.text))),
            )
            .on_click(cx.listener(move |this, _, w, cx| this.command(Command::Close(tab), w, cx)))
    }
    /// `room` is what the strip has for tabs. Only the last one left can be
    /// wider, and then it gives way to the buttons after it.
    fn tab(
        &self,
        leaf: &Leaf,
        index: usize,
        tab: Tab,
        room: f32,
        w: &Window,
        cx: &Context<Self>,
    ) -> Control {
        let colors = self.colors();
        let focused = leaf.id == self.workspace.focused();
        let pane = leaf.id;
        let active = tab == leaf.active();
        let slot = row()
            .relative()
            .id(("tab", tab.0 as usize))
            .group("tab")
            .h_full()
            .flex_none()
            .w(d(tab_width(self.views.routes[&tab]).min(room)))
            // 01g .tab.current covers the strip's bottom rule, joining the pane.
            .when(active, |x| x.self_start().h(s(10)))
            .pr_1()
            .border_r_1()
            .border_color(c(colors.border))
            .when(active, |x| {
                x.bg(c(if focused {
                    colors.chat
                } else {
                    colors.surface_1
                }))
            })
            .when(!active, |x| {
                x.hover(|x| x.bg(c(colors.surface_1)).text_color(c(colors.text)))
            })
            .drag_over::<DragTab>(move |x, _, _, _| x.border_l_2().border_color(c(colors.accent)));
        transfer::accept(slot, Landing::At(pane, index), cx)
            .child(self.tab_button(leaf, index, tab, w, cx))
            .when(
                self.views.routes[&tab] == THEO
                    && !active
                    && !self.views.tabs[&tab].is_focused(w)
                    && !self.views.closes[&tab].is_focused(w),
                |x| {
                    x.child(
                        dot(colors)
                            .absolute()
                            .right_4()
                            .bg(c(colors.accent))
                            .group_hover("tab", |x| x.opacity(0.)),
                    )
                },
            )
            .child(self.close_button(tab, active, w, cx))
    }
    fn new_tab_button(&self, pane: Pane, end: usize, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let plus = button(colors, "New tab", "plus")
            .stable(
                [
                    "strip.0.plus",
                    "strip.1.plus",
                    "strip.2.plus",
                    "strip.3.plus",
                ][pane.0 as usize],
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                this.workspace.focus(pane);
                this.palette(true, w, cx)
            }))
            .drag_over::<DragTab>(move |x, _, _, _| x.border_l_2().border_color(c(colors.accent)));
        transfer::accept(plus, Landing::At(pane, end), cx)
    }
    fn other_pane_button(&self, pane: Pane, cx: &Context<Self>) -> Control {
        button(self.colors(), "Show in the other pane", "split")
            .stable(
                [
                    "strip.0.split",
                    "strip.1.split",
                    "strip.2.split",
                    "strip.3.split",
                ][pane.0 as usize],
            )
            .on_click(cx.listener(move |this, _, w, cx| this.show_other(pane, w, cx)))
    }
    fn strip_tools(
        &self,
        strip: Control,
        pane: Pane,
        compact: bool,
        cx: &Context<Self>,
    ) -> Control {
        let colors = self.colors();
        strip
            .when(!compact, |x| x.child(self.other_pane_button(pane, cx)))
            .child(
                self.opener(
                    button(colors, "All tabs", "down").stable(
                        [
                            "strip.0.down",
                            "strip.1.down",
                            "strip.2.down",
                            "strip.3.down",
                        ][pane.0 as usize],
                    ),
                    Menu::Tabs(pane),
                    cx,
                )
                .mr_2(),
            )
    }
    pub(crate) fn strip(&self, leaf: &Leaf, width: f32, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let pane = leaf.id;
        let end = leaf.tabs().len();
        let visible = self.capacity(leaf, width);
        let compact = compact_strip(width) && !self.detached;
        let room = width - if compact { ALL_TABS } else { TOOLS };
        let focused = pane == self.workspace.focused();
        row()
            .id(("strip", pane.0 as usize))
            .role(Role::TabList)
            .key_context("TabStrip")
            .on_key_down(
                cx.listener(move |this, e: &KeyDownEvent, w, cx| this.reorder_tab(pane, e, w, cx)),
            )
            .aria_label(format!("{} tabs", self.pane_name(pane)))
            .h(s(10))
            .flex_none()
            .relative()
            .bg(c(colors.bg))
            .border_b_1()
            .border_color(c(colors.border))
            .text_color(c(colors.text_muted))
            .when(!self.detached, |x| {
                x.children((0..visible).map(|slot| {
                    let i = visible_index(leaf, visible, slot);
                    self.tab(leaf, i, leaf.tabs()[i], room, w, cx)
                }))
            })
            .when(!compact, |x| x.child(self.new_tab_button(pane, end, cx)))
            .child(transfer::accept(
                spacer()
                    .h_full()
                    .id(("strip-end", pane.0 as usize))
                    .drag_over::<DragTab>(move |x, _, _, _| {
                        x.border_l_2().border_color(c(colors.accent))
                    }),
                Landing::At(pane, end),
                cx,
            ))
            .when(!self.detached, |strip| {
                self.strip_tools(strip, pane, compact, cx)
            })
            // Exactly one strip on screen is focused.
            .when(focused && self.shared_chat.is_some(), |x| {
                x.child(transfer::watch())
            })
            .when(focused, |x| {
                x.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(2.))
                        .bg(c(colors.pane_focus)),
                )
            })
    }
    pub(crate) fn capacity(&self, leaf: &Leaf, width: f32) -> usize {
        let mut space = width - TOOLS;
        let mut n = 0;
        for tab in leaf.tabs() {
            let size = tab_width(self.views.routes[tab]);
            if size > space {
                break;
            }
            space -= size;
            n += 1;
        }
        if !leaf.tabs()[..n].contains(&leaf.active()) {
            let size = tab_width(self.views.routes[&leaf.active()]);
            while n > 0 && space < size {
                n -= 1;
                space += tab_width(self.views.routes[&leaf.tabs()[n]]);
            }
            n += 1;
        }
        n
    }
}
pub(crate) fn visible_index(leaf: &Leaf, n: usize, i: usize) -> usize {
    if i + 1 == n && !leaf.tabs()[..n].contains(&leaf.active()) {
        leaf.tabs()
            .iter()
            .position(|x| *x == leaf.active())
            .unwrap()
    } else {
        i
    }
}
pub(crate) fn tab_width(route: Tab) -> f32 {
    t::space(match route {
        DESIGN => 40,
        BOARD => 39,
        THEO => 33,
        NOTES => 49,
        ROADMAP => 37,
        GUIDE => 53,
        _ => 36,
    })
}
