//! "Mark unread" on a live Design message, from the row's "More actions"
//! menu or an Alt+click. It is the way back from an accidental Esc.
use super::*;
use crate::chat::timeline::Row;

/// Spoken once in the polite status region after a manual mark.
pub(super) const MARKED_UNREAD: &str = "Marked as unread";

/// Why the menu item is disabled on the reader's own messages.
pub(crate) const CANNOT_MARK: &str = "Only messages from other people can be marked unread";

impl Connection {
    /// Only a delivered message from someone else can be marked.
    fn markable(&self, index: usize) -> bool {
        self.entries
            .get(index)
            .is_some_and(|e| e.seq != 0 && e.author != self.client.author)
    }
}

impl Shell {
    pub(crate) fn message_row_of(&self, tab: Tab, id: usize) -> Option<&Row> {
        let index = self.messages.iter().position(|m| m.id == id)?;
        self.views.timelines.get(&tab)?.rows.get(index)
    }

    pub(crate) fn disabled(&self, menu: Menu) -> bool {
        let Menu::Message(_, id) = menu else {
            return false;
        };
        let index = self.messages.iter().position(|m| m.id == id);
        !index.is_some_and(|i| self.live.as_ref().is_some_and(|l| l.markable(i)))
    }

    /// Whether a press lands on the button that opened a message menu.
    pub(crate) fn on_more_button(&self, menu: Menu, at: Point<Pixels>) -> bool {
        let Menu::Message(tab, id) = menu else {
            return false;
        };
        let row = self.message_row_of(tab, id);
        row.is_some_and(|row| row.more_at.get().contains(&at))
    }

    /// Marks the chosen message and every later one from others unread. The
    /// view does not move, apart from keeping its place around the New line.
    pub(crate) fn mark_unread(&mut self, tab: Tab, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.messages.iter().position(|m| m.id == id) else {
            return;
        };
        let Some(live) = self.live.as_ref().filter(|l| l.markable(index)) else {
            return;
        };
        if !self.showing_design(tab) {
            return;
        }
        let run = (index..live.entries.len())
            .filter(|&i| live.markable(i))
            .map(|i| (live.entries[i].seq, self.messages[i].id))
            .collect();
        let head = live.head.unwrap_or_default();
        let old = self.reading().and_then(|r| r.first);
        let old = old.and_then(|id| self.messages.iter().position(|m| m.id == id));
        for view in self.views.timelines.values() {
            view.keep_place(old, index);
        }
        self.reading_mut().mark_unread(run, head);
        let arrivals = &mut self.live.as_mut().unwrap().arrivals;
        arrivals.confirm_after_focus(MARKED_UNREAD);
        cx.notify();
    }

    /// "More actions" on a live row. Seeded conversations have no read
    /// state, so their button stays as it was.
    pub(in crate::chat) fn live_more_button(
        &self,
        tab: Tab,
        id: usize,
        info: &Row,
    ) -> Option<Control> {
        self.live.as_ref()?;
        let menu = Menu::Message(tab, id);
        let expanded = self.menu() == Some(menu);
        let shell = self.views.timelines[&tab].shell.clone();
        let painted = info.more_at.clone();
        // The menu is placed from the last paint, so follow a moved row.
        let record = move |bounds, _: &mut Window, _: &mut App| {
            painted.replace(bounds) != bounds && expanded
        };
        let button = crate::chat::strip_button(info, "More actions", "more")
            .track_focus(&info.more)
            .aria_expanded(expanded)
            .a11y_synthetic_children(|b| {
                let node = b.parent_node();
                node.set_has_popup(accesskit::HasPopup::Menu);
                #[cfg(test)]
                mirror_id(node);
            })
            .child(
                canvas(record, |_, moved, w, _| {
                    if moved {
                        w.request_animation_frame();
                    }
                })
                .absolute()
                .size_full(),
            )
            .on_click(move |_, w, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if shell.menu() == Some(menu) {
                        shell.dismiss(w, cx)
                    } else {
                        shell.open_menu(menu, None, w, cx)
                    }
                });
            });
        Some(button)
    }

    /// Closes a message menu whose row a snapshot or a denial removed, and
    /// returns its view so focus moves to that composer.
    pub(super) fn close_orphaned_menu(&mut self) -> Option<Tab> {
        let Some(Menu::Message(tab, id)) = self.menu() else {
            return None;
        };
        if self.message_row_of(tab, id).is_some() {
            return None;
        }
        self.popup = None;
        Some(tab)
    }

    pub(crate) fn focused_message_menu(&self, w: &Window) -> Option<Menu> {
        self.live.as_ref()?;
        self.views.timelines.iter().find_map(|(&tab, view)| {
            let index = view.rows.iter().position(|r| r.more.is_focused(w))?;
            Some(Menu::Message(tab, self.messages[index].id))
        })
    }

    /// Alt+click on a row marks it directly. Mouse listeners add no
    /// accessibility action, so the row never claims a click it lacks.
    pub(in crate::chat) fn live_alt_click(&self, row: Div, tab: Tab, id: usize) -> Div {
        if self.live.is_none() {
            return row;
        }
        let shell = self.views.timelines[&tab].shell.clone();
        let (down, up, out) = (shell.clone(), shell.clone(), shell);
        row.on_mouse_down(MouseButton::Left, move |e, w, cx| {
            // A control inside the row has already taken the press.
            let alt = e.modifiers == Modifiers::alt() && !w.default_prevented();
            let _ = down.update(cx, |s, _| s.alt_press(alt.then_some((tab, id))));
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            let _ = up.update(cx, |s, cx| {
                if s.alt_press(None) == Some((tab, id)) {
                    s.mark_unread(tab, id, cx);
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            let _ = out.update(cx, |s, _| {
                if let Some(live) = s.live.as_mut() {
                    live.alt_press.take_if(|p| *p == (tab, id));
                }
            });
        })
    }

    fn alt_press(&mut self, press: Option<(Tab, usize)>) -> Option<(Tab, usize)> {
        std::mem::replace(&mut self.live.as_mut()?.alt_press, press)
    }
}

impl Timeline {
    /// Keeps the reader's place when the New line moves from the row at
    /// `old` to the row at `new`. The list anchors on the top row, so only a
    /// line added to or removed from that row, partly scrolled off the top,
    /// would shift what they are reading.
    fn keep_place(&self, old: Option<usize>, new: usize) {
        let top = self.list.logical_scroll_top();
        if old == Some(new) || top.offset_in_item == px(0.) {
            return;
        }
        let offset_in_item = if top.item_ix == new {
            top.offset_in_item + RULE_HEIGHT
        } else if Some(top.item_ix) == old {
            (top.offset_in_item - RULE_HEIGHT).max(px(0.))
        } else {
            return;
        };
        self.list.scroll_to(ListOffset {
            offset_in_item,
            ..top
        });
    }
}
