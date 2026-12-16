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
        .h(s(8))
        .px_5()
        .gap_3()
        .text_color(c(if new { t::ACCENT } else { t::TEXT_MUTED }))
        .child(line())
        .child(tiny(if new { "New" } else { "Today, June 24" }))
        .when(!new, |x| x.child(line()))
}
fn reaction(i: usize, name: &'static str, count: &'static str) -> Control {
    control(name, format!("{name}, {count}"))
        .stable(format!("row.{i}.{name}"))
        .aria_toggled(if name == "heart" {
            Toggled::True
        } else {
            Toggled::False
        })
        .hover(|x| x.border_color(c(t::ACCENT)))
        .h(s(7))
        .rounded_lg()
        .px_2()
        .gap_2()
        .border_color(c(t::BORDER))
        .bg(c(t::SURFACE_2))
        .when(name == "heart", |x| {
            x.bg(c(t::ACCENT_SOFT)).border_color(c(t::CONTROL))
        })
        .child(art(name).size(s(4)))
        .child(tiny(count))
}
fn attachment(i: usize) -> Control {
    control("guide", "Download Ridgeline field guide.pdf")
        .stable(format!("row.{i}.guide"))
        .hover(|x| x.bg(c(t::SURFACE_3)))
        .h(px(66.))
        .w_full()
        .max_w(px(344.))
        .mt_1()
        .px_3()
        .gap_3()
        .rounded_lg()
        .border_color(c(t::BORDER))
        .bg(c(t::SURFACE_2))
        .child(art("valley").w(s(10)).h(s(12)).rounded(s(1)))
        .child(
            col()
                .child(bold("Ridgeline field guide.pdf"))
                .child(tiny("PDF · 4.8 MB").text_color(c(t::TEXT_MUTED))),
        )
        .child(spacer())
        .child(icon("download"))
}
fn actions(i: usize) -> Div {
    row()
        .absolute()
        .right_4()
        .top_0()
        .p_1()
        .gap_1()
        .bg(c(t::SURFACE_2))
        .rounded_lg()
        .shadow(elevation())
        .border_1()
        .border_color(c(t::BORDER))
        .child(button("React", "react").stable(format!("row.{i}.React")))
        .child(button("Reply", "reply").stable(format!("row.{i}.Reply")))
        .child(button("Pin message", "pin").stable(format!("row.{i}.Pin message")))
        .child(button("More actions", "more").stable(format!("row.{i}.More actions")))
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
    fn message(&self, index: usize, w: &Window, cx: &App) -> Control {
        let msg = &self.messages[index];
        let i = msg.id;
        let (image, name) = PEOPLE[msg.author];
        let handle = &self.rows[index];
        let focused = handle.contains_focused(w, cx);
        let body = StyledText::new(msg.body).with_highlights(msg.body.match_indices("@Nina").map(
            |(start, name)| {
                (
                    start..start + name.len(),
                    HighlightStyle {
                        color: Some(c(t::ACCENT_TEXT).into()),
                        background_color: Some(c(t::ACCENT_SOFT).into()),
                        font_weight: Some(weight(Weight::Semibold)),
                        ..Default::default()
                    },
                )
            },
        ));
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
            .child(
                div()
                    .relative()
                    .group("message")
                    .hover(|x| x.bg(c(t::SURFACE_2)))
                    .when(focused, |x| {
                        x.bg(c(t::SURFACE_2)).shadow(vec![
                            BoxShadow::new(px(0.), px(0.), c(t::FOCUS).into())
                                .spread_radius(px(2.))
                                .inset(),
                        ])
                    })
                    .child(
                        div()
                            .flex()
                            .px_5()
                            .py_3()
                            .gap_3()
                            .child(avatar(image, 9))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        row().gap_2().child(bold(name)).child(
                                            tiny(msg.time.clone()).text_color(c(t::TEXT_MUTED)),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(fs(FontSize::Copy))
                                            .line_height(px(21.))
                                            .child(body),
                                    )
                                    .when(msg.attachment, |x| x.child(attachment(i)))
                                    .when(msg.reactions, |x| {
                                        x.child(
                                            row()
                                                .mt_1()
                                                .gap_2()
                                                .when(msg.attachment, |x| {
                                                    x.child(reaction(i, "heart", "6"))
                                                        .child(reaction(i, "flame", "3"))
                                                })
                                                .when(!msg.attachment, |x| {
                                                    x.child(reaction(i, "eyes", "2"))
                                                })
                                                .child(
                                                    button("Add reaction", "react")
                                                        .stable(format!("row.{i}.Add reaction")),
                                                ),
                                        )
                                    })
                                    .when(msg.attachment, |x| {
                                        x.child(
                                            control("replies", "4 replies")
                                                .stable(format!("row.{i}.replies"))
                                                .hover(|x| x.bg(c(t::SURFACE_3)))
                                                .justify_start()
                                                .h(s(6))
                                                .gap_2()
                                                .child(portraits(&["theo", "nina", "eli"], 5))
                                                .child(
                                                    tiny("4 replies").text_color(c(t::ACCENT_TEXT)),
                                                )
                                                .child(
                                                    tiny("Last reply at 10:22 AM")
                                                        .text_color(c(t::TEXT_MUTED)),
                                                )
                                                .child(icon("right")),
                                        )
                                    }),
                            ),
                    )
                    .child(actions(i).when(!focused, |x| {
                        x.opacity(0.).group_hover("message", |x| x.opacity(1.))
                    })),
            )
    }

    pub(super) fn chat(&self, w: &Window, cx: &Context<Self>) -> Div {
        let shell = cx.entity();
        let announcement = "Mira Solen, Looks good!";
        col()
            .flex_1()
            .min_h_0()
            .bg(c(t::CHAT))
            .child(
                row()
                    .h(s(14))
                    .flex_none()
                    .px_5()
                    .gap_2()
                    .text_color(c(t::TEXT_MUTED))
                    .border_b_1()
                    .border_color(c(t::BORDER))
                    .child(icon("hash").size(s(5)))
                    .child(channel_title("heading.design", "design-review").text_color(c(t::TEXT)))
                    .child(button("Channel details", "down"))
                    .child(spacer())
                    .child(
                        control("members", "12 members")
                            .hover(|x| x.text_color(c(t::TEXT)))
                            .gap_2()
                            .child(icon("people"))
                            .child("12"),
                    )
                    .child(button("Pinned messages", "pin"))
                    .child(button("Search messages", "search"))
                    .child(button("Channel actions", "more")),
            )
            .child(
                row()
                    .h(s(12))
                    .flex_none()
                    .mx_5()
                    .mt_3()
                    .mb_1()
                    .px_3()
                    .gap_3()
                    .rounded_lg()
                    .bg(c(t::CALL))
                    .text_color(c(t::SECONDARY_TEXT))
                    .child(icon("wave").size(s(5)).text_color(c(t::SECONDARY)))
                    .child(bold("Call in progress"))
                    .child(tiny("12:48"))
                    .child(spacer())
                    .child(portraits(&["mira", "theo", "nina"], 6))
                    .child(
                        control("join", "Join call")
                            .hover(|x| x.bg(c(t::SECONDARY_TEXT)))
                            .h(s(8))
                            .px_3()
                            .gap_2()
                            .rounded_lg()
                            .bg(c(t::SECONDARY))
                            .text_color(c(t::RAIL))
                            .child(icon("video").text_color(c(t::RAIL)))
                            .child(bold("Join call")),
                    ),
            )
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
            .child(
                row()
                    .h(s(8))
                    .px_5()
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
                                    node.set_role_description(format!(
                                        "{:?}",
                                        node.live().unwrap()
                                    ));
                                }
                            })
                            .absolute()
                            .size(px(1.)),
                    )
                    .child(icon("more"))
                    .child(tiny("Mira is typing…")),
            )
            .child(
                col()
                    .id("composer")
                    .flex_none()
                    .mx_5()
                    .mb_4()
                    .p_3()
                    .gap_3()
                    .bg(c(t::SURFACE_2))
                    .rounded(px(12.))
                    .border_2()
                    .border_color(c(t::CONTROL))
                    .when(self.input.focus_handle(cx).is_focused(w), |x| {
                        x.shadow(ring())
                    })
                    .child(self.input.clone())
                    .child(
                        row()
                            .gap_2()
                            .text_color(c(t::RAIL_TEXT))
                            .child(button("Attach", "plus"))
                            .child(div().w(px(1.)).h(s(4)).mx_2().bg(c(t::BORDER)))
                            .child(button("Format", "type"))
                            .child(button("Emoji", "smile"))
                            .child(button("Mention", "at"))
                            .child(spacer())
                            .child(button("Voice message", "mic"))
                            .child(
                                control("Send", "Send")
                                    .h(s(7))
                                    .child(icon("send"))
                                    .hover(|x| x.bg(c(t::ACCENT_TEXT)).text_color(c(t::ON_ACCENT)))
                                    .w(s(9))
                                    .rounded_lg()
                                    .bg(c(t::ACCENT_SOFT))
                                    .border_color(c(t::CONTROL))
                                    .text_color(c(t::ACCENT_TEXT)),
                            ),
                    ),
            )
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
