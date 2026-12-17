use super::*;

impl Shell {
    fn reorder_tab(
        &mut self,
        pane: Pane,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = e.keystroke.key.as_str();
        if !e.keystroke.modifiers.alt
            || !e.keystroke.modifiers.shift
            || !matches!(key, "left" | "right")
        {
            return;
        }
        let leaf = self.workspace.root().leaf(pane).unwrap();
        if let Some((i, &tab)) = leaf
            .tabs()
            .iter()
            .enumerate()
            .find(|(_, t)| self.tabs[t].is_focused(w) || self.closes[t].is_focused(w))
        {
            let at = if key == "left" {
                i.saturating_sub(1)
            } else {
                i + 2
            };
            self.command(Command::Move(tab, at), w, cx);
            if key == "left" {
                self.record("alt-shift-left", Point::default(), w, cx);
            }
            cx.stop_propagation();
        }
    }
    fn tab_button(&self, leaf: &Leaf, index: usize, tab: Tab, cx: &Context<Self>) -> Control {
        let focused = leaf.id == self.workspace.focused();
        let end = leaf.tabs().len();
        let active = tab == leaf.active();
        let name = title(tab);
        let glyph = match tab {
            DESIGN | GENERAL => "hash",
            BOARD => "board",
            _ => "notes",
        };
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
            .child(icon(glyph).when(active && focused, |x| x.text_color(c(t::ACCENT))))
            .child(label(name).truncate().when(!active, |x| x.max_w(px(82.))))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                this.command(Command::SelectTab(tab), w, cx);
                if tab == BOARD
                    && let Some(pos) = event.mouse_position()
                {
                    this.record("board", pos, w, cx);
                }
            }))
            .on_drag(tab, |id, _, _, cx| cx.new(|_| Drag(*id)))
    }
    fn close_button(&self, tab: Tab, active: bool, w: &Window, cx: &Context<Self>) -> Control {
        let name = title(tab);
        control("close", format!("Close {name}"))
            .stable(format!("close.{}", tab.0))
            .debug_selector(|| format!("close.{}", tab.0))
            .track_focus(&self.closes[&tab])
            .when(!active, |x| {
                x.absolute().right_1().occlude().bg(c(t::SURFACE_3))
            })
            .hover(|x| x.opacity(1.).bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
            .when(
                !active && !self.tabs[&tab].is_focused(w) && !self.closes[&tab].is_focused(w),
                |x| x.opacity(0.).group_hover("tab", |x| x.opacity(1.)),
            )
            .size(s(6))
            .child(icon("x").size(s(3)))
            .on_click(cx.listener(move |this, _, w, cx| this.command(Command::Close(tab), w, cx)))
    }
    fn tab(&self, leaf: &Leaf, index: usize, tab: Tab, w: &Window, cx: &Context<Self>) -> Control {
        let focused = leaf.id == self.workspace.focused();
        let pane = leaf.id;
        let active = tab == leaf.active();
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
            .drag_over::<Tab>(|x, _, _, _| x.border_l_2().border_color(c(t::ACCENT)))
            .on_drop(cx.listener(move |this, source: &Tab, w, cx| {
                if source.pane() == pane {
                    this.command(Command::Move(*source, index), w, cx)
                }
            }))
            .child(self.tab_button(leaf, index, tab, cx))
            .child(self.close_button(tab, active, w, cx))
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
    }
    fn strip_controls(
        &self,
        strip: Control,
        pane: Pane,
        end: usize,
        cx: &Context<Self>,
    ) -> Control {
        strip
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
    pub(crate) fn strip(&self, leaf: &Leaf, w: &Window, cx: &Context<Self>) -> Control {
        let focused = leaf.id == self.workspace.focused();
        let pane = leaf.id;
        let end = leaf.tabs().len();
        let strip = row()
            .id(("strip", pane.0 as usize))
            .role(Role::TabList)
            .key_context("TabStrip")
            .on_key_down(
                cx.listener(move |this, e: &KeyDownEvent, w, cx| this.reorder_tab(pane, e, w, cx)),
            )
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
                    .children(
                        leaf.tabs()
                            .iter()
                            .copied()
                            .enumerate()
                            .map(|(index, tab)| self.tab(leaf, index, tab, w, cx)),
                    ),
            )
            .when(self.strips[&pane].max_offset().x > px(0.), |x| {
                x.child(tiny("…").text_color(c(t::ACCENT_TEXT)))
            });
        self.strip_controls(strip, pane, end, cx)
    }
}
