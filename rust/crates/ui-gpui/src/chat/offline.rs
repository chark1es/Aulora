//! Local interactions on the offline samples. Live messages keep their own
//! actions and never use these fixture IDs.
use super::*;
use std::collections::HashSet;

/// Store deviations from the sample counts, shared by windows on one server.
pub(crate) type Reactions = HashSet<(usize, usize, &'static str)>;

/// Reply and Copy message, for a Design row or a row of a local conversation.
pub(super) fn message_actions(
    colors: Colors,
    tab: Tab,
    shell: WeakEntity<Shell>,
    author: &'static str,
    body: SharedString,
    id: impl Fn(&'static str) -> SharedString,
) -> [Control; 2] {
    let original = body.clone();
    [
        strip_control(colors, id("Reply"), "Reply", "reply").on_click(move |e, w, cx| {
            // Closing an edit can move this under the second click of a
            // double click, which would replace the pending reply.
            if e.click_count() > 1 {
                return;
            }
            let _ = shell.update(cx, |s, cx| {
                let quote = aulora_chat::Message {
                    author,
                    body: original.to_string(),
                }
                .quote();
                s.set_reply(tab, Some(quote.into()), cx);
                w.focus(&s.editor(tab).focus_handle(cx), cx);
            });
        }),
        strip_control(colors, id("Copy message"), "Copy message", "copy").on_click(
            move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(body.to_string()));
            },
        ),
    ]
}

impl Shell {
    pub(super) fn offline_actions(&self, tab: Tab, index: usize, info: &Row) -> Div {
        let colors = self.colors();
        let shell = self.views.timelines[&tab].shell.clone();
        let msg = self.design_message(index).unwrap();
        // Sent rows follow the fixture, which their history leaves out.
        let edit = index.checked_sub(self.messages.len()).and_then(|sent| {
            let id = format!("{}.Edit message", info.base);
            self.edit_action(tab, sent, shell.clone(), id.into())
        });
        actions(colors, msg.id == 997)
            .children(edit)
            .children(message_actions(
                colors,
                tab,
                shell,
                PEOPLE[msg.author].1,
                msg.body.clone(),
                |name| info.id(name),
            ))
    }

    pub(super) fn reaction_buttons(&self, msg: &Message, info: &Row, cx: &App) -> Div {
        let colors = self.colors();
        let reaction = |name: &'static str, title: &str, others: usize| {
            let reactions = self.reactions.clone();
            let key = (self.server, msg.id, name);
            let pressed = (name == "heart") != reactions.read(cx).contains(&key);
            let count = others + usize::from(pressed);
            let suffix = if pressed { ", including you" } else { "" };
            control(colors, name, format!("{title}, {count}{suffix}"))
                .stable(info.id(name))
                .aria_toggled(if pressed {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .hover(|x| x.bg(c(colors.surface_3)).text_color(c(colors.text)))
                .h(s(7))
                .rounded(s(2))
                .px_2()
                .gap_1()
                .border_color(c(colors.border))
                .text_color(c(colors.rail_text))
                .font_weight(weight(Weight::Semibold))
                .when(pressed, |x| {
                    x.bg(c(colors.surface_3))
                        .border_color(c(colors.text_muted))
                        .text_color(c(colors.text))
                })
                .child(art(name).size(s(4)))
                .child(tiny(count.to_string()))
                .on_click(move |_, _, cx| {
                    reactions.update(cx, |changes, cx| {
                        if !changes.remove(&key) {
                            changes.insert(key);
                        }
                        cx.notify();
                    })
                })
        };
        let line = row().mt_1().gap_2();
        if msg.attachment {
            line.child(reaction("heart", "Heart", 5usize))
                .child(reaction("flame", "Flame", 3))
        } else {
            line.child(reaction("eyes", "Eyes", 2))
        }
    }

    pub(super) fn replies(&self, tab: Tab, id: usize, info: &Row) -> Div {
        let colors = self.colors();
        let timeline = &self.views.timelines[&tab];
        let shell = timeline.shell.clone();
        let open = timeline.thread == Some(id);
        col()
            .items_start()
            .child(
                control(colors, "replies", "4 replies")
                    .stable(info.id("replies"))
                    .aria_expanded(open)
                    .mt_1()
                    .ml(-s(2))
                    .px_2()
                    .h(s(7))
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .child(tiny("4 replies").font_weight(weight(Weight::Semibold)))
                    .on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |s, cx| {
                            let timeline = s.views.timelines.get_mut(&tab).unwrap();
                            timeline.thread = (!open).then_some(id);
                            timeline.list.remeasure();
                            cx.notify();
                        });
                    }),
            )
            .when(open, |x| {
                x.child(
                    col()
                        .gap_2()
                        .pl_3()
                        .border_l_1()
                        .border_color(c(colors.border))
                        .children(
                            [
                                ("Theo", "I’ll check the map at phone size."),
                                ("Nina", "Can we use the same cover in the release notes?"),
                                ("Liv", "I have the print proof."),
                                ("Theo", "The legend fits now."),
                            ]
                            .into_iter()
                            .map(|(author, text)| div().child(bold(author)).child(text)),
                        ),
                )
            })
    }
}
