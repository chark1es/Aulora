use super::*;
fn group(name: &'static str, id: &'static str) -> Div {
    row()
        .h(s(8))
        .mt_3()
        .pl_2()
        .gap_2()
        .text_color(c(t::TEXT_MUTED))
        .child(icon("down").size(s(3)))
        .child(tiny(name).font_weight(weight(Weight::Semibold)))
        .child(spacer())
        .child(button(id, "plus"))
}
impl Shell {
    fn directory_item(&self, route: Tab, active: Tab, cx: &Context<Self>) -> Control {
        let name = title(route);
        let text = match route {
            INBOX => "For you, 4 items addressed to you",
            GENERAL => "general, unread",
            Tab(12) => "engineering, 2 mentions",
            THEO => "Theo Park, online, 1 direct message",
            DESIGN if self.call => "design-review, call in progress",
            Tab(14) => "studio-leads, private",
            _ => name,
        };
        let item = control(name, text)
            .aria_selected(route == active)
            .w_full()
            .justify_start()
            .h(s(8))
            .gap_3()
            .px_2()
            .font_weight(weight(Weight::Medium))
            .hover(|x| x.bg(c(t::SURFACE_2)))
            .when(route == active, selected_item)
            .when(matches!(route, GENERAL | THEO | INBOX | Tab(12)), |x| {
                x.font_weight(weight(Weight::Bold)).text_color(c(t::TEXT))
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                let m = e.modifiers();
                if m.shift || commands::primary(m) {
                    this.visit(route, false, commands::primary(m), m.shift, w, cx)
                } else {
                    this.navigate(route, w, cx)
                }
            }));
        let image = match route {
            THEO => "theo",
            Tab(15) => "mira",
            Tab(16) => "nina",
            Tab(17) => "liv",
            _ => "",
        };
        item.when(!image.is_empty(), |x| {
            x.aria_description(if image == "liv" { "idle" } else { "online" })
                .child(presence(image, 5))
        })
        .when(image.is_empty(), |x| {
            x.child(
                icon(match route {
                    INBOX => "at",
                    Tab(14) => "lock",
                    _ => "hash",
                })
                .text_color(c(t::TEXT_MUTED)),
            )
        })
        .child(name)
        .child(spacer())
        .when(route == GENERAL, |x| x.child(dot()))
        .when(route == DESIGN && self.call, |x| {
            x.child(icon("wave").text_color(c(t::SECONDARY)))
        })
        .when(matches!(route, INBOX | THEO | Tab(12)), |x| {
            x.child(
                badge(if route == INBOX {
                    "4"
                } else if route == THEO {
                    "1"
                } else {
                    "2"
                })
                .mr(-s(1)),
            )
        })
    }
    pub(crate) fn directory(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Control {
        let query = self.filter.read(cx).content.to_lowercase();
        let items = |routes: &[Tab]| {
            col().children(
                routes
                    .iter()
                    .copied()
                    .filter(|r| query.is_empty() || title(*r).to_lowercase().contains(&query))
                    .map(|r| self.directory_item(r, self.routes[&tab], cx)),
            )
        };
        col()
            .id("directory")
            .role(Role::Navigation)
            .aria_label("Conversations")
            .flex_none()
            .h_full()
            .w(px(t::DIRECTORY_WIDTH))
            .bg(c(t::SURFACE_1))
            .text_color(c(t::RAIL_TEXT))
            .child(
                div()
                    .h(s(12))
                    .p_2()
                    .border_b_1()
                    .border_color(c(t::BORDER))
                    .child(
                        row()
                            .h(s(8))
                            .px_2()
                            .gap_2()
                            .bg(c(t::BG))
                            .border_1()
                            .border_color(c(t::CONTROL))
                            .rounded(s(1))
                            .when(self.filter.focus_handle(cx).is_focused(w), |x| {
                                x.shadow(ring())
                            })
                            .child(icon("search"))
                            .child(spacer().child(self.filter.clone())),
                    ),
            )
            .child(
                col()
                    .id("conversations")
                    .overflow_y_scroll()
                    .px_2()
                    .pt_4()
                    .child(items(&[INBOX]))
                    .child(group("Channels", "Add channel"))
                    .child(items(&[
                        GENERAL,
                        Tab(11),
                        DESIGN,
                        Tab(12),
                        Tab(13),
                        Tab(14),
                    ]))
                    .child(group("Direct messages", "New direct message").mt_4())
                    .child(items(&[Tab(15), THEO, Tab(16), Tab(17)])),
            )
    }
}
