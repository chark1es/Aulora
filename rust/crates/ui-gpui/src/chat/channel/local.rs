//! The offline sample and the server-backed Design stream are mutually exclusive.
use super::*;

impl Shell {
    pub(super) fn can_send(&self, tab: Tab) -> bool {
        if self.live.is_some() {
            self.views.routes[&tab] == DESIGN
        } else {
            self.views.routes[&tab] == DESIGN || self.views.editors[&tab].local_list.is_some()
        }
    }

    pub(crate) fn send_message(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if !self.can_send(tab) {
            return;
        }
        if self.live.is_some() {
            return self.send_design(tab, cx);
        }
        let editor = &self.views.editors[&tab];
        let key = editor.draft;
        let field = editor.field.clone();
        let input = field.read(cx);
        if input.marked_range.is_some() || input.content.trim().is_empty() {
            return;
        }
        let mut draft = input.content.to_string();
        if let Some(group) = self.shared_chat.clone() {
            // Append to the group first, so that every window agrees on the
            // order. Then update this window without waiting for its observer.
            let initial = &self.views.local_history[&key];
            if !group.update(cx, |shared, cx| shared.send(key, initial, &mut draft, cx)) {
                return;
            }
            self.pull_chat(&group, cx);
        } else {
            if let Some(quote) = self.views.replies.remove(&key) {
                draft.insert_str(0, &quote);
            }
            let history = self.views.local_history.get_mut(&key).unwrap();
            if !history.send(&mut draft) {
                return;
            }
            self.sync_lists(key, false, cx);
        }
        if let Some(list) = &self.views.editors[&tab].local_list {
            list.scroll_to_end();
        } else if key.1 == DESIGN {
            self.views.timelines[&tab].list.scroll_to_end();
        }
        // The same observer used for typing clears other views' drafts,
        // including those in other windows.
        field.update(cx, |input, cx| input.restore("".into(), cx));
        self.speak("Message added", cx);
    }

