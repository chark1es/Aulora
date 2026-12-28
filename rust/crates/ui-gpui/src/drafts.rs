//! A committed draft belongs to a server and conversation. Keep native
//! preedit, selection and the input handler local to each view.
//!
//! Offline windows also share a [`SharedChat`]. Each shell keeps its own copy
//! in `Views` and updates that copy together with its editors and list states,
//! so a frame never pairs one window's rows with another's scroll position.
use super::*;
mod merge;
pub(super) use merge::{change, merge};
pub(super) type DraftKey = (usize, Tab);

/// Committed offline chat state for a group of windows. Every member holds a
/// strong handle and the group holds none, so any window can close first.
#[derive(Default)]
pub(super) struct SharedChat {
    drafts: HashMap<DraftKey, SharedString>,
    replies: HashMap<DraftKey, SharedString>,
    histories: HashMap<DraftKey, aulora_chat::History>,
}

impl SharedChat {
    /// Add what only the joining window has. Existing group state wins.
    fn adopt(&mut self, views: &Views, cx: &mut Context<Self>) {
        for (key, value) in &views.drafts {
            self.drafts.entry(*key).or_insert_with(|| value.clone());
        }
        for (key, quote) in &views.replies {
            self.replies.entry(*key).or_insert_with(|| quote.clone());
        }
        for (key, history) in &views.local_history {
            self.histories
                .entry(*key)
                .or_insert_with(|| history.clone());
        }
        cx.notify()
    }

    /// Every window forgets its own copies, too.
    pub(super) fn forget(&mut self, gone: impl Fn(&DraftKey) -> bool) {
        self.drafts.retain(|key, _| !gone(key));
        self.replies.retain(|key, _| !gone(key));
    }

    /// `initial` is the sender's copy, used when no window has sent here yet.
    pub(super) fn send(
        &mut self,
        key: DraftKey,
        initial: &aulora_chat::History,
        draft: &mut String,
        cx: &mut Context<Self>,
    ) -> bool {
        let history = self.histories.entry(key).or_insert_with(|| initial.clone());
        // Consume the current group target with the send. A second window
        // might send before observing a change or cancellation.
        if !draft.trim().is_empty()
            && let Some(quote) = self.replies.remove(&key)
        {
            draft.insert_str(0, &quote);
        }
        let sent = history.send(draft);
        if sent {
            cx.notify()
        }
        sent
    }

    /// Replace a sent message, unless it no longer reads `expected`.
    pub(super) fn edit(
        &mut self,
        key: DraftKey,
        index: usize,
        expected: &str,
        body: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let history = self.histories.get_mut(&key);
        let edited = history.is_some_and(|h| h.replace_sent(index, expected, body));
        if edited {
            cx.notify()
        }
        edited
    }
}

pub(super) struct Editor {
    pub draft: DraftKey,
    pub field: Entity<input::TextInput>,
    pub local_list: Option<ListState>,
    /// The committed text this field last took or published. It tells a
    /// cancelled composition apart from an edit when the draft has moved on.
    base: SharedString,
    _subscription: Subscription,
}
impl Editor {
    /// Take the committed draft, unless a composition is still open here.
    fn accept(&mut self, value: &SharedString, cx: &mut App) {
        let composing = self.field.update(cx, |f, cx| {
            f.restore(value.clone(), cx);
            f.marked_range.is_some()
        });
        if !composing {
            self.base = value.clone();
        }
    }
}
impl Shell {
    /// Share offline drafts and messages with other windows. `None` starts a
    /// group, unless this shell already has one. A shell opened later should
    /// join before it restores its layout. Live shells never join.
    pub(super) fn join_chat(&mut self, group: Option<Entity<SharedChat>>, cx: &mut Context<Self>) {
        if self.live.is_some()
            || (self.shared_chat.is_some() && (group.is_none() || group == self.shared_chat))
        {
            return;
        }
        let group = group.unwrap_or_else(|| cx.new(|_| SharedChat::default()));
        let views = &self.views;
        group.update(cx, |shared, cx| shared.adopt(views, cx));
        cx.observe(&group, |this, group, cx| {
            // Ignore a group this shell has since left.
            if this.shared_chat.as_ref() == Some(&group) {
                this.pull_chat(&group, cx)
            }
        })
        .detach();
        self.pull_chat(&group, cx);
        self.shared_chat = Some(group);
    }

