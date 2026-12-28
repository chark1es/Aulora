use super::*;
impl Shell {
    fn disclosure(&self, tab: Tab, name: &'static str, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let key = (tab, name);
        let expanded = !self.views.collapsed.contains(&key);
        // 01g `.group-head .listhead`: a full-width button with the shared
        // surface 3 hover; the chevron follows the label's ink.
        let toggle = control(colors, name, name)
            .stable(chat::view_id(tab, name))
            .aria_expanded(expanded)
            .group("disclosure")
            .flex_1()
            .justify_start()
            .h_full()
            .gap_2()
            .px_2()
            .hover(|x| x.bg(c(colors.surface_3)).text_color(c(colors.text)))
            .child(
                icon(colors, if expanded { "down" } else { "right" })
                    .size(s(3))
                    .text_color(c(colors.text_muted))
                    .group_hover("disclosure", |x| x.text_color(c(colors.text))),
            )
            .child(tiny(name).font_weight(weight(Weight::Semibold)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.views.collapsed.remove(&key) {
                    this.views.collapsed.insert(key);
                }
                cx.notify()
            }));
        row()
            .h(s(8))
            .mt_3()
            .text_color(c(colors.text_muted))
            .child(toggle)
    }
    fn directory_item(&self, tab: Tab, route: Tab, active: Tab, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let name = title(route);
        // The live conversation shows unread messages like general does.
        let unread = route == DESIGN && self.live_unread();
        let in_call = self.call_state(cx).active;
        let text = match route {
            INBOX => "For you, 4 items addressed to you",
            GENERAL => "general, unread",
            Tab(12) => "engineering, 2 mentions",
            Tab(15) => "Mira Solen, Online",
            THEO => "Theo Park, Online, 1 direct message",
            Tab(16) => "Nina Vale, Online",
            Tab(17) => "Liv Chen, Away",
            DESIGN if in_call => "design-review, call in progress",
            Tab(14) => "studio-leads, private",
            _ => name,
        };
        let text: SharedString = if unread {
            format!("{text}, unread").into()
        } else {
            text.into()
        };
        let item = control(colors, name, text)
            .stable(chat::view_id(tab, name))
            .aria_selected(route == active)
            .w_full()
            .justify_start()
            .h(s(8))
            .gap_3()
            .px_2()
            .font_weight(weight(Weight::Medium))
            .hover(|x| x.bg(c(colors.surface_2)))
            .when(route == active, |x| selected_item(colors, x))
            .when(
                matches!(route, GENERAL | THEO | INBOX | Tab(12)) || unread,
                |x| {
                    x.font_weight(weight(Weight::Bold))
                        .text_color(c(colors.text))
                },
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                let m = e.modifiers();
                if m.shift || commands::primary(m) {
                    this.visit(route, false, commands::primary(m), m.shift, w, cx)
                } else {
                    this.navigate(route, w, cx)
                }
            }));
        Self::decorate_item(colors, item, route, name, in_call)
    }
    fn decorate_item(
        colors: Colors,
        item: Control,
        route: Tab,
        name: &'static str,
        call: bool,
    ) -> Control {
        let image = match route {
            THEO => "theo",
            Tab(15) => "mira",
            Tab(16) => "nina",
            Tab(17) => "liv",
            _ => "",
        };
        let state = if image == "liv" {
            profile::Presence::Away
        } else {
            profile::Presence::Online
        };
        item.when(!image.is_empty(), |x| {
            x.child(presence(colors, image, 5, state))
        })
        .when(image.is_empty(), |x| {
            x.child(
                icon(
                    colors,
                    match route {
                        INBOX => "at",
                        Tab(14) => "lock",
                        _ => "hash",
                    },
                )
                .text_color(c(colors.text_muted)),
            )
        })
        .child(name)
        .child(spacer())
        .when(image == "liv", |x| x.child(label("Away")))
        .when(route == GENERAL, |x| x.child(dot(colors)))
        .when(route == DESIGN && call, |x| {
            x.child(icon(colors, "wave").text_color(c(colors.secondary)))
        })
        .when(matches!(route, INBOX | THEO | Tab(12)), |x| {
            x.child(
                badge(
                    colors,
                    if route == INBOX {
                        4
                    } else if route == THEO {
                        1
                    } else {
                        2
                    },
                )
                .mr(-s(1)),
            )
        })
    }
    fn directory_filter(&self, tab: Tab, w: &Window, cx: &App) -> Div {
        let colors = self.colors();
        div()
            .h(s(12))
            .p_2()
            .border_b_1()
            .border_color(c(colors.border))
            .child(
                row()
                    .h(s(8))
                    .px_2()
                    .gap_2()
                    .bg(c(colors.bg))
                    .border_1()
                    .border_color(c(colors.control))
                    .rounded(s(1))
                    .when(
                        self.views.filters[&tab].focus_handle(cx).is_focused(w),
                        |x| x.shadow(ring(colors)),
                    )
                    .child(spacer().child(input::themed(&self.views.filters[&tab], colors, cx))),
            )
    }
    pub(crate) fn directory(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let query = self.views.filters[&tab].read(cx).content.to_lowercase();
        let items = |routes: &[Tab]| {
            col().children(
                routes
                    .iter()
                    .copied()
                    .filter(|r| query.is_empty() || title(*r).to_lowercase().contains(&query))
                    .map(|r| self.directory_item(tab, r, self.views.routes[&tab], cx)),
            )
        };
        col()
            .id("directory")
            .role(Role::Navigation)
            .aria_label("Conversations")
            .flex_none()
            .h_full()
            .w(d(t::DIRECTORY_WIDTH))
            .bg(c(colors.surface_1))
            .text_color(c(colors.rail_text))
            .child(self.directory_filter(tab, w, cx))
            .child(
                col()
                    .id("conversations")
                    .overflow_y_scroll()
                    .px_2()
                    .pt_4()
                    .child(items(&[INBOX]))
                    .child(self.disclosure(tab, "Channels", cx))
                    .when(!self.views.collapsed.contains(&(tab, "Channels")), |x| {
                        x.child(items(&[
                            GENERAL,
                            Tab(11),
                            DESIGN,
                            Tab(12),
                            Tab(13),
                            Tab(14),
                        ]))
                    })
                    .child(self.disclosure(tab, "Direct messages", cx).mt_4())
                    .when(
                        !self.views.collapsed.contains(&(tab, "Direct messages")),
                        |x| x.child(items(&[Tab(15), THEO, Tab(16), Tab(17)])),
                    ),
            )
    }
}
