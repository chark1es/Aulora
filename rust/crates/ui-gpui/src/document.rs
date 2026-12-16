use super::*;
fn sub(text: &'static str) -> Control {
    heading(text)
        .id(text)
        .role(Role::Heading)
        .aria_label(text)
        .aria_level(2)
        .text_size(fs(FontSize::Sub))
        .line_height(px(28.))
        .mt_5()
        .mb_3()
}
fn table() -> Control {
    col()
        .id("milestones")
        .role(Role::Table)
        .aria_label("Launch milestones")
        .aria_row_count(4)
        .aria_column_count(3)
        .children(
            [
                ("Deliverable", "Owner", "Target date", ""),
                ("Offline maps beta", "Theo", "Jul 12", "theo"),
                ("Field guide redesign", "Mira", "Aug 6", "mira"),
                ("Route sharing", "Eli", "Sep 15", "eli"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, owner, date, image))| {
                let header = image.is_empty();
                let cell = |element: Div, j: usize, label: &'static str| {
                    element
                        .id(("cell", j))
                        .role(if header {
                            Role::ColumnHeader
                        } else {
                            Role::Cell
                        })
                        .aria_label(label)
                        .aria_row_index(i)
                        .aria_column_index(j)
                };
                row()
                    .id(name)
                    .role(Role::Row)
                    .aria_row_index(i)
                    .h(s(10))
                    .px_3()
                    .border_b_1()
                    .border_color(c(t::RULE))
                    .when(header, |x| {
                        x.bg(c(t::SHADE))
                            .h(s(9))
                            .text_size(fs(FontSize::Tiny))
                            .text_color(c(t::INK_MUTED))
                            .font_weight(weight(Weight::Semibold))
                    })
                    .child(cell(div().flex_1().child(name), 0, name))
                    .child(cell(
                        row()
                            .w(relative(0.27))
                            .gap_2()
                            .when(!header, |x| x.child(avatar(image, 5)))
                            .child(owner),
                        1,
                        owner,
                    ))
                    .child(cell(label(date).w(relative(0.23)), 2, date))
            }),
        )
}
fn task(done: bool, text: &'static str) -> Control {
    row()
        .id(text)
        .stable(text)
        .role(Role::CheckBox)
        .aria_label(text)
        .aria_toggled(if done { Toggled::True } else { Toggled::False })
        .a11y_synthetic_children(disable)
        .gap_2()
        .mb_2()
        .child(
            row()
                .size(s(4))
                .rounded(s(1))
                .border_1()
                .border_color(c(t::INK_MUTED))
                .when(done, |x| {
                    x.bg(c(t::EDITOR))
                        .child(icon("check").text_color(c(t::PAPER)))
                }),
        )
        .child(text)
}
fn disable(builder: &mut A11ySubtreeBuilder) {
    let node = builder.parent_node();
    node.set_disabled();
    // GPUI's debug JSON omits AccessKit's disabled flag.
    #[cfg(test)]
    if node.is_disabled() {
        mirror_id(node);
        node.set_role_description("disabled");
    }
}
fn toolbar() -> Control {
    row()
        .id("formatting")
        .role(Role::Toolbar)
        .aria_label("Document formatting")
        .h(s(11))
        .px_3()
        .gap_1()
        .flex_none()
        .border_b_1()
        .border_color(c(t::BORDER))
        .overflow_hidden()
        .children(
            [
                ("Undo", "undo"),
                ("Redo", "redo"),
                ("Normal text", "down"),
                ("Bold", "bold"),
                ("Italic", "italic"),
                ("Underline", "under"),
                ("Link", "link"),
                ("Align left", "align"),
                ("List", "list"),
                ("Read only", "lock"),
            ]
            .map(|(name, glyph)| {
                let pressed = matches!(glyph, "bold" | "align");
                row()
                    .id(name)
                    .stable(name)
                    .role(if glyph == "lock" {
                        Role::Status
                    } else {
                        Role::Button
                    })
                    .aria_label(name)
                    .when(
                        matches!(glyph, "bold" | "italic" | "under" | "align" | "list"),
                        |x| {
                            x.aria_toggled(if pressed {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                        },
                    )
                    .when(glyph != "lock", |x| {
                        x.a11y_synthetic_children(move |builder| {
                            disable(builder);
                            if glyph == "down" {
                                let node = builder.parent_node();
                                node.set_has_popup(accesskit::HasPopup::Menu);
                                #[cfg(test)]
                                if node.has_popup() == Some(accesskit::HasPopup::Menu) {
                                    node.set_role_description("disabled-popup");
                                }
                            }
                        })
                    })
                    .h(s(6))
                    .min_w(s(6))
                    .justify_center()
                    .rounded(s(1))
                    .gap_1()
                    .when(glyph == "down", |x| x.child(tiny(name)))
                    .when(pressed, |x| {
                        x.bg(c(t::SURFACE_3)).text_color(c(t::ACCENT_TEXT))
                    })
                    .child(icon(glyph))
                    .when(glyph == "lock", |x| x.ml_auto().child(tiny(name)))
            }),
        )
}
impl Shell {
    pub(super) fn document(&self, _: &Context<Self>) -> Div {
        let text = "This quarter, we’re taking Ridgeline off the grid. Hikers should be able to plan a route, save a map, and find their way back without a signal.";
        let phrase = "plan a route, save a map, and find their way back";
        let start = text.find(phrase).unwrap();
        let paragraph = StyledText::new(text).with_highlights([(
            start..start + phrase.len(),
            HighlightStyle {
                background_color: Some(c(t::HIGHLIGHT).into()),
                ..Default::default()
            },
        )]);
        col()
            .flex_1()
            .min_h_0()
            .bg(c(t::SURFACE_1))
            .text_color(c(t::TEXT_MUTED))
            .child(
                row()
                    .h(s(14))
                    .flex_none()
                    .px_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(c(t::BORDER))
                    .child(icon("storage").size(s(5)))
                    .child("Drive")
                    .child(icon("right"))
                    .child(bold("Q3 roadmap").text_color(c(t::TEXT)))
                    .child(spacer())
                    .child(portraits(&["nina", "mira"], 6))
                    .child(button("Comments", "comment"))
                    .child(
                        control("share", "Share")
                            .hover(|x| x.bg(c(t::ACCENT_SOFT)).text_color(c(t::ACCENT_TEXT)))
                            .gap_2()
                            .px_3()
                            .h(s(9))
                            .bg(c(t::SURFACE_3))
                            .rounded_lg()
                            .text_color(c(t::TEXT))
                            .child(icon("lock"))
                            .child(bold("Share")),
                    )
                    .child(button("Document options", "more")),
            )
            .child(toolbar())
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .bg(c(t::SURFACE_2))
                    .id("page-scroll")
                    .track_scroll(&self.document_scroll)
                    .overflow_y_scroll()
                    .px_5()
                    .pt_5()
                    .child(
                        col()
                            .id("paper")
                            .stable("paper")
                            .role(Role::Article)
                            .aria_label("Q3 roadmap, read only")
                            .aria_description(text)
                            .track_focus(&self.paper)
                            .flex_none()
                            .w_full()
                            .bg(c(t::PAPER))
                            .text_color(c(t::INK))
                            .shadow(elevation())
                            .rounded(s(1))
                            .border_2()
                            .border_color(c(t::PAPER))
                            .focus(|x| {
                                x.shadow(vec![
                                    BoxShadow::new(px(0.), px(0.), c(t::PAPER_FOCUS).into())
                                        .spread_radius(px(4.))
                                        .inset(),
                                ])
                            })
                            .px(px(30.))
                            .pt(px(26.))
                            .pb_8()
                            .child(art("valley").w_full().h(px(115.)).rounded(s(1)))
                            .child(
                                heading("Q3 roadmap")
                                    .id("title")
                                    .role(Role::Heading)
                                    .aria_label("Q3 roadmap")
                                    .aria_level(1)
                                    .mt_5()
                                    .text_size(fs(FontSize::Title))
                                    .line_height(px(44.)),
                            )
                            .child(
                                row()
                                    .mt_1()
                                    .mb_4()
                                    .gap_2()
                                    .text_color(c(t::INK_MUTED))
                                    .child(avatar("nina", 5))
                                    .child(tiny("Nina Vale"))
                                    .child(div().mx_2().w(px(1.)).h(s(4)).bg(c(t::RULE)))
                                    .child(tiny("July – September 2026")),
                            )
                            .child(
                                div()
                                    .relative()
                                    .line_height(px(21.))
                                    .child(paragraph)
                                    .child(
                                        row()
                                            .absolute()
                                            .left(-s(7))
                                            .top_5()
                                            .size(s(5))
                                            .justify_center()
                                            .rounded(s(1))
                                            .bg(c(t::HIGHLIGHT))
                                            .child(icon("comment").text_color(c(t::INK))),
                                    ),
                            )
                            .child(sub("Launch milestones"))
                            .child(table())
                            .child(sub("Before the field trip"))
                            .child(task(true, "Confirm the test route with our trail guides"))
                            .child(task(
                                false,
                                "Download the full map pack on both mobile platforms",
                            )),
                    ),
            )
            .child(
                row()
                    .h(s(8))
                    .flex_none()
                    .px_4()
                    .gap_2()
                    .child(icon("cloud").text_color(c(t::SECONDARY)))
                    .child(tiny("Saved to Drive"))
                    .child(spacer())
                    .child(tiny("Page 1 of 1"))
                    .child(button("Zoom out", "minus"))
                    .child(tiny("100%"))
                    .child(button("Zoom in", "plus")),
            )
    }
}