    pub(super) fn local_messages(&self, tab: Tab, cx: &Context<Self>) -> AnyElement {
        let editor = &self.views.editors[&tab];
        let Some(state) = &editor.local_list else {
            return spacer().into_any_element();
        };
        let shell = cx.entity();
        let scroll = state.clone();
        let history = state.clone();
        // Only previews use this tab's page handle, and a local conversation
        // never shows one.
        let page = &self.views.previews[&tab];
        // Scrolling can remove the row that has focus, and its keys with it.
        // The list takes focus first, so it keeps handling them.
        let (keyed, wheeled) = (page.clone(), page.clone());
        let colors = self.colors();
        col()
            .id(("local-history", tab.0 as usize))
            .stable(view_id(tab, "local-history"))
            .role(Role::List)
            .aria_label(format!("{} messages", navigation::title(editor.draft.1)))
            .track_focus(page)
            .focus_visible(|x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
                        .spread_radius(px(2.))
                        .inset(),
                ])
            })
            .on_key_down(move |event, window, cx| {
                let key = &event.keystroke;
                // Leave modified keys such as Ctrl+PageUp to the tab strip.
                if key.modifiers.control
                    || key.modifiers.alt
                    || key.modifiers.platform
                    || key.modifiers.shift
                {
                    return;
                }
                let page = scroll.viewport_bounds().size.height;
                // At the end GPUI anchors after the last item. Scroll up
                // from the visible top instead, even on the first keypress.
                let up = |distance: Pixels| {
                    let y = scroll.scroll_px_offset_for_scrollbar().y;
                    scroll.set_offset_from_scrollbar(point(px(0.), y + distance));
                };
                match key.key.as_str() {
                    "home" => scroll.scroll_to(ListOffset::default()),
                    "end" => scroll.scroll_to_end(),
                    "up" => up(s(10)),
                    "down" => scroll.scroll_by(s(10)),
                    "pageup" => up(page),
                    "pagedown" => scroll.scroll_by(page),
                    _ => return,
                }
                window.focus(&keyed, cx);
                cx.stop_propagation();
                window.refresh();
            })
            .on_scroll(move |_, window, cx| {
                if wheeled.contains_focused(window, cx) {
                    window.focus(&wheeled, cx);
                }
            })
            .flex_1()
            .min_h_0()
            .child(
                list(state.clone(), move |index, w, cx| {
                    let focus = w
                        .use_keyed_state(("local-actions", index), cx, |_, cx| {
                            [(); 3].map(|()| cx.focus_handle().tab_stop(true))
                        })
                        .read(cx)
                        .clone();
                    let focused = focus.iter().any(|h| h.is_focused(w));
                    let weak = shell.downgrade();
                    shell
                        .read(cx)
                        .local_message(tab, index, &focus, weak, focused)
                        .when(focused && w.last_input_was_keyboard(), |row| {
                            row.child(reveal(history.clone(), index))
                        })
                        .into_any()
                })
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .into_any_element()
    }

    /// `focus` holds the handles of Edit message, Reply and Copy message.
    fn local_message(
        &self,
        tab: Tab,
        index: usize,
        focus: &[FocusHandle; 3],
        shell: WeakEntity<Self>,
        focused: bool,
    ) -> Control {
        let colors = self.colors();
        let messages = self.views.local_history[&self.views.editors[&tab].draft].messages();
        let author = messages[index].author;
        let body: SharedString = messages[index].body.clone().into();
        let base = format!("{}.{index}", view_id(tab, "local-message"));
        let edit = self.edit_action(
            tab,
            index,
            shell.clone(),
            format!("{base}.Edit message").into(),
        );
        let [reply, copy] =
            offline::message_actions(colors, tab, shell, author, body.clone(), |name| {
                format!("{base}.{name}").into()
            });
        let strip = actions(colors, false)
            .children(edit.map(|edit| edit.track_focus(&focus[0])))
            .child(reply.track_focus(&focus[1]))
            .child(copy.track_focus(&focus[2]));
        div()
            .flex()
            .id(("local-message", index))
            .stable(base)
            .role(Role::ListItem)
            .aria_label(format!("{author}, {body}"))
            .aria_position_in_set(index + 1)
            .aria_size_of_set(messages.len())
            .relative()
            .group("message")
            .hover(|x| x.bg(c(colors.surface_2)))
            .when(focused, |x| x.bg(c(colors.surface_2)))
            .w_full()
            .px_6()
            .py(row_padding())
            .gap_3()
            .children(
                PEOPLE
                    .iter()
                    .find(|(_, name)| *name == author)
                    .map(|(image, _)| avatar(image, 9)),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .child(self.found_text(tab, index, author, false))
                            .font_weight(weight(Weight::Semibold)),
                    )
                    .child(div().child(self.found_text(tab, index, body, false))),
            )
            .child(discover(strip, focused))
    }
}

/// A bottom-anchored list has no item bounds before its end anchor.
/// Measure the row itself and allow accessibility prepaint to finish before
/// scrolling. Restarting prepaint can register the same nodes twice.
fn reveal(list: ListState, index: usize) -> impl IntoElement {
    canvas(
        move |row, w, cx| {
            let view = w.content_mask().bounds;
            let height = row.size.height.min(view.size.height);
            if row.top() < view.top() - px(1.) || row.top() + height > view.bottom() + px(1.) {
                w.defer(cx, move |w, _| {
                    if row.size.height >= view.size.height {
                        list.scroll_to(ListOffset {
                            item_ix: index,
                            offset_in_item: px(0.),
                        });
                    } else {
                        list.scroll_to_reveal_item(index);
                    }
                    w.refresh();
                });
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Opens #general with enough sent rows to scroll.
#[cfg(test)]
fn long_history(v: &mut VisualTestContext, shell: &Entity<Shell>) -> (Tab, ListState) {
    let opened = v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(GENERAL, w, cx);
            let tab = s.workspace.current().active();
            for i in 0..32 {
                s.editor(tab)
                    .update(cx, |f, cx| f.restore(format!("Row {i}").into(), cx));
                s.send_message(tab, cx);
            }
            (tab, s.views.editors[&tab].local_list.clone().unwrap())
        })
    });
    v.run_until_parked();
    opened
}

