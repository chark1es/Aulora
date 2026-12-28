use super::*;

mod channel;
mod edit;
pub(super) use edit::{Edit, Unfinished};
mod offline;
pub(super) use offline::Reactions;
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
fn row_padding() -> Pixels {
    d(12.)
}
/// The height of the New line and the date rule.
fn rule_height() -> Pixels {
    s(4)
}
pub(super) const PEOPLE: [(&str, &str); 5] = [
    ("mira", "Mira Solen"),
    ("theo", "Theo Park"),
    ("eli", "Eli Rowan"),
    ("nina", "Nina Vale"),
    ("liv", "Liv Chen"),
];
const HISTORY: [&str; 5] = [
    "Looks good!",
    "I updated the route labels and moved the legend below the map.",
    "The elevation profile is easier to follow now. The little switchbacks above the lake are still hard to read on a phone, especially in bright sunlight.",
    "Can we make one more pass at the trailhead signs?",
    "Let’s check the northern loop with the guides. We should pack spare batteries and a paper copy of the chart. I’ll take a route recording for the elevation comparison and share it after the hike.",
];
const TODAY: [&str; 4] = ["10:14 AM", "10:24 AM", "10:26 AM", "10:28 AM"];
pub(super) struct Message {
    pub(super) id: usize,
    pub(super) author: usize,
    time: SharedString,
    pub(super) body: SharedString,
    pub(super) attachment: bool,
    reactions: bool,
}
impl Message {
    /// Names the row's height. An edit raises the revision in the list.
    fn key(&self) -> aulora_text_layout::RowKey {
        (self.id as u64).into()
    }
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
    for (author, time) in TODAY.into_iter().enumerate() {
        let (name, body) = aulora_chat::DESIGN.sample_messages()[author];
        debug_assert_eq!(name, PEOPLE[author].1);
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
/// A long conversation, as in the plan's frame budget.
pub(super) const LONG: usize = 100_000;

/// The sample conversation, repeated backwards to `count` messages of one to
/// many lines, with the same recent ones at the end.
pub(super) fn long_history(count: usize) -> Vec<Message> {
    let recent = fixture();
    let before = count.saturating_sub(recent.len());
    let mut messages: Vec<_> = (0..before)
        .map(|i| {
            let like = &recent[(i * 7 + i / 996) % 996];
            Message {
                // Above the IDs that the sample and the diagnostics use.
                id: 10_000 + i,
                author: like.author,
                time: like.time.clone(),
                body: match i % 5 {
                    0 => format!("{0} {0} {0}", like.body).into(),
                    1 => format!("{0} {0}", like.body).into(),
                    _ => like.body.clone(),
                },
                attachment: like.attachment,
                reactions: like.reactions,
            }
        })
        .collect();
    messages.extend(recent);
    messages
}
fn rule(colors: Colors, new: bool) -> Div {
    let line = || {
        spacer()
            .h(px(1.))
            .bg(c(if new { colors.accent } else { colors.border }))
    };
    row()
        .h(rule_height())
        .when(!new, |x| x.mt_4().mb_1())
        .px_6()
        .gap_3()
        .text_color(c(if new {
            colors.accent
        } else {
            colors.text_muted
        }))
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
fn new_line(colors: Colors, info: &Row, i: usize) -> Control {
    let line = rule(colors, true)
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
pub(super) const GUIDE_NAME: &str = "Ridgeline field guide.pdf";
fn attachment(colors: Colors, info: &Row, name: StyledText) -> Control {
    control(colors, "guide", "Open Ridgeline field guide.pdf")
        .stable(info.id("guide"))
        .hover(|x| x.bg(c(colors.shade)))
        .h(s(16))
        .w_full()
        .max_w(d(344.))
        .mt_2()
        .px_2()
        .gap_3()
        .rounded(s(1))
        .border_0()
        .bg(c(colors.paper))
        .text_color(c(colors.ink))
        .child(art("valley").w(s(10)).h(s(12)).rounded(s(1)))
        .child(col().child(div().child(name).font_weight(weight(Weight::Semibold))))
        .child(spacer())
        .child(thread::fold(colors, colors.chat, 3))
}
/// `split` is the fixture row with two timestamps, whose strip sits lower.
fn actions(colors: Colors, split: bool) -> Div {
    row()
        .absolute()
        .right_0()
        .when(!split, |x| x.top_0())
        .when(split, |x| x.bottom(s(8)))
        .bg(c(colors.surface_3))
        .when(!split, |x| x.rounded_bl(s(1)))
        .when(split, |x| x.rounded_l(s(1)))
}
/// Shows a strip on its row's hover or focus. It stays in the accessibility
/// tree and the Tab order while transparent.
fn discover(strip: Div, focused: bool) -> Div {
    strip.when(!focused, |x| {
        x.opacity(0.).group_hover("message", |x| x.opacity(1.))
    })
}
fn strip_button(colors: Colors, info: &Row, name: &'static str, glyph: &str) -> Control {
    strip_control(colors, info.id(name), name, glyph)
}
fn strip_control(colors: Colors, stable: SharedString, name: &'static str, glyph: &str) -> Control {
    // The strip is surface 3, so the generic surface 3 hover would vanish.
    tinted_button(colors, name, glyph, colors.surface_2)
        .stable(stable)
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
        // Its place and the new length say what else a copy lacks.
        self.lookup.dirty = true;
        cx.notify();
    }
    pub(super) fn design_len(&self) -> usize {
        self.messages.len() + self.design_tail[self.server].len()
    }

    pub(super) fn design_message(&self, index: usize) -> Option<&Message> {
        self.messages
            .get(index)
            .or_else(|| self.design_tail[self.server].get(index - self.messages.len()))
    }

    /// All Design views render the same sample history. Update only the
    /// server's edited and new local rows, including in inactive workspaces.
    pub(super) fn sync_design(&mut self, server: usize, edited: bool, cx: &App) {
        let tail = &mut self.design_tail[server];
        let history = &self.views.local_history[&(server, DESIGN)];
        // Sends only append, so compare the older rows just for an edit.
        let shown = if edited { tail.len() } else { 0 };
        let rows = tail.iter_mut().zip(history.messages()).take(shown);
        for (index, (row, sent)) in rows.enumerate() {
            if *row.body == *sent.body {
                continue;
            }
            row.body = sent.body.clone().into();
            for timeline in self.views.timelines.values_mut() {
                if timeline.server == server {
                    timeline.update(self.messages.len() + index, row);
                }
            }
        }
        for sent in history.messages().iter().skip(tail.len()) {
            let row = Message {
                // 1000 and 1001 are reserved for the reader diagnostics.
                id: 1002 + tail.len(),
                author: 2,
                body: sent.body.clone().into(),
                time: "Local".into(),
                attachment: false,
                reactions: false,
            };
            for (&tab, timeline) in &mut self.views.timelines {
                if timeline.server == server {
                    timeline.insert(tab, self.messages.len() + tail.len(), &row, cx);
                }
            }
            tail.push(row);
        }
    }

    fn message_text(&self, tab: Tab, index: usize, msg: &Message) -> StyledText {
        let colors = self.colors();
        let marks = msg.body.match_indices("@Nina").map(|(start, name)| {
            (
                start..start + name.len(),
                HighlightStyle {
                    color: Some(c(colors.text).into()),
                    background_color: Some(c(colors.surface_3).into()),
                    font_weight: Some(weight(Weight::Semibold)),
                    ..Default::default()
                },
            )
        });
        let found = self.found_ranges(tab, index, &msg.body, false);
        let text = StyledText::new(msg.body.clone());
        if found.is_empty() {
            text.with_highlights(marks)
        } else if !msg.body.contains("@Nina") {
            text.with_highlights(found)
        } else {
            text.with_highlights(lookup::layered(&marks.collect::<Vec<_>>(), &found))
        }
    }
    fn thread_tick(&self, tab: Tab) -> Control {
        let colors = self.colors();
        let shell = self.views.timelines[&tab].shell.clone();
        control(colors, "tick", "Go to comment in Q3 roadmap")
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
                    .border_color(c(colors.thread)),
            )
            .when(tab == DESIGN, |x| x.child(self.tick.marker()))
            .on_click(move |_, w, cx| {
                let _ = shell.update(cx, |shell, cx| shell.follow_thread(tab, w, cx));
            })
    }
    fn message_body(&self, tab: Tab, index: usize, msg: &Message) -> Div {
        let colors = self.colors();
        let i = msg.id;
        div()
            .text_size(fs(FontSize::Copy))
            .line_height(d(t::COPY_LINE))
            .when_some(self.visible_marker(tab, index), |x, marker| {
                x.relative().child(marker)
            })
            .when(i != 997, |x| x.child(self.message_text(tab, index, msg)))
            .when(i == 997, |x| {
                // The fixture presents two timestamps in one message. Clip
                // hits after matching so a phrase can span both lines.
                let split = msg.body.find(". ").expect("two fixture sentences") + 1;
                let hits = self.found_ranges(tab, index, &msg.body, false);
                let part = |start: usize, end: usize| {
                    let ranges = hits.iter().filter_map(|(hit, style)| {
                        let a = hit.start.max(start);
                        let b = hit.end.min(end);
                        (a < b).then(|| (a - start..b - start, *style))
                    });
                    StyledText::new(msg.body[start..end].to_owned()).with_highlights(ranges)
                };
                x.child(part(0, split)).child(
                    div()
                        .relative()
                        .mt_2()
                        .child(
                            tiny("10:25")
                                .absolute()
                                .left(-s(22))
                                .text_color(c(colors.text_muted)),
                        )
                        .child(self.thread_tick(tab))
                        .child(part(split + 1, msg.body.len())),
                )
            })
    }
    fn message_content(&self, tab: Tab, index: usize, info: &Row, cx: &App) -> Div {
        let colors = self.colors();
        let msg = self.design_message(index).unwrap();
        let i = msg.id;
        let (image, name) = PEOPLE[msg.author];
        let shell = self.views.timelines[&tab].shell.clone();
        div()
            .flex()
            .px_6()
            .py(row_padding())
            .when(i == 999, |x| x.pb_5())
            .gap_3()
            .child(
                tiny(info.timestamp.clone())
                    .w(s(6))
                    .flex_none()
                    .line_height(s(5))
                    .text_right()
                    .text_color(c(colors.text_muted)),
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
                                div()
                                    .child(self.found_text(tab, index, name, false))
                                    .line_height(s(5))
                                    .font_weight(weight(Weight::Semibold)),
                            )
                            .children(self.live_status(tab, index)),
                    )
                    .child(self.message_body(tab, index, msg))
                    .when(msg.attachment, |x| {
                        x.child(
                            attachment(colors, info, self.found_text(tab, index, GUIDE_NAME, true))
                                .on_click(move |_, w, cx| {
                                    let _ = shell.update(cx, |s, cx| {
                                        s.visit(GUIDE, false, false, false, w, cx)
                                    });
                                }),
                        )
                    })
                    .when(msg.reactions, |x| {
                        x.child(self.reaction_buttons(msg, info, cx))
                    })
                    .when(msg.attachment, |x| x.child(self.replies(tab, i, info))),
            )
    }

