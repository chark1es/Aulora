use super::*;

mod channel;
mod live;
pub(crate) use live::CANNOT_MARK;
pub(super) use live::Connection;

pub(super) fn view_id(tab: Tab, name: &'static str) -> SharedString {
    if tab == DESIGN {
        name.into()
    } else {
        format!("{name}.view.{}", tab.0).into()
    }
}

mod timeline;
use timeline::Row;
pub(super) use timeline::Timeline;

/// A message row's top and bottom padding (01g `py-3`). Landing keeps this
/// and one line of the previous message above the target row.
const ROW_PADDING: Pixels = px(12.);
/// The height of the New line and the date rule.
const RULE_HEIGHT: Pixels = px(t::space(4));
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
    body: SharedString,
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
            body: HISTORY[seed as usize % HISTORY.len()].into(),
            attachment: seed.is_multiple_of(23),
            reactions: seed.is_multiple_of(7),
        });
    }
    for (author, (time, body)) in TODAY.into_iter().enumerate() {
        messages.push(Message {
            id: 996 + author,
            author,
            time: time.into(),
            body: body.into(),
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
        .h(RULE_HEIGHT)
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
/// 01g's `.new` rule is a named separator, so readers can reach the line.
/// AccessKit, like Chromium, maps ARIA `separator` to `Splitter`. Without
/// focus or a value it reaches AT-SPI and UIA as a plain Separator.
///
/// VoiceOver announces `Splitter` as "splitter", so macOS also gets the role
/// description "separator". AT-SPI turns any role description into an
/// Extended role, and UIA already reports Separator, so other platforms
/// keep the plain role.
fn new_line(info: &Row, i: usize) -> Control {
    let line = rule(true)
        .id(("new-line", i))
        .stable(format!("{}.new", info.base))
        .role(Role::Splitter)
        .aria_label("New messages");
    #[cfg(any(test, target_os = "macos"))]
    let line = line.a11y_synthetic_children(|builder| {
        let node = builder.parent_node();
        #[cfg(test)]
        mirror_id(node);
        #[cfg(target_os = "macos")]
        node.set_role_description("separator");
        let _ = node;
    });
    line
}

/// Focus and list navigation speak a row's name, never its children, so
/// the first unseen message names the New line itself.
const NEW_PREFIX: &str = "New messages. ";
fn reaction(info: &Row, name: &'static str, count: &'static str) -> Control {
    let pressed = name == "heart";
    let spoken = match name {
        "heart" => "Heart, 6, including you",
        "flame" => "Flame, 3",
        _ => "Eyes, 2",
    };
    control(name, spoken)
        .stable(info.id(name))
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
fn attachment(info: &Row) -> Control {
    control("guide", "Download Ridgeline field guide.pdf")
        .stable(info.id("guide"))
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
fn actions(i: usize, info: &Row, more: Control) -> Div {
    row()
        .absolute()
        .right_0()
        .when(i != 997, |x| x.top_0())
        .when(i == 997, |x| x.bottom(s(8)))
        .bg(c(t::SURFACE_3))
        .when(i != 997, |x| x.rounded_bl(s(1)))
        .when(i == 997, |x| x.rounded_l(s(1)))
        .child(strip_button(info, "React", "react"))
        .child(strip_button(info, "Reply", "reply"))
        .child(more)
}
fn strip_button(info: &Row, name: &'static str, glyph: &str) -> Control {
    // The strip is surface 3, so the generic surface 3 hover would vanish.
    tinted_button(name, glyph, t::SURFACE_2)
        .stable(info.id(name))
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
                    body: "Looks good!".into(),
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
                    body: "Earlier trail notes.".into(),
                    attachment: false,
                    reactions: false,
                },
            )
        };
        if *flag {
            return;
        }
        *flag = true;
        for (&tab, timeline) in &mut self.views.timelines {
            timeline.insert(tab, index, &msg, cx);
        }
        self.messages.insert(index, msg);
        cx.notify();
    }
    fn message_text(msg: &Message) -> StyledText {
        StyledText::new(msg.body.clone()).with_highlights(msg.body.match_indices("@Nina").map(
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
    fn reactions(msg: &Message, info: &Row) -> Div {
        row()
            .mt_1()
            .gap_2()
            .when(msg.attachment, |x| {
                x.child(reaction(info, "heart", "6"))
                    .child(reaction(info, "flame", "3"))
            })
            .when(!msg.attachment, |x| x.child(reaction(info, "eyes", "2")))
            .when(msg.id != 999, |x| {
                x.child(button("Add reaction", "react").stable(info.id("Add reaction")))
            })
    }
    fn replies(info: &Row) -> Control {
        control("replies", "4 replies")
            .stable(info.id("replies"))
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
    fn thread_tick(&self, tab: Tab) -> Control {
        let shell = self.views.timelines[&tab].shell.clone();
        control("tick", "Go to comment in Q3 roadmap")
            .stable(self.views.timelines[&tab].tick_id.clone())
            .track_focus(&self.views.timelines[&tab].tick)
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
            .when(tab == DESIGN, |x| x.child(self.tick.marker()))
            .on_click(move |_, w, cx| {
                let _ = shell.update(cx, |shell, cx| shell.follow_thread(tab, w, cx));
            })
    }
    fn message_body(&self, tab: Tab, index: usize, msg: &Message) -> Div {
        let i = msg.id;
        div()
            .text_size(fs(FontSize::Copy))
            .line_height(px(t::COPY_LINE))
            .when_some(self.visible_marker(tab, index), |x, marker| {
                x.relative().child(marker)
            })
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
                            .child(self.thread_tick(tab))
                            .child("Can we test the offline maps on the July field trip?"),
                    )
            })
    }
    fn message_content(&self, tab: Tab, index: usize, info: &Row) -> Div {
        let msg = &self.messages[index];
        let i = msg.id;
        let (image, name) = PEOPLE[msg.author];
        div()
            .flex()
            .px_6()
            .py(ROW_PADDING)
            .when(i == 999, |x| x.pb_5())
            .gap_3()
            .child(
                tiny(info.timestamp.clone())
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
                        row()
                            .gap_2()
                            .child(
                                label(name)
                                    .line_height(s(5))
                                    .font_weight(weight(Weight::Semibold)),
                            )
                            .children(self.live_status(tab, index)),
                    )
                    .child(self.message_body(tab, index, msg))
                    .when(msg.attachment, |x| x.child(attachment(info)))
                    .when(msg.reactions, |x| x.child(Self::reactions(msg, info)))
                    .when(msg.attachment, |x| x.child(Self::replies(info))),
            )
    }

    fn message_row(&self, tab: Tab, index: usize) -> Control {
        let msg = &self.messages[index];
        let i = msg.id;
        let view = &self.views.timelines[&tab];
        let info = &view.rows[index];
        let shell = view.shell.clone();
        let handle = info.focus.clone();
        let new = self.reading().is_some_and(|r| r.first == Some(i));
        let label: SharedString = if i == 999 || new {
            format!("{NEW_PREFIX}{}", info.label).into()
        } else {
            info.label.clone()
        };
        col()
            .id(("message", i))
            .stable(info.base.clone())
            .track_focus(&info.focus)
            .role(Role::ListItem)
            .aria_label(label)
            .aria_size_of_set(self.messages.len())
            .aria_position_in_set(index + 1)
            .w_full()
            .on_key_down(move |e, w, cx| {
                if shell
                    .update(cx, |s, cx| s.row_key(tab, &handle, &e.keystroke, w, cx))
                    .unwrap_or(false)
                {
                    cx.stop_propagation()
                }
            })
            .when(i == 996, |x| x.child(rule(false)))
            .when(i == 999 || new, |x| x.child(new_line(info, i)))
    }
    fn message(&self, tab: Tab, index: usize, w: &Window, cx: &App) -> Control {
        let i = self.messages[index].id;
        let info = &self.views.timelines[&tab].rows[index];
        let handle = &info.focus;
        // An open message menu keeps its row's strip in view.
        let focused = handle.contains_focused(w, cx) || self.menu() == Some(Menu::Message(tab, i));
        let more = self
            .live_more_button(tab, i, info)
            .unwrap_or_else(|| strip_button(info, "More actions", "more"));
        let ring = handle.is_focused(w) && w.last_input_was_keyboard();
        self.message_row(tab, index).child(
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
                .child(self.message_content(tab, index, info))
                .child(actions(i, info, more).when(!focused, |x| {
                    x.opacity(0.).group_hover("message", |x| x.opacity(1.))
                }))
                .map(|x| self.live_alt_click(x, tab, i)),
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