    /// Copy only what differs. The sender's own notification finds nothing to
    /// do, which ends the round trip.
    pub(super) fn pull_chat(&mut self, group: &Entity<SharedChat>, cx: &mut Context<Self>) {
        let shared = group.read(cx);
        let drafts: Vec<_> = shared
            .drafts
            .iter()
            .filter(|(key, value)| self.views.drafts.get(*key) != Some(*value))
            .map(|(key, value)| (*key, value.clone()))
            .collect();
        let mut histories = Vec::new();
        for (&key, history) in &shared.histories {
            if let Some(old) = self.views.local_history.get_mut(&key) {
                let edits = old.edits();
                if !old.catch_up(history) {
                    continue;
                }
                histories.push((key, edits != old.edits()));
            } else {
                self.views.local_history.insert(key, history.clone());
                histories.push((key, true));
            }
        }
        if self.views.replies != shared.replies {
            self.views.replies.clone_from(&shared.replies);
        } else if drafts.is_empty() && histories.is_empty() {
            return;
        }
        for (key, value) in drafts {
            self.apply_draft(key, value, cx);
        }
        for (key, edited) in histories {
            self.sync_lists(key, edited, cx);
        }
        cx.notify()
    }

    /// The quote and text belong to the same conversation. Only the text
    /// enters the single-line editor, so cancelling never touches preedit.
    pub(super) fn set_reply(
        &mut self,
        tab: Tab,
        quote: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let key = self.views.editors[&tab].draft;
        let apply = |replies: &mut HashMap<DraftKey, SharedString>| {
            if let Some(value) = &quote {
                replies.insert(key, value.clone());
            } else {
                replies.remove(&key);
            }
        };
        if let Some(group) = &self.shared_chat {
            group.update(cx, |shared, cx| {
                apply(&mut shared.replies);
                cx.notify();
            });
        }
        apply(&mut self.views.replies);
        cx.notify();
    }

    /// Match every list of this conversation to its history. Appended and
    /// edited rows leave each view's scroll position alone. Without `edited`,
    /// this only looks at the new rows.
    pub(super) fn sync_lists(&mut self, key: DraftKey, edited: bool, cx: &App) {
        self.lookup.messages_changed();
        if edited {
            for find in self.views.finds.values_mut() {
                find.dirty = true;
            }
        }
        if key.1 == DESIGN {
            self.sync_design(key.0, edited, cx);
            return;
        }
        let count = self.views.local_history[&key].messages().len();
        for editor in self.views.editors.values().filter(|e| e.draft == key) {
            if let Some(list) = &editor.local_list {
                let old = list.item_count();
                if edited {
                    // An edited row can wrap differently.
                    for index in 0..old.min(count) {
                        list.revise(index);
                    }
                }
                if old != count {
                    list.splice(old.min(count)..old, count.saturating_sub(old));
                }
            }
        }
    }

    fn apply_draft(&mut self, draft: DraftKey, value: SharedString, cx: &mut Context<Self>) {
        // Store it first. The fields' own observers compare against it.
        self.lookup.dirty = true;
        self.views.drafts.insert(draft, value.clone());
        for editor in self.views.editors.values_mut().filter(|e| e.draft == draft) {
            editor.accept(&value, cx);
        }
    }

