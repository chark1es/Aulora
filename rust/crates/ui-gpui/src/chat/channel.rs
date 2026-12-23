use super::*;
impl Shell {
    fn directory_toggle(&self, tab: Tab, dock: bool, cx: &Context<Self>) -> Control {
        let visible = if dock {
            !self.views.hidden.contains(&tab)
        } else {
            self.directory_overlay == Some(tab)
        };

        control("Toggle conversations", "Toggle conversations")
            .stable(view_id(tab, "Toggle conversations"))
            .size(s(7))
            .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
            .when(visible, |x| x.text_color(c(t::TEXT)))
            .child(icon("side").size(s(5)))
            .track_focus(&self.views.toggles[&tab])
            .aria_expanded(visible)
            .on_click(cx.listener(move |this, _, w, cx| {
                if dock {
                    if !this.views.hidden.remove(&tab) {
                        this.views.hidden.insert(tab);
                    }
                } else if visible {
                    this.directory_overlay = None
                } else {
                    this.directory_overlay = Some(tab);
                    w.focus(&this.views.filters[&tab].focus_handle(cx), cx)
                }
                cx.notify();
            }))
    }
    fn channel_header(&self, tab: Tab, dock: bool, cx: &Context<Self>) -> Div {
        let route = self.views.routes[&tab];
        let id = if route == DESIGN {
            "heading.design"
        } else {
            "heading.general"
        };
        row()
            .h(s(12))
            .flex_none()
            .pl_4()
            .pr_3()
            .gap_2()
            .text_color(c(t::TEXT_MUTED))
            .border_b_1()
            .border_color(c(t::BORDER))
            .child(self.directory_toggle(tab, dock, cx))
            .child(icon("hash").size(s(5)))
            .child(
                channel_title(id, navigation::title(route))
                    .stable(view_id(tab, id))
                    .text_color(c(t::TEXT)),
            )
            .child(button("Channel details", "down").stable(view_id(tab, "Channel details")))
            .child(Self::channel_actions(tab, cx))
    }
    fn channel_actions(tab: Tab, cx: &Context<Self>) -> Div {
        row()
            .ml_auto()
            .gap_1()
            .child(
                control("members", "12 members")
                    .stable(view_id(tab, "members"))
                    .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
                    .h(s(7))
                    .px_2()
                    .gap_1()
                    .text_size(fs(FontSize::Tiny))
                    .child(icon("people"))
                    .child("12"),
            )
            .child(button("Pinned messages", "pin").stable(view_id(tab, "Pinned messages")))
            .child(
                button("Search messages", "search")
                    .stable(view_id(tab, "Search messages"))
                    .on_click(
                        cx.listener(|this, _, w, cx| w.focus(&this.search.focus_handle(cx), cx)),
                    ),
            )
            .child(button("Channel actions", "more").stable(view_id(tab, "Channel actions")))
    }
    fn call_banner(tab: Tab, cx: &Context<Self>) -> Div {
        row()
            .h(s(10))
            .flex_none()
            .pl_6()
            .pr_3()
            .gap_1()
            .bg(c(t::CALL))
            .border_b_1()
            .border_color(c(t::BORDER))
            .text_color(c(t::SECONDARY_TEXT))
            .child(label("You’re in the call").font_weight(weight(Weight::Semibold)))
            .child("with")
            .child(
                label("Mira")
                    .font_weight(weight(Weight::Semibold))
                    .text_color(c(t::TEXT)),
            )
            .child(icon("wave").text_color(c(t::SECONDARY)))
            .child("and Theo")
            .child(label("12:48").ml_2())
            .child(spacer())
            .child(
                control("leave", "Leave call")
                    .stable(view_id(tab, "leave"))
                    .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
                    .font_weight(weight(Weight::Semibold))
                    .h(s(7))
                    .px_3()
                    .border_color(c(t::SECONDARY))
                    .child("Leave call")
                    .on_click(cx.listener(Self::leave_call)),
            )
    }
    fn typing_status(&self, tab: Tab) -> Div {
        let announcement = "Mira Solen, Looks good!";
        row()
            .h(s(8))
            .px_6()
            .flex_none()
            .gap_2()
            .text_color(c(t::TEXT_MUTED))
            .child(
                div()
                    .id("incoming")
                    .stable(view_id(tab, "incoming"))
                    .role(Role::Status)
                    // UIA and AT-SPI use the label, VoiceOver uses the value.
                    .aria_label(if self.incoming { announcement } else { "" })
                    .when(self.incoming, |x| x.aria_value(announcement))
                    .a11y_synthetic_children(|builder| {
                        let node = builder.parent_node();
                        node.set_live(accesskit::Live::Polite);
                        #[cfg(test)]
                        {
                            super::mirror_id(node);
                            node.set_role_description(format!("{:?}", node.live().unwrap()));
                        }
                    })
                    .absolute()
                    .size(px(1.)),
            )
            .child(icon("more"))
            .child(tiny("Mira is typing…"))
    }
    fn composer(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Control {
        let input = self.editor(tab);
        let handle = input.focus_handle(cx);
        col()
            .id("composer")
            .flex_none()
            .mx_6()
            .mb_4()
            .pl_4()
            .pr_3()
            .py_2()
            .gap_2()
            .bg(c(t::SURFACE_2))
            .rounded(s(2))
            .border_1()
            .border_color(c(t::CONTROL))
            .when(handle.is_focused(w), |x| {
                x.border_color(c(t::FOCUS)).shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(t::FOCUS).into()).spread_radius(px(1.)),
                ])
            })
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx))
            .when(
                self.live.is_some() && self.views.routes[&tab] == DESIGN,
                |x| {
                    x.on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                        // Enter on a button in the composer is that button's.
                        if e.keystroke.key == "enter"
                            && !e.keystroke.modifiers.shift
                            && this.editor(tab).focus_handle(cx).is_focused(w)
                        {
                            this.send_design(tab, cx);
                        }
                    }))
                },
            )
            .child(input.clone())
            .child(self.send_controls(tab, cx))
    }
    fn send_controls(&self, tab: Tab, cx: &Context<Self>) -> Div {
        let input = self.editor(tab);
        row()
            .ml(-s(1))
            .gap_1()
            .text_color(c(t::RAIL_TEXT))
            .child(self.opener(
                button("Add to message", "plus").stable(view_id(tab, "Add to message")),
                Menu::Compose(tab),
                cx,
            ))
            .child(button("Format", "type").stable(view_id(tab, "Format")))
            .child(button("Emoji", "smile").stable(view_id(tab, "Emoji")))
            .child(button("Mention", "at").stable(view_id(tab, "Mention")))
            .child(spacer())
            .child(
                if input.read(cx).content.trim().is_empty() || self.live_denied() {
                    disabled_button(view_id(tab, "Send"), "Send", "send")
                } else {
                    button("Send", "send").stable(view_id(tab, "Send")).when(
                        self.live.is_some() && self.views.routes[&tab] == DESIGN,
                        |x| {
                            x.on_click(cx.listener(move |this, _, _, cx| this.send_design(tab, cx)))
                        },
                    )
                },
            )
    }
    pub(crate) fn chat(&self, tab: Tab, dock: bool, w: &Window, cx: &Context<Self>) -> Div {
        let shell = cx.entity();
        let route = self.views.routes[&tab];
        let chat = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(c(t::CHAT))
            .child(self.channel_header(tab, dock, cx));
        if route != DESIGN && route != INBOX {
            return chat.child(spacer()).child(self.composer(tab, w, cx));
        }
        if route != DESIGN {
            return chat.child(self.preview(tab));
        }
        chat.when(self.call, |x| x.child(Self::call_banner(tab, cx)))
            .child(
                col()
                    .id(("timeline", tab.0 as usize))
                    .stable(view_id(tab, "timeline"))
                    .role(Role::List)
                    .aria_label("Design messages")
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(self.views.timelines[&tab].list.clone(), move |i, w, cx| {
                            let shell = shell.read(cx);
                            shell.views.timelines[&tab].mark_drawn(w);
                            shell.message(tab, i, w, cx).into_any()
                        })
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    ),
            )
            .child(
                self.link_status()
                    .map(|x| x.child(spacer()).children(self.latest(tab, cx)))
                    .unwrap_or_else(|| self.typing_status(tab)),
            )
            .child(self.composer(tab, w, cx))
    }
}