#[cfg(test)]
#[core::prelude::v1::test]
fn every_local_conversation_replies_to_and_copies_sample_and_sent_rows() {
    use crate::tests::{focused, press, shell};
    let (mut v, shell) = shell();
    let routes: Vec<_> = [THEO, GENERAL]
        .into_iter()
        .chain((11..=17).map(Tab))
        .collect();
    assert_eq!(routes.len() + 1, aulora_chat::DIRECTORY.len());
    for route in routes {
        let (tab, rows) = v.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.navigate(route, w, cx);
                let tab = s.workspace.current().active();
                s.editor(tab)
                    .update(cx, |f, cx| f.restore("Sent here".into(), cx));
                s.send_message(tab, cx);
                (tab, s.views.local_history[&(0, route)].messages().to_vec())
            })
        });
        v.run_until_parked();
        assert!(rows.len() > 1, "{route:?} has a sample row and a sent row");
        for (index, message) in rows.iter().enumerate() {
            let id = format!("{}.{index}", view_id(tab, "local-message"));
            // Each row after this one has two stops, and the sent row a third.
            let later = rows.len() - 1 - index;
            for _ in 0..=2 * later + usize::from(later > 0) {
                v.simulate_keystrokes("shift-tab");
            }
            assert_eq!(focused(&mut v), format!("{id}.Copy message"));
            press(&mut v, "enter");
            let copied = v.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some(message.body.as_str()));
            v.simulate_keystrokes("shift-tab");
            assert_eq!(focused(&mut v), format!("{id}.Reply"));
            press(&mut v, "enter");
            assert_eq!(focused(&mut v), view_id(tab, "composer").to_string());
            v.update(|_, cx| {
                shell.update(cx, |s, cx| {
                    let quote = s.views.replies[&(0, route)].to_string();
                    assert_eq!(quote, message.quote());
                    s.set_reply(tab, None, cx);
                })
            });
            v.run_until_parked();
        }
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn a_pointer_replies_and_copies_from_the_top_right_of_a_row() {
    use crate::tests::shell;
    let (mut v, shell) = shell();
    let (tab, list) = long_history(&mut v, &shell);
    // Two sample rows come before the sent ones.
    v.update(|w, _| {
        list.scroll_to(ListOffset {
            item_ix: 20,
            offset_in_item: px(0.),
        });
        w.refresh();
    });
    v.run_until_parked();
    let corner = list.bounds_for_item(20).unwrap().top_right();
    let half = s(7) / 2.;
    let copy = corner + point(-half, half);
    v.simulate_mouse_move(copy, None, Modifiers::default());
    v.simulate_click(copy, Modifiers::default());
    v.run_until_parked();
    let copied = v.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("Row 18"));
    let reply = copy - point(s(7), px(0.));
    // The second click of a double click that began on something else.
    v.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: reply,
        modifiers: Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    v.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: reply,
        modifiers: Modifiers::default(),
        click_count: 2,
    });
    v.run_until_parked();
    v.update(|_, cx| assert!(shell.read(cx).views.replies.is_empty()));
    v.simulate_click(reply, Modifiers::default());
    v.run_until_parked();
    v.update(|w, cx| {
        let s = shell.read(cx);
        let quote = s.views.replies[&(0, GENERAL)].to_string();
        assert_eq!(quote, "> Eli Rowan: Row 18\n");
        assert!(s.editor(tab).focus_handle(cx).is_focused(w));
    });
}

