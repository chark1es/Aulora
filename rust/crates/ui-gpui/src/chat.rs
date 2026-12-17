use super::*;

const PEOPLE: [(&str, &str); 4] = [
    ("mira", "Mira Solen"),
    ("theo", "Theo Park"),
    ("eli", "Eli Rowan"),
    ("nina", "Nina Vale"),
];
const HISTORY: [&str; 5] = [
    "Looks good!",
    "I updated the route labels and moved the legend below the map.",
    "The elevation profile is easier to follow now. The little switchbacks above the lake are still hard to read on a phone, especially in bright sunlight.",
    "Can we make one more pass at the trailhead signs?",
    "Let’s check the northern loop with the guides. We should pack spare batteries and a paper copy of the chart. I’ll take a route recording for the elevation comparison and share it after the hike.",
];
const TODAY: [(&str, &str); 4] = [
    (
        "10:14 AM",
        "The new field guide is ready! I used the cover palette for the maps.",
    ),
    (
        "10:24 AM",
        "The contour lines are much easier to read now. Can we test the offline maps on the July field trip?",
    ),
    (
        "10:26 AM",
        "Yes, let’s move the beta up a week. @Nina could you update the roadmap while we’re on the call?",
    ),
    (
        "10:28 AM",
        "Done! July 12 gives us six days to test before we head out.",
    ),
];
pub(super) struct Message {
    id: usize,
    author: usize,
    time: SharedString,
    body: &'static str,
    attachment: bool,
    reactions: bool,
}
pub(super) fn fixture() -> Vec<Message> {
    let mut seed = 0xA010_2026u32;
    let mut messages = Vec::with_capacity(1000);
    for i in 0..996 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        messages.push(Message {
            id: i,
            author: (seed >> 30) as usize,
            time: format!("June {} · {:02}:{:02}", 3 + i / 48, i % 48 / 2, i % 2 * 30).into(),
            body: HISTORY[seed as usize % HISTORY.len()],
            attachment: seed.is_multiple_of(23),
            reactions: seed.is_multiple_of(7),
        });
    }
    for (author, (time, body)) in TODAY.into_iter().enumerate() {
        messages.push(Message {
            id: 996 + author,
            author,
            time: time.into(),
            body,
            attachment: author == 0,
            reactions: author == 0 || author == 3,
        });
    }
    messages
}
fn rule(new: bool) -> Div {
    let line = || {
        spacer()
            .h(px(1.))
            .bg(c(if new { t::ACCENT } else { t::BORDER }))
    };
    row()
        .h(s(4))
        .when(!new, |x| x.mt_4().mb_1())
        .px_6()
        .gap_3()
        .text_color(c(if new { t::ACCENT } else { t::TEXT_MUTED }))
        .child(line())
        .child(
            tiny(if new { "New" } else { "Today, June 24" })
                .when(new, |x| x.font_weight(weight(Weight::Semibold))),
        )
        .when(!new, |x| x.child(line()))
}
fn reaction(i: usize, name: &'static str, count: &'static str) -> Control {
    let pressed = name == "heart";
    let spoken = match name {
        "heart" => "Heart, 6, including you",
        "flame" => "Flame, 3",
        _ => "Eyes, 2",
    };
    control(name, spoken)
        .stable(format!("row.{i}.{name}"))
        .aria_toggled(if pressed {
            Toggled::True
        } else {
            Toggled::False
        })
        .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
        .h(s(7))
        .rounded(s(2))
        .px_2()
        .gap_1()
        .border_color(c(t::BORDER))
        .text_color(c(t::RAIL_TEXT))
        .font_weight(weight(Weight::Semibold))
        .when(pressed, |x| {
            x.bg(c(t::SURFACE_3))
                .border_color(c(t::TEXT_MUTED))
                .text_color(c(t::TEXT))
        })
        .child(art(name).size(s(4)))
        .child(tiny(count))
}
fn attachment(i: usize) -> Control {
    control("guide", "Download Ridgeline field guide.pdf")
        .stable(format!("row.{i}.guide"))
        .hover(|x| x.bg(c(t::SHADE)))
        .h(s(16))
        .w_full()
        .max_w(px(344.))
        .mt_2()
        .px_2()
        .gap_3()
        .rounded(s(1))
        .border_0()
        .bg(c(t::PAPER))
        .text_color(c(t::INK))
        .child(art("valley").w(s(10)).h(s(12)).rounded(s(1)))
        .child(
            col()
                .child(label("Ridgeline field guide.pdf").font_weight(weight(Weight::Semibold)))
                .child(tiny("PDF, 4.8 MB").text_color(c(t::INK_MUTED))),
        )
        .child(spacer())
        .child(icon("download").mr_2().text_color(c(t::INK)))
        .child(thread::fold(t::CHAT, 3))
}
fn actions(i: usize) -> Div {
    row()
        .absolute()
        .right_0()
        .when(i != 997, |x| x.top_0())
        .when(i == 997, |x| x.bottom(s(8)))
        .bg(c(t::SURFACE_3))
        .when(i != 997, |x| x.rounded_bl(s(1)))
        .when(i == 997, |x| x.rounded_l(s(1)))
        .child(strip_button(i, "React", "react"))
        .child(strip_button(i, "Reply", "reply"))
        .child(strip_button(i, "More actions", "more"))
}
fn strip_button(i: usize, name: &'static str, glyph: &str) -> Control {
    // The strip is surface 3, so the generic surface 3 hover would vanish.
    tinted_button(name, glyph, t::SURFACE_2)
        .stable(format!("row.{i}.{name}"))
        .rounded_none()
}