    fn editor_field(
        &self,
        tab: Tab,
        route: Tab,
        cx: &mut Context<Self>,
    ) -> Entity<input::TextInput> {
        if tab == DESIGN && route == DESIGN {
            self.input.clone()
        } else {
            let prefix = if matches!(route, THEO | Tab(15..=17)) {
                "Message "
            } else {
                "Message #"
            };
            let field = input::composer(cx, format!("{prefix}{}", navigation::title(route)));
            field.update(cx, |f, _| f.id = chat::view_id(tab, "composer"));
            field
        }
    }
    pub(super) fn prepare_editor(&mut self, tab: Tab, route: Tab, cx: &mut Context<Self>) {
        if feature(route) != DESIGN || route == INBOX {
            return;
        }
        if route == DESIGN && !self.views.timelines.contains_key(&tab) {
            if self.live.is_none() {
                self.views
                    .local_history
                    .entry((self.server, DESIGN))
                    .or_default();
            }
            let mut timeline = chat::Timeline::new(
                tab,
                self.server,
                &self.messages,
                &self.design_tail[self.server],
                cx,
            );
            if self.live.is_some() {
                for (index, row) in timeline.rows.iter_mut().enumerate() {
                    row.label = self.delivery_label(index);
                }
            }
            self.views.timelines.insert(tab, timeline);
        }
        let draft = (self.server, route);
        if self
            .views
            .editors
            .get(&tab)
            .is_some_and(|e| e.draft == draft)
        {
            return;
        }
        let local_list = if self.live.is_none() && route != DESIGN {
            let history = self.views.local_history.entry(draft).or_insert_with(|| {
                fixture::conversation(route)
                    .map(|c| c.history())
                    .unwrap_or_default()
            });
            Some(ListState::new(history.messages().len(), px(120.)))
        } else {
            None
        };
        let field = self.editor_field(tab, route, cx);
        let value = self.views.drafts.get(&draft).cloned().unwrap_or_default();
        field.update(cx, |f, cx| f.restore(value.clone(), cx));
        let subscription = cx.observe(&field, move |this, field, cx| {
            this.sync_draft(field, draft, cx)
        });
        self.views.editors.insert(
            tab,
            Editor {
                draft,
                field,
                local_list,
                base: value,
                _subscription: subscription,
            },
        );
    }
    pub(super) fn purge_design(&mut self, cx: &mut Context<Self>) {
        // The synthetic Design stream is shared by all fixture server views.
        self.views.drafts.retain(|(_, route), _| *route != DESIGN);
        for editor in self.views.editors.values_mut() {
            if editor.draft.1 == DESIGN {
                editor.base = SharedString::default();
            }
        }
        for field in self
            .views
            .editors
            .values()
            .filter(|e| e.draft.1 == DESIGN)
            .map(|e| &e.field)
            .chain(std::iter::once(&self.input))
        {
            field.update(cx, |f, cx| {
                f.marked_range = None;
                f.restore("".into(), cx);
            });
        }
    }
    fn sync_draft(
        &mut self,
        field: Entity<input::TextInput>,
        draft: DraftKey,
        cx: &mut Context<Self>,
    ) {
        if draft.1 == DESIGN && self.live_denied() {
            return;
        }
        let input = field.read(cx);
        if input.marked_range.is_some() {
            return;
        }
        let value = input.content.clone();
        let current = self.views.drafts.get(&draft).cloned();
        let Some(editor) = self
            .views
            .editors
            .values_mut()
            .find(|e| e.draft == draft && e.field == field)
        else {
            return;
        };
        let base = std::mem::replace(&mut editor.base, value.clone());
        let unchanged = base == value;
        if current.as_ref() == Some(&value) {
            return;
        }
        if unchanged {
            // A composition was cancelled after the draft changed in another
            // view. Catch up instead of publishing the old text again.
            if let Some(current) = current {
                editor.accept(&current, cx);
                cx.notify();
            }
            return;
        }
        // Another view changed the draft while an input method held this one's
        // text back. Keep both.
        let value = match current.filter(|current| *current != base) {
            Some(theirs) => {
                let (text, caret) = merge(&base, &value, &theirs);
                let text = SharedString::from(text);
                editor.base = text.clone();
                field.update(cx, |f, cx| f.rejoin(text.clone(), caret, cx));
                text
            }
            None => value,
        };
        self.apply_draft(draft, value.clone(), cx);
        if let Some(group) = &self.shared_chat {
            group.update(cx, |shared, cx| {
                shared.drafts.insert(draft, value);
                cx.notify();
            });
        }
        cx.notify()
    }
    pub(super) fn editor(&self, tab: Tab) -> &Entity<input::TextInput> {
        self.views
            .editors
            .get(&tab)
            .map_or(&self.input, |e| &e.field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn open(cx: &mut TestAppContext, group: Option<Entity<SharedChat>>) -> Entity<Shell> {
        let window = cx.open_window(size(px(1440.), px(900.)), Shell::new);
        window
            .update(cx, |shell, _, cx| {
                shell.join_chat(group, cx);
                cx.entity()
            })
            .unwrap()
    }

    fn pair() -> (VisualTestContext, Entity<Shell>, Entity<Shell>) {
        let (mut v, first) = crate::tests::shell();
        let group = v.update(|_, cx| {
            first.update(cx, |s, cx| {
                s.join_chat(None, cx);
                s.shared_chat.clone()
            })
        });
        let second = open(&mut v.cx, group);
        (v, first, second)
    }

    /// Change the field as an input method would, then let observers settle.
    fn input(
        cx: &mut TestAppContext,
        shell: &Entity<Shell>,
        text: &'static str,
        marked: Option<std::ops::Range<usize>>,
    ) {
        cx.update(|cx| {
            let field = shell.read(cx).editor(GENERAL).clone();
            field.update(cx, |f, cx| {
                f.marked_range = None;
                f.restore(text.into(), cx);
                f.marked_range = marked;
                cx.notify();
            })
        });
        cx.run_until_parked();
    }

    fn send(cx: &mut TestAppContext, shell: &Entity<Shell>) {
        cx.update(|cx| shell.update(cx, |s, cx| s.send_message(GENERAL, cx)));
        cx.run_until_parked();
    }

    fn text(cx: &TestAppContext, shell: &Entity<Shell>) -> String {
        cx.read(|cx| {
            let field = shell.read(cx).editor(GENERAL);
            field.read(cx).content.to_string()
        })
    }

    /// The message bodies, after checking that the list has a row for each.
    fn bodies(cx: &TestAppContext, shell: &Entity<Shell>) -> Vec<String> {
        cx.read(|cx| {
            let views = &shell.read(cx).views;
            let messages = views.local_history[&(0, GENERAL)].messages();
            let list = views.editors[&GENERAL].local_list.as_ref().unwrap();
            assert_eq!(list.item_count(), messages.len());
            messages.iter().map(|m| m.body.clone()).collect()
        })
    }

    #[test]
    fn design_sends_follow_the_server_across_windows_and_new_views() {
        let (mut v, first, second) = pair();
        let cx = &mut v.cx;
        cx.update(|cx| {
            first.update(cx, |s, cx| {
                s.set_reply(DESIGN, Some("> Theo Park: The loop\n".into()), cx);
                s.editor(DESIGN)
                    .update(cx, |f, cx| f.restore("Local switchbacks".into(), cx));
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            second.update(cx, |s, cx| {
                assert!(s.views.replies.contains_key(&(0, DESIGN)));
                s.send_message(DESIGN, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(first.read(cx).views.replies.is_empty());
            second.update(cx, |s, cx| {
                let n = s.messages.len();
                assert_eq!(
                    s.design_message(n).unwrap().body,
                    "> Theo Park: The loop\nLocal switchbacks"
                );
                assert!(s.views.replies.is_empty());
                assert_eq!(s.design_len(), n + 1);
                assert_eq!(s.views.timelines[&DESIGN].list.item_count(), n + 1);
                assert_eq!(
                    s.message_matches(DESIGN, "local switchbacks")
                        .unwrap()
                        .current(),
                    n
                );
                let duplicate = s.allocate(DESIGN, cx);
                assert_eq!(s.views.timelines[&duplicate].list.item_count(), n + 1);
                s.server = 1;
                let other = s.allocate(DESIGN, cx);
                assert_eq!(s.views.timelines[&other].list.item_count(), n);
                assert!(s.design_message(n).is_none());
            })
        });
    }

    #[test]
    fn windows_share_committed_drafts_and_messages_but_not_scroll() {
        let (mut v, first, second) = pair();
        let cx = &mut v.cx;
        input(cx, &first, "map", None);
        assert_eq!(text(cx, &second), "map");
        input(cx, &second, "maps", None);
        assert_eq!(text(cx, &first), "maps");

        let list = cx.read(|cx| {
            let views = &second.read(cx).views;
            views.editors[&GENERAL].local_list.clone().unwrap()
        });
        list.scroll_to(ListOffset::default());
        send(cx, &first);
        assert_eq!(bodies(cx, &first).last().unwrap(), "maps");
        assert_eq!(bodies(cx, &first), bodies(cx, &second));
        assert_eq!(list.logical_scroll_top().item_ix, 0);
        assert!(text(cx, &first).is_empty() && text(cx, &second).is_empty());

        // Another server keeps its own copy of the same conversation.
        cx.update(|cx| {
            second.update(cx, |s, cx| {
                s.server = 1;
                let tab = s.allocate(GENERAL, cx);
                let history = s.views.local_history[&(1, GENERAL)].messages();
                assert_ne!(history.last().unwrap().body, "maps");
                assert!(s.editor(tab).read(cx).content.is_empty());
            })
        });
    }

    #[test]
    fn sends_from_two_windows_in_one_update_keep_both_messages() {
        let (mut v, first, second) = pair();
        let cx = &mut v.cx;
        cx.update(|cx| {
            for (shell, body) in [(&first, "one"), (&second, "two")] {
                shell.update(cx, |s, cx| {
                    s.editor(GENERAL)
                        .update(cx, |f, cx| f.restore(body.into(), cx));
                    s.send_message(GENERAL, cx);
                });
            }
        });
        cx.run_until_parked();
        assert!(bodies(cx, &first).ends_with(&["one".into(), "two".into()]));
        assert_eq!(bodies(cx, &first), bodies(cx, &second));
    }

    #[test]
    fn edits_reach_other_windows_and_a_stale_one_is_refused() {
        let (mut v, first, second) = pair();
        let cx = &mut v.cx;
        let windows: Vec<_> = cx
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<Shell>())
            .collect();
        assert_eq!(windows.len(), 2);
        for route in [GENERAL, DESIGN] {
            let key = (0, route);
            let index = cx.update(|cx| {
                first.update(cx, |s, cx| {
                    let field = s.editor(route).clone();
                    field.update(cx, |f, cx| f.restore("Old map".into(), cx));
                    s.send_message(route, cx);
                    field.update(cx, |f, cx| f.restore("Draft".into(), cx));
                    s.set_reply(route, Some("> Theo Park: The loop\n".into()), cx);
                    s.views.local_history[&key].messages().len() - 1
                })
            });
            cx.run_until_parked();
            for (window, text) in windows.iter().zip(["New map", "Stale map"]) {
                window
                    .update(cx, |s, w, cx| {
                        s.start_edit(route, key, index, w, cx);
                        let field = s.edit_fields(route).last().unwrap().clone();
                        field.update(cx, |f, cx| f.restore(text.into(), cx));
                    })
                    .unwrap();
            }
            // Both save in one update, before either sees the other's.
            cx.update(|cx| {
                for window in &windows {
                    window
                        .update(cx, |s, w, cx| s.save_edit(route, key, w, cx))
                        .unwrap();
                }
            });
            cx.run_until_parked();
            for shell in [&first, &second] {
                cx.read(|cx| {
                    let s = shell.read(cx);
                    let messages = s.views.local_history[&key].messages();
                    assert_eq!(messages.len(), index + 1);
                    assert_eq!(messages[index].body, "New map");
                    if route == DESIGN {
                        let row = s.messages.len() + index;
                        assert_eq!(s.design_message(row).unwrap().body, "New map");
                    }
                    assert!(s.message_matches(route, "old map").is_none());
                    assert!(s.message_matches(route, "new map").is_some());
                    assert_eq!(s.editor(route).read(cx).content, "Draft");
                    assert!(s.views.replies.contains_key(&key));
                });
            }
            // The refused text is still there to copy.
            cx.read(|cx| {
                assert!(first.read(cx).edit_fields(route).next().is_none());
                let field = second.read(cx).edit_fields(route).last().unwrap();
                assert_eq!(field.read(cx).content, "Stale map");
            });
        }
    }

    #[test]
    fn preedit_stays_in_its_window_and_cancelling_does_not_revive_a_sent_draft() {
        let (mut v, first, second) = pair();
        let cx = &mut v.cx;
        input(cx, &first, "map", None);
        input(cx, &second, "mapか", Some(3..6));
        assert_eq!(text(cx, &first), "map");
        send(cx, &first);
        assert_eq!(text(cx, &second), "mapか");
        assert_eq!(bodies(cx, &first), bodies(cx, &second));
        // Cancelling puts back the text from before the composition.
        input(cx, &second, "map", None);
        assert!(text(cx, &first).is_empty() && text(cx, &second).is_empty());

        // Committing keeps what was typed elsewhere meanwhile.
        input(cx, &second, "か", Some(0..3));
        input(cx, &first, "x", None);
        input(cx, &second, "か", None);
        assert_eq!(text(cx, &first), "xか");
        assert_eq!(text(cx, &second), "xか");
        input(cx, &second, "xか地図", Some(4..10));
        input(cx, &first, "Lake: xか", None);
        assert_eq!(text(cx, &second), "xか地図");
        input(cx, &second, "xか地図", None);
        assert_eq!(text(cx, &first), "Lake: xか地図");
        assert_eq!(text(cx, &second), "Lake: xか地図");
        // Also when the other window has sent it.
        input(cx, &second, "Lake: xか地図です", Some(16..22));
        send(cx, &first);
        input(cx, &second, "Lake: xか地図です", None);
        assert_eq!(text(cx, &first), "です");
        assert_eq!(text(cx, &second), "です");
        assert_eq!(bodies(cx, &first).last().unwrap(), "Lake: xか地図");
    }

    #[test]
    fn group_outlives_the_first_window() {
        let (mut v, first, second) = pair();
        input(&mut v.cx, &first, "map", None);
        v.update(|w, _| w.remove_window());
        drop(first);
        let cx = &mut v.cx;
        cx.run_until_parked();
        send(cx, &second);
        input(cx, &second, "next", None);
        let group = cx.read(|cx| second.read(cx).shared_chat.clone());
        let third = open(cx, group);
        assert_eq!(text(cx, &third), "next");
        assert_eq!(bodies(cx, &third).last().unwrap(), "map");
        send(cx, &third);
        assert_eq!(bodies(cx, &second).last().unwrap(), "next");
        assert_eq!(bodies(cx, &second), bodies(cx, &third));
    }
}
