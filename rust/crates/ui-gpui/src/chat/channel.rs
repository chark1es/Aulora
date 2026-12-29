use super::*;

mod local;

/// The box around the composer, and around an edit above it.
pub(super) fn composer_frame(colors: Colors, id: &'static str, focused: bool) -> Control {
    col()
        .id(id)
        .flex_none()
        .mx_6()
        .mb_4()
        .pl_4()
        .pr_3()
        .py_2()
        .gap_2()
        .bg(c(colors.surface_2))
        .rounded(s(2))
        .border_1()
        .border_color(c(colors.control))
        .when(focused, |x| {
            x.border_color(c(colors.focus)).shadow(vec![
                BoxShadow::new(px(0.), px(0.), c(colors.focus).into()).spread_radius(px(1.)),
            ])
        })
}

impl Shell {
    fn directory_toggle(&self, tab: Tab, dock: bool, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let visible = if dock {
            !self.views.hidden.contains(&tab)
        } else {
            self.directory_overlay == Some(tab)
        };

        control(colors, "Toggle conversations", "Toggle conversations")
            .stable(view_id(tab, "Toggle conversations"))
            .size(s(7))
            .hover(|x| x.bg(c(colors.surface_3)).text_color(c(colors.text)))
            .when(visible, |x| x.text_color(c(colors.text)))
            .child(icon(colors, "side").size(s(5)))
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
        let colors = self.colors();
        let route = self.views.routes[&tab];
        let in_call = route == DESIGN && self.call_state(cx).active;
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
            .border_b_1()
            .border_color(c(colors.border))
            .text_color(c(colors.text_muted))
            .when(in_call, |x| x.bg(c(colors.call)))
            .child(self.directory_toggle(tab, dock, cx))
            .child(
                channel_title(id, navigation::title(route))
                    .stable(view_id(tab, id))
                    .text_color(c(colors.text))
                    .when(in_call, |x| {
                        x.absolute().size(px(1.)).overflow_hidden().opacity(0.)
                    }),
            )
            .when(in_call, |x| {
                x.child(
                    label("In a call with Mira and Theo")
                        .text_color(c(colors.secondary_text))
                        .font_weight(weight(Weight::Semibold)),
                )
            })
    }
    fn typing_status(&self, tab: Tab) -> Div {
        let colors = self.colors();
        let announcement = "Mira Solen, Looks good!";
        row()
            .h(s(8))
            .px_6()
            .flex_none()
            .gap_2()
            .text_color(c(colors.text_muted))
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
            .child(tiny("Mira is typing…"))
    }
    fn composer(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let input = self.editor(tab);
        let handle = input.focus_handle(cx);
        composer_frame(colors, "composer", handle.is_focused(w))
            // Mouse only: the field in it takes the keyboard itself.
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&handle, cx))
            .when(self.can_send(tab), |x| {
                x.on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                    // Enter on a button in the composer is that button's.
                    if e.keystroke.key == "enter"
                        && !e.keystroke.modifiers.shift
                        && this.editor(tab).focus_handle(cx).is_focused(w)
                    {
                        this.send_message(tab, cx);
                    }
                }))
            })
            .when_some(
                self.views
                    .replies
                    .get(&self.views.editors[&tab].draft)
                    .cloned(),
                |x, quote| {
                    let excerpt = quote.trim_start_matches("> ").trim_end();
                    x.child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(c(colors.rail_text))
                                    .child(format!("Replying to {excerpt}")),
                            )
                            .child(
                                button(colors, "Cancel reply", "x")
                                    .stable(view_id(tab, "Cancel reply"))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.set_reply(tab, None, cx);
                                        w.focus(&s.editor(tab).focus_handle(cx), cx);
                                    })),
                            ),
                    )
                },
            )
            .child(input::themed(input, colors, cx))
            .child(self.send_controls(tab, cx))
    }
    fn send_controls(&self, tab: Tab, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let input = self.editor(tab);
        row()
            .ml(-s(1))
            .gap_1()
            .text_color(c(colors.rail_text))
            .when(self.views.routes[&tab] == DESIGN, |x| {
                x.child(self.opener(
                    button(colors, "Add to message", "plus").stable(view_id(tab, "Add to message")),
                    Menu::Compose(tab),
                    cx,
                ))
            })
            .when(self.live.is_none(), |x| {
                x.child(tiny("Session only").ml_1().text_color(c(colors.text_muted)))
            })
            .child(spacer())
            .child(
                if !self.can_send(tab)
                    || input.read(cx).content.trim().is_empty()
                    || self.live_denied()
                {
                    disabled_button(colors, view_id(tab, "Send"), "Send", "send")
                } else {
                    button(colors, "Send", "send")
                        .stable(view_id(tab, "Send"))
                        .on_click(cx.listener(move |this, _, _, cx| this.send_message(tab, cx)))
                },
            )
    }
    pub(crate) fn chat(&self, tab: Tab, dock: bool, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let shell = cx.entity();
        let route = self.views.routes[&tab];
        let chat = col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(c(colors.chat))
            .child(self.channel_header(tab, dock, cx));
        if route != DESIGN && route != INBOX {
            return chat
                .children(self.find_bar(tab, cx))
                .child(self.local_messages(tab, cx))
                .children(self.edit_panel(tab, w, cx))
                .child(self.composer(tab, w, cx));
        }
        if route != DESIGN {
            return chat.child(self.preview(tab, cx));
        }
        chat.children(self.find_bar(tab, cx))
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
            .children(self.edit_panel(tab, w, cx))
            .child(self.composer(tab, w, cx))
    }
}