impl Shell {
    pub(super) fn reader_message(&mut self, incoming: bool, cx: &mut Context<Self>) {
        let (flag, index, msg) = if incoming {
            (
                &mut self.incoming,
                self.messages.len(),
                Message {
                    id: 1000,
                    author: 0,
                    time: "10:29 AM".into(),
                    body: "Looks good!",
                    attachment: false,
                    reactions: false,
                },
            )
        } else {
            (
                &mut self.prepended,
                0,
                Message {
                    id: 1001,
                    author: 1,
                    time: "June 2 · 23:30".into(),
                    body: "Earlier trail notes.",
                    attachment: false,
                    reactions: false,
                },
            )
        };
        if *flag {
            return;
        }
        *flag = true;
        let handle = cx.focus_handle().tab_stop(true);
        self.timeline
            .splice_focusable(index..index, [Some(handle.clone())]);
        self.messages.insert(index, msg);
        self.rows.insert(index, handle);
        cx.notify();
    }
    fn message_text(msg: &Message) -> StyledText {
        StyledText::new(msg.body).with_highlights(msg.body.match_indices("@Nina").map(
            |(start, name)| {
                (
                    start..start + name.len(),
                    HighlightStyle {
                        color: Some(c(t::TEXT).into()),
                        background_color: Some(c(t::SURFACE_3).into()),
                        font_weight: Some(weight(Weight::Semibold)),
                        ..Default::default()
                    },
                )
            },
        ))
    }
    fn reactions(msg: &Message) -> Div {
        let i = msg.id;
        row()
            .mt_1()
            .gap_2()
            .when(msg.attachment, |x| {
                x.child(reaction(i, "heart", "6"))
                    .child(reaction(i, "flame", "3"))
            })
            .when(!msg.attachment, |x| x.child(reaction(i, "eyes", "2")))
            .child(button("Add reaction", "react").stable(format!("row.{i}.Add reaction")))
    }
    fn replies(i: usize) -> Control {
        control("replies", "4 replies")
            .stable(format!("row.{i}.replies"))
            .mt_1()
            .ml(-s(2))
            .px_2()
            .hover(|x| x.bg(c(t::SURFACE_3)))
            .justify_start()
            .h(s(7))
            .gap_2()
            .text_color(c(t::TEXT))
            .child(tiny("4 replies").font_weight(weight(Weight::Semibold)))
            .child(
                tiny("from Theo, Nina and Liv")
                    .font_weight(weight(Weight::Medium))
                    .text_color(c(t::RAIL_TEXT)),
            )
            .child(tiny("Last reply 10:22 AM").text_color(c(t::TEXT_MUTED)))
    }
    fn thread_tick(&self) -> Control {
        let anchor = self.anchor_focus.clone();
        control("tick", "Go to comment in Q3 roadmap")
            .track_focus(&self.tick_focus)
            .absolute()
            .left(-s(27))
            .top_0()
            .size(s(6))
            .border_0()
            .child(
                div()
                    .size(s(2))
                    .rounded_full()
                    .border_2()
                    .border_color(c(t::THREAD)),
            )
            .child(self.tick.marker())
            .on_click(move |_, w, cx| w.focus(&anchor, cx))
    }
    fn message_content(&self, msg: &Message) -> Div {
        let i = msg.id;
        let (image, name) = PEOPLE[msg.author];
        div()
            .flex()
            .px_6()
            .py_3()
            .when(i == 999, |x| x.pb_5())
            .gap_3()
            .child(
                tiny(if (996..=1000).contains(&i) {
                    &msg.time[..5]
                } else {
                    &msg.time[msg.time.len() - 5..]
                })
                .w(s(6))
                .flex_none()
                .line_height(s(5))
                .text_right()
                .text_color(c(t::TEXT_MUTED)),
            )
            .child(avatar(image, 9))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        row().gap_2().child(
                            label(name)
                                .line_height(s(5))
                                .font_weight(weight(Weight::Semibold)),
                        ),
                    )
                    .child(
                        div()
                            .text_size(fs(FontSize::Copy))
                            .line_height(px(t::COPY_LINE))
                            .when(i != 997, |x| x.child(Self::message_text(msg)))
                            .when(i == 997, |x| {
                                x.child("The contour lines are much easier to read now.")
                                    .child(
                                    div()
                                        .relative()
                                        .mt_2()
                                        .child(
                                            tiny("10:25")
                                                .absolute()
                                                .left(-s(22))
                                                .text_color(c(t::TEXT_MUTED)),
                                        )
                                        .child(self.thread_tick())
                                        .child(
                                            "Can we test the offline maps on the July field trip?",
                                        ),
                                )
                            }),
                    )
                    .when(msg.attachment, |x| x.child(attachment(i)))
                    .when(msg.reactions, |x| x.child(Self::reactions(msg)))
                    .when(msg.attachment, |x| x.child(Self::replies(i))),
            )
    }

    fn message_row(&self, index: usize) -> Control {
        let msg = &self.messages[index];
        let i = msg.id;
        let (_, name) = PEOPLE[msg.author];
        let handle = &self.rows[index];
        let rows = self.timeline.clone();
        let prev = index.checked_sub(1).map(|n| self.rows[n].clone());
        let next = self.rows.get(index + 1).cloned();
        col()
            .id(("message", i))
            .stable(format!("row.{i}"))
            .track_focus(handle)
            .role(Role::ListItem)
            .aria_label(format!("{name}, {}. {}", msg.time, msg.body))
            .aria_size_of_set(self.messages.len())
            .aria_position_in_set(index + 1)
            .w_full()
            .on_key_down(move |e, w, cx| {
                let target = match e.keystroke.key.as_str() {
                    "up" => prev.as_ref().map(|h| (index - 1, h)),
                    "down" => next.as_ref().map(|h| (index + 1, h)),
                    _ => None,
                };
                if let Some((j, h)) = target {
                    rows.scroll_to_reveal_item(j);
                    w.focus(h, cx);
                    w.refresh();
                    cx.stop_propagation()
                }
            })
            .when(i == 996 || i == 999, |x| x.child(rule(i == 999)))
    }
    fn message(&self, index: usize, w: &Window, cx: &App) -> Control {
        let msg = &self.messages[index];
        let i = msg.id;
        let handle = &self.rows[index];
        let focused = handle.contains_focused(w, cx);
        let ring = handle.is_focused(w) && w.last_input_was_keyboard();
        self.message_row(index).child(
            div()
                .relative()
                .group("message")
                .hover(|x| x.bg(c(t::SURFACE_2)))
                .when(focused, |x| x.bg(c(t::SURFACE_2)))
                .when(ring, |x| {
                    x.shadow(vec![
                        BoxShadow::new(px(0.), px(0.), c(t::FOCUS).into())
                            .spread_radius(px(2.))
                            .inset(),
                    ])
                })
                .child(self.message_content(msg))
                .child(actions(i).when(!focused, |x| {
                    x.opacity(0.).group_hover("message", |x| x.opacity(1.))
                })),
        )
    }

    fn channel_header(&self, tab: Tab, dock: bool, cx: &Context<Self>) -> Div {
        let route = self.routes[&tab];
        let visible = if dock {
            !self.hidden.contains(&tab)
        } else {
            self.directory_overlay == Some(tab)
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
            .child(
                control("Toggle conversations", "Toggle conversations")
                    .size(s(7))
                    .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
                    .when(visible, |x| x.text_color(c(t::TEXT)))
                    .child(icon("side").size(s(5)))
                    .track_focus(&self.toggles[&tab])
                    .aria_expanded(visible)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if dock {
                            if !this.hidden.remove(&tab) {
                                this.hidden.insert(tab);
                            }
                        } else if visible {
                            this.directory_overlay = None
                        } else {
                            this.directory_overlay = Some(tab);
                            w.focus(&this.filter.focus_handle(cx), cx)
                        }
                        cx.notify();
                    })),
            )
            .child(icon("hash").size(s(5)))
            .child(
                channel_title(
                    if route == DESIGN {
                        "heading.design"
                    } else {
                        "heading.general"
                    },
                    navigation::title(route),
                )
                .text_color(c(t::TEXT)),
            )
            .child(button("Channel details", "down"))
            .child(
                row()
                    .ml_auto()
                    .gap_1()
                    .child(
                        control("members", "12 members")
                            .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
                            .h(s(7))
                            .px_2()
                            .gap_1()
                            .text_size(fs(FontSize::Tiny))
                            .child(icon("people"))
                            .child("12"),
                    )
                    .child(button("Pinned messages", "pin"))
                    .child(button("Search messages", "search").on_click(
                        cx.listener(|this, _, w, cx| w.focus(&this.search.focus_handle(cx), cx)),
                    ))
                    .child(button("Channel actions", "more")),
            )
    }
    fn call_banner(cx: &Context<Self>) -> Div {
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
            .child(bold("Mira").text_color(c(t::TEXT)))
            .child(icon("wave").text_color(c(t::SECONDARY)))
            .child("and Theo")
            .child(label("12:48").ml_2())
            .child(spacer())
            .child(
                control("leave", "Leave call")
                    .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
                    .font_weight(weight(Weight::Semibold))
                    .h(s(7))
                    .px_3()
                    .border_color(c(t::SECONDARY))
                    .child("Leave call")
                    .on_click(cx.listener(Self::leave_call)),
            )
    }
    fn typing_status(&self) -> Div {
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
                    .stable("incoming")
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
            .child(input.clone())
            .child(
                row()
                    .ml(-s(1))
                    .gap_1()
                    .text_color(c(t::RAIL_TEXT))
                    .child(self.opener(button("Add to message", "plus"), Menu::Compose, cx))
                    .child(button("Format", "type"))
                    .child(button("Emoji", "smile"))
                    .child(button("Mention", "at"))
                    .child(spacer())
                    .child(button("Send", "send")),
            )
    }
    pub(super) fn chat(&self, tab: Tab, dock: bool, w: &Window, cx: &Context<Self>) -> Div {
        let shell = cx.entity();
        let route = self.routes[&tab];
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
        chat.when(self.call, |x| x.child(Self::call_banner(cx)))
            .child(
                col()
                    .id("timeline")
                    .role(Role::List)
                    .aria_label("Design messages")
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(self.timeline.clone(), move |i, w, cx| {
                            shell.read(cx).message(i, w, cx).into_any()
                        })
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    ),
            )
            .child(self.typing_status())
            .child(self.composer(tab, w, cx))
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn fixture_digest() {
    use sha2::{Digest, Sha256};
    let mut sha = Sha256::new();
    for msg in fixture() {
        sha.update(format!(
            "{}\t{}\t{}\t{}\t{}\n",
            PEOPLE[msg.author].1, msg.time, msg.body, msg.attachment, msg.reactions
        ));
    }
    let digest = sha
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(digest, include_str!("../fixtures/messages.sha256").trim());
}