#[cfg(test)]
#[core::prelude::v1::test]
fn scrolling_from_a_row_action_keeps_the_list_in_control() {
    use crate::tests::{focused, shell};
    let (mut v, shell) = shell();
    let (tab, list) = long_history(&mut v, &shell);
    let history = view_id(tab, "local-history").to_string();
    let last = format!("{}.33.Copy message", view_id(tab, "local-message"));

    v.simulate_keystrokes("shift-tab");
    assert_eq!(focused(&mut v), last);
    v.simulate_keystrokes("home");
    v.run_until_parked();
    assert_eq!(focused(&mut v), history);
    assert_eq!(list.logical_scroll_top().item_ix, 0);

    // The composer's previous stop is now the lowest row in view, which the
    // edge can cut off. Focus shows all of it.
    let compose = |v: &mut VisualTestContext| {
        v.update(|w, cx| {
            let field = shell.read(cx).editor(tab).focus_handle(cx);
            w.focus(&field, cx)
        });
        v.run_until_parked();
    };
    compose(&mut v);
    v.simulate_keystrokes("shift-tab");
    v.run_until_parked();
    let id = focused(&mut v);
    assert_ne!(id, last);
    let index = id.split('.').rev().nth(1).unwrap().parse().unwrap();
    let row = list.bounds_for_item(index).unwrap();
    let view = list.viewport_bounds();
    assert!(row.bottom() <= view.bottom() + px(2.), "{id}");

    v.simulate_keystrokes("end");
    v.run_until_parked();
    compose(&mut v);
    v.simulate_keystrokes("shift-tab");
    assert_eq!(focused(&mut v), last);
    v.simulate_event(ScrollEvent {
        position: view.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(2000.))),
        ..Default::default()
    });
    v.run_until_parked();
    assert_eq!(focused(&mut v), history);
    assert!(list.logical_scroll_top().item_ix < 33);

    // At End the last message itself can be taller than the viewport.
    compose(&mut v);
    v.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.editor(tab)
                .update(cx, |f, cx| f.restore("Trail map ".repeat(600).into(), cx));
            s.send_message(tab, cx);
        })
    });
    v.run_until_parked();
    assert_eq!(list.logical_scroll_top().item_ix, list.item_count());
    v.simulate_keystrokes("shift-tab");
    v.run_until_parked();
    let row = list.bounds_for_item(list.item_count() - 1).unwrap();
    assert!(row.size.height > view.size.height);
    assert!((row.top() - list.viewport_bounds().top()).abs() < px(2.));
}

#[cfg(test)]
#[core::prelude::v1::test]
fn local_history_scrolls_on_the_first_key_from_the_end() {
    let (mut v, shell) = crate::tests::shell();
    let (_, list) = long_history(&mut v, &shell);
    v.simulate_keystrokes("shift-tab");
    for key in ["up", "pageup"] {
        v.simulate_keystrokes("end");
        v.run_until_parked();
        assert_eq!(list.logical_scroll_top().item_ix, list.item_count());
        v.simulate_keystrokes(key);
        v.run_until_parked();
        assert!(
            list.logical_scroll_top().item_ix < list.item_count(),
            "{key}"
        );
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn local_send_updates_both_panes_and_stays_on_its_server() {
    use crate::tests::shell;
    let (mut v, shell) = shell();
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(GENERAL, w, cx);
            s.show_other(CHAT, w, cx);
        })
    });
    v.run_until_parked();
    v.simulate_keystrokes("m a p enter");
    v.run_until_parked();
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            let history = s.views.local_history[&(0, GENERAL)].messages();
            assert_eq!(history.last().unwrap().body, "map");
            let editors: Vec<_> = s
                .views
                .editors
                .values()
                .filter(|e| e.draft == (0, GENERAL))
                .collect();
            assert!(editors.len() >= 2);
            for editor in editors {
                assert!(editor.field.read(cx).content.is_empty());
                assert_eq!(
                    editor.local_list.as_ref().unwrap().item_count(),
                    history.len()
                );
            }
            s.switch_server(1, w, cx);
            s.navigate(GENERAL, w, cx);
            assert_ne!(
                s.views.local_history[&(1, GENERAL)]
                    .messages()
                    .last()
                    .unwrap()
                    .body,
                "map"
            );
        })
    });
}