    fn message_row(&self, tab: Tab, index: usize) -> Control {
        let colors = self.colors();
        let msg = self.design_message(index).unwrap();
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
            .aria_size_of_set(self.design_len())
            .aria_position_in_set(index + 1)
            .w_full()
            .on_key_down(move |e, w, cx| {
                if shell
                    .update(cx, |s, cx| {
                        s.row_key(tab, &handle, index, &e.keystroke, w, cx)
                    })
                    .unwrap_or(false)
                {
                    cx.stop_propagation()
                }
            })
            .when(i == 996, |x| x.child(rule(colors, false)))
            .when(i == 999 || new, |x| x.child(new_line(colors, info, i)))
    }
    fn message(&self, tab: Tab, index: usize, w: &Window, cx: &App) -> Control {
        let colors = self.colors();
        let i = self.design_message(index).unwrap().id;
        let info = &self.views.timelines[&tab].rows[index];
        let handle = &info.focus;
        // An open message menu keeps its row's strip in view.
        let focused = handle.contains_focused(w, cx) || self.menu() == Some(Menu::Message(tab, i));
        let buttons = if let Some(more) = self.live_more_button(tab, i, info) {
            actions(colors, i == 997)
                .child(strip_button(colors, info, "React", "react"))
                .child(strip_button(colors, info, "Reply", "reply"))
                .child(more)
        } else {
            self.offline_actions(tab, index, info)
        };
        let ring = handle.is_focused(w) && w.last_input_was_keyboard();
        self.message_row(tab, index).child(
            div()
                .relative()
                .group("message")
                .hover(|x| x.bg(c(colors.surface_2)))
                .when(focused, |x| x.bg(c(colors.surface_2)))
                .when(ring, |x| {
                    x.shadow(vec![
                        BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
                            .spread_radius(px(2.))
                            .inset(),
                    ])
                })
                .child(self.message_content(tab, index, info, cx))
                .child(discover(buttons, focused))
                .map(|x| self.live_alt_click(x, tab, i)),
        )
    }
}

#[cfg(test)]
pub(crate) mod long;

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
