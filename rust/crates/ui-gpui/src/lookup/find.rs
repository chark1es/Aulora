use super::*;
use std::ops::Range;

type Highlight = (Range<usize>, HighlightStyle);

/// Lays Find's highlights over existing formatting. `StyledText` takes sorted
/// ranges that don't overlap, and keeps only the last set it is given.
pub(crate) fn layered(base: &[Highlight], found: &[Highlight]) -> Vec<Highlight> {
    let mut cuts: Vec<_> = base
        .iter()
        .chain(found)
        .flat_map(|(range, _)| [range.start, range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|cut| {
            let mut styles = base
                .iter()
                .chain(found)
                .filter(|(range, _)| range.start <= cut[0] && cut[1] <= range.end)
                .map(|(_, style)| *style);
            let first = styles.next()?;
            Some((
                cut[0]..cut[1],
                styles.fold(first, HighlightStyle::highlight),
            ))
        })
        .collect()
}

pub(crate) struct Find {
    pub field: Entity<input::TextInput>,
    _observe: Subscription,
    origin: Option<FocusHandle>,
    query: String,
    count: usize,
    /// A message changed in place, so the count alone can't tell.
    pub dirty: bool,
    first_id: Option<usize>,
    pub(super) matches: Option<Matches>,
    /// Still looking through a long conversation.
    scan: Option<Scan>,
    /// The phrase is new, so go to its first match once there is one.
    reveal: bool,
    /// Next and previous, pressed before there was anything to go to.
    steps: Vec<bool>,
}

impl Find {
    pub(crate) fn searching(&self) -> bool {
        self.scan.is_some()
    }
    #[cfg(test)]
    pub(crate) fn found(&self) -> Option<&Matches> {
        self.matches.as_ref()
    }
    fn clear(&mut self) {
        self.query.clear();
        self.matches = None;
        self.scan = None;
        self.reveal = false;
        self.steps.clear();
    }
}

impl Shell {
    pub(crate) fn open_find(
        &mut self,
        phrase: Option<SharedString>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.detached {
            return;
        }
        let tab = self.workspace.current().active();
        let route = self.views.routes[&tab];
        // A registered feature's screen brings its own Find.
        if self.views.screens.contains_key(&tab)
            || route != ROADMAP && (self.live.is_some() || !CHATS.contains(&route))
        {
            return;
        }
        self.directory_overlay = None;
        let origin = w.focused(cx).unwrap_or_else(|| self.target(tab, cx));
        let find = self.views.finds.entry(tab).or_insert_with(|| {
            let field = input::field(cx, "find", "Find");
            field.update(cx, |f, _| f.id = chat::view_id(tab, "find"));
            let observe = cx.observe(&field, |_, _, cx| cx.notify());
            Find {
                field,
                _observe: observe,
                origin: None,
                query: String::new(),
                count: 0,
                dirty: false,
                first_id: None,
                matches: None,
                scan: None,
                reveal: false,
                steps: Vec::new(),
            }
        });
        if phrase.is_some() || find.origin.is_none() {
            find.origin = Some(origin);
            find.clear();
        }
        find.field.update(cx, |field, cx| {
            if let Some(phrase) = phrase {
                field.restore(phrase, cx);
            }
            field.select_all(&input::SelectAll, w, cx);
        });
        w.focus(&find.field.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_find(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.views.finds.get_mut(&tab) else {
            return;
        };
        find.clear();
        let target = find
            .origin
            .take()
            .filter(|h| h.is_rendered(w))
            .unwrap_or_else(|| self.target(tab, cx));
        w.focus(&target, cx);
        cx.notify();
    }

    /// Re-scan only on edits or history changes, never on a scroll frame.
    pub(crate) fn refresh_find(&mut self, tab: Tab, w: &Window, cx: &mut Context<Self>) {
        let Some(find) = self
            .views
            .finds
            .get(&tab)
            .filter(|find| find.origin.is_some())
        else {
            return;
        };
        let input = find.field.read(cx);
        if input.marked_range.is_some() {
            return;
        }
        let query = input.content.trim().to_lowercase();
        let route = self.views.routes[&tab];
        let count = self.message_count(route);
        let changed = query != find.query;
        if !changed && !find.dirty && count == find.count {
            return;
        }
        // Local rows never move. The Design reader diagnostic can
        // also insert older messages ahead of the original first row.
        let first_id = if route == DESIGN {
            self.messages.first().map(|m| m.id)
        } else {
            None
        };
        let before = find.matches.as_ref().filter(|_| !changed);
        let keep = before.map(|before| {
            let shift = if first_id != find.first_id {
                self.messages
                    .iter()
                    .position(|m| Some(m.id) == find.first_id)
                    .unwrap_or_default()
            } else {
                0
            };
            before.current() + shift
        });
        let find = self.views.finds.get_mut(&tab).unwrap();
        find.query = query.clone();
        find.count = count;
        find.dirty = false;
        find.first_id = first_id;
        find.scan = None;
        if changed {
            find.reveal = true;
            find.steps.clear();
        }
        if route != ROADMAP && count > SHORT && !query.is_empty() {
            if changed {
                find.matches = None;
            }
            let messages = vec![(route, self.hays(route))];
            let scan = Scan::start(messages, query, w, cx, move |shell, hits, _, _| {
                if let Some(find) = shell.views.finds.get_mut(&tab)
                    && find.dirty
                {
                    // A message has changed since. The next frame looks again.
                    find.scan = None;
                    return;
                }
                let found = hits.into_iter().next().and_then(|it| Matches::new(it.1));
                shell.show_matches(tab, found, keep);
            });
            self.views.finds.get_mut(&tab).unwrap().scan = Some(scan);
            return;
        }
        let matches = if route == ROADMAP {
            let mut matches = Matches::new(document::paper_matches(&query));
            if let Some(found) = &mut matches {
                found.step(true);
            }
            matches
        } else {
            self.message_matches(route, &query)
        };
        self.show_matches(tab, matches, keep);
    }

    /// `keep` is the row to stay on, as only the conversation has changed.
    fn show_matches(&mut self, tab: Tab, mut matches: Option<Matches>, keep: Option<usize>) {
        let Some(find) = self.views.finds.get_mut(&tab) else {
            return;
        };
        let steps = std::mem::take(&mut find.steps);
        let reveal = std::mem::take(&mut find.reveal) || !steps.is_empty();
        if let Some(found) = &mut matches {
            if let Some(row) = keep {
                found.select(row);
            }
            for newer in steps {
                found.step(newer);
            }
        }
        find.matches = matches;
        find.scan = None;
        if reveal {
            self.reveal_match(tab);
        }
    }

    fn reveal_match(&self, tab: Tab) {
        let Some(found) = &self.views.finds[&tab].matches else {
            return;
        };
        let index = found.current();
        let list = match self.views.routes[&tab] {
            ROADMAP => return self.show_paper_match(tab, index),
            DESIGN => &self.views.timelines[&tab].list,
            _ => {
                let Some(list) = &self.views.editors[&tab].local_list else {
                    return;
                };
                list
            }
        };
        // A distant virtualized row may have no measured height yet.
        list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
    }

    fn step_find(&mut self, tab: Tab, newer: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.refresh_find(tab, w, cx);
        let Some(find) = self.views.finds.get_mut(&tab) else {
            return;
        };
        if find.searching() {
            find.steps.push(newer);
        } else if let Some(found) = &mut find.matches {
            found.step(newer);
        }
        w.focus(&find.field.focus_handle(cx), cx);
        self.reveal_match(tab);
        cx.notify();
    }

    /// Mod+F, for whatever the focused tab shows (I-16).
    pub(crate) fn start_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        let tab = self.workspace.current().active();
        if let Some(screen) = self.views.screens.get(&tab).cloned() {
            let _lent = self.lend(self.views.routes[&tab], "Screen::find", cx);
            screen.find(w, cx);
            return;
        }
        let filter = match self.views.routes[&tab] {
            BOARD => Some(self.views.boards[&tab].fields()[0]),
            MEETINGS => Some(self.views.schedules[&tab].fields()[0]),
            _ => None,
        };
        if let Some(field) = filter {
            w.focus(&field.focus_handle(cx), cx);
            field.update(cx, |f, cx| f.select_all(&input::SelectAll, w, cx));
        } else {
            self.open_find(None, w, cx);
        }
    }

    /// Find next and previous work while the find bar is open.
    pub(crate) fn repeat_find(
        &mut self,
        next: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = self.workspace.current().active();
        let open = self
            .views
            .finds
            .get(&tab)
            .is_some_and(|find| find.origin.is_some());
        if open {
            self.step_find(tab, next, w, cx);
        }
        open
    }

    pub(super) fn find_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = self.workspace.current().active();
        let Some(find) = self.views.finds.get(&tab).filter(|f| f.origin.is_some()) else {
            return false;
        };
        let in_field = find.field.focus_handle(cx).is_focused(w);
        let plain = m == Modifiers::default();
        if in_field && key == "enter" && (plain || m == Modifiers::shift()) {
            self.step_find(tab, !m.shift, w, cx);
        } else if in_field && key == "escape" && plain {
            self.close_find(tab, w, cx);
        } else {
            return false;
        }
        true
    }

    pub(crate) fn find_query(&self, tab: Tab) -> Option<&str> {
        let find = self.views.finds.get(&tab)?;
        (!find.query.is_empty()).then_some(&find.query)
    }

    pub(crate) fn found_ranges(
        &self,
        tab: Tab,
        index: usize,
        text: &str,
        paper: bool,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(query) = self.find_query(tab) else {
            return vec![];
        };
        let current = self.views.finds[&tab]
            .matches
            .as_ref()
            .is_some_and(|found| found.current() == index);
        let colors = self.colors();
        let style = HighlightStyle {
            background_color: Some(
                c(if paper {
                    colors.shade
                } else {
                    colors.surface_3
                })
                .into(),
            ),
            underline: current.then_some(UnderlineStyle {
                color: Some(c(if paper { colors.ink } else { colors.text }).into()),
                thickness: px(2.),
                wavy: false,
            }),
            ..Default::default()
        };
        aulora_chat::match_ranges(text, query)
            .into_iter()
            .map(|range| (range, style))
            .collect()
    }

    pub(crate) fn found_text(
        &self,
        tab: Tab,
        index: usize,
        text: impl Into<SharedString>,
        paper: bool,
    ) -> StyledText {
        let text = text.into();
        let ranges = self.found_ranges(tab, index, &text, paper);
        StyledText::new(text).with_highlights(ranges)
    }

    pub(crate) fn find_bar(&self, tab: Tab, cx: &Context<Self>) -> Option<Div> {
        let find = self.views.finds.get(&tab).filter(|f| f.origin.is_some())?;
        let colors = self.colors();
        let count: SharedString = match &find.matches {
            Some(found) => format!("{} of {}", found.position(), found.len()).into(),
            None if find.query.is_empty() => "".into(),
            None if find.searching() => "Searching…".into(),
            None => "No matches".into(),
        };
        let step = |next, name, glyph| {
            let id = chat::view_id(tab, name);
            button(colors, name, glyph)
                .stable(id)
                .on_click(cx.listener(move |this, _, w, cx| this.step_find(tab, next, w, cx)))
        };
        Some(
            row()
                .flex_none()
                .h(s(11))
                .gap_1()
                .px_2()
                .bg(c(colors.surface_1))
                .border_b_1()
                .border_color(c(colors.border))
                .text_color(c(colors.text_muted))
                .child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .border_1()
                        .border_color(c(colors.control))
                        .bg(c(colors.surface_2))
                        .rounded(s(1))
                        .h(s(8))
                        .px_2()
                        .text_color(c(colors.text))
                        .child(input::themed(&find.field, colors, cx)),
                )
                .child(
                    tiny(count.clone())
                        .id(("find-count", tab.0 as usize))
                        .stable(chat::view_id(tab, "find-count"))
                        .role(Role::Status)
                        .aria_label(count)
                        .a11y_synthetic_children(|b| {
                            b.parent_node().set_live(accesskit::Live::Polite)
                        })
                        .mx_1(),
                )
                .when(find.matches.as_ref().is_some_and(|m| m.len() > 1), |x| {
                    x.child(step(false, "Previous match", "up")).child(step(
                        true,
                        "Next match",
                        "down",
                    ))
                })
                .child(
                    button(colors, "Close find", "x")
                        .stable(chat::view_id(tab, "Close find"))
                        .on_click(cx.listener(move |this, _, w, cx| this.close_find(tab, w, cx))),
                ),
        )
    }
}
