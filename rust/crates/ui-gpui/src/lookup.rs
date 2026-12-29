//! Server search includes chats and work. Find stays with one tab and its scroll state.
//! Neither the phrase nor any result is written to the saved window layout.
use super::*;
use aulora_chat::Matches;
mod find;
mod scan;
mod work;
pub(super) use find::{Find, layered};
use scan::{Hay, Hits, SHORT, Scan, Snapshot};
use std::sync::Arc;
use work::Destination;
#[cfg(test)]
mod tests;

const CHATS: [Tab; 10] = [
    GENERAL,
    Tab(11),
    DESIGN,
    Tab(12),
    Tab(13),
    Tab(14),
    Tab(15),
    THEO,
    Tab(16),
    Tab(17),
];

struct ResultRow {
    target: Destination,
    preview: SharedString,
    matches: usize,
}

#[derive(Default)]
pub(super) struct Search {
    query: SharedString,
    rows: Vec<ResultRow>,
    index: usize,
    scroll: ScrollHandle,
    pub dirty: bool,
    /// Still looking through long conversations. The rows are the ones from
    /// before.
    scan: Option<Scan>,
    /// Enter was pressed meanwhile, so open the first result once it is there.
    /// Only for this phrase, and while the field has the keyboard.
    open: bool,
}

/// The conversations that were searched lately. They outlast a search, so that
/// opening it again copies nothing.
#[derive(Default)]
pub(super) struct Copies {
    kept: HashMap<drafts::DraftKey, Snapshot>,
    /// Counts the changes in each conversation that its length doesn't show.
    edits: HashMap<drafts::DraftKey, u64>,
    /// How many messages were copied.
    #[cfg(test)]
    copied: usize,
}

impl Copies {
    /// Nothing of a server that someone has left stays in memory.
    pub(super) fn forget(&mut self, slot: usize) {
        self.kept.retain(|(server, _), _| *server != slot);
        self.edits.retain(|(server, _), _| *server != slot);
    }
    #[cfg(test)]
    pub(super) fn holds(&self, slot: usize) -> bool {
        let mut keys = self.kept.keys().chain(self.edits.keys());
        keys.any(|(server, _)| *server == slot)
    }
}

impl Search {
    /// Nobody waits for the results any more. What is on screen by then is out
    /// of date, so the next look at it searches again.
    fn stop(&mut self) {
        if self.scan.take().is_some() {
            self.dirty = true;
        }
        self.open = false;
    }
    /// The window is no longer in front. Nothing opens behind its reader's back.
    pub(super) fn left(&mut self) {
        self.open = false;
    }
    pub(super) fn searching(&self) -> bool {
        self.scan.is_some()
    }
}

struct Message<'a> {
    author: &'static str,
    body: &'a str,
    file: Option<&'static str>,
}

impl Message<'_> {
    fn matches(&self, query: &str) -> bool {
        self.body.to_lowercase().contains(query)
            || self.author.to_lowercase().contains(query)
            || self
                .file
                .is_some_and(|name| name.to_lowercase().contains(query))
    }
    fn preview(&self, query: &str, title: &str) -> SharedString {
        let text = aulora_chat::matching_text(self.body, query)
            .or_else(|| self.file.filter(|name| name.to_lowercase().contains(query)))
            .unwrap_or(self.body);
        if self.author == title {
            excerpt(text).into()
        } else {
            format!("{}: {}", self.author, excerpt(text)).into()
        }
    }
}

fn excerpt(text: &str) -> String {
    text.chars()
        .take(120)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Shell {
    pub(super) fn search_field(w: &mut Window, cx: &mut Context<Self>) -> Entity<input::TextInput> {
        let field = input::field(cx, "search", "Search Ridgeline Studio");
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        let focus = field.focus_handle(cx);
        cx.on_focus(&focus, w, |_, _, cx| cx.notify()).detach();
        cx.on_blur(&focus, w, |_, _, cx| cx.notify()).detach();
        field
    }

    fn message_count(&self, route: Tab) -> usize {
        if route == DESIGN {
            self.design_len()
        } else if let Some(history) = self.views.local_history.get(&(self.server, route)) {
            history.messages().len()
        } else {
            seed(route).len()
        }
    }
    fn search_message(&self, route: Tab, index: usize) -> Message<'_> {
        if route == DESIGN {
            let row = self.design_message(index).unwrap();
            return Message {
                author: chat::PEOPLE[row.author].1,
                body: &row.body,
                file: row.attachment.then_some(chat::GUIDE_NAME),
            };
        }
        let (author, body) =
            if let Some(history) = self.views.local_history.get(&(self.server, route)) {
                let row = &history.messages()[index];
                (row.author, row.body.as_str())
            } else {
                seed(route)[index]
            };
        Message {
            author,
            body,
            file: None,
        }
    }

    pub(super) fn message_matches(&self, route: Tab, query: &str) -> Option<Matches> {
        if query.is_empty() {
            return None;
        }
        Matches::new(
            (0..self.message_count(route))
                .filter(|&i| self.search_message(route, i).matches(query))
                .collect(),
        )
    }

    /// The same messages for a search on another thread.
    fn hays(&mut self, route: Tab) -> Arc<Vec<Hay>> {
        let count = self.message_count(route);
        let first = (route == DESIGN).then(|| self.messages.first()).flatten();
        let key = (self.server, route);
        let edits = self.copies.edits.get(&key).copied().unwrap_or_default();
        let stamp = (count, first.map(|message| message.id), edits);
        if let Some(copy) = self.copies.kept.get(&key)
            && copy.stamp == stamp
        {
            return copy.hays.clone();
        }
        let hays = Arc::new(self.copy_messages(route, count));
        #[cfg(test)]
        {
            self.copies.copied += count;
        }
        let copy = Snapshot {
            stamp,
            hays: hays.clone(),
        };
        // They are large, so keep only those of one server.
        self.copies.kept.retain(|(server, _), _| *server == key.0);
        self.copies.kept.insert(key, copy);
        hays
    }

    /// A message of this conversation has changed or is new.
    pub(super) fn message_changed(&mut self, key: drafts::DraftKey) {
        self.lookup.dirty = true;
        *self.copies.edits.entry(key).or_default() += 1;
    }

    fn copy_messages(&self, route: Tab, count: usize) -> Vec<Hay> {
        (0..count)
            .map(|index| {
                let message = self.search_message(route, index);
                Hay {
                    author: message.author,
                    body: match self.design_message(index) {
                        // Shares the text.
                        Some(row) if route == DESIGN => row.body.clone(),
                        _ => message.body.to_owned().into(),
                    },
                    file: message.file,
                }
            })
            .collect()
    }

    #[cfg(test)]
    fn conversation_result(&self, route: Tab, query: &str) -> Option<ResultRow> {
        self.conversation_row(route, query, self.message_matches(route, query))
    }

    fn conversation_row(
        &self,
        route: Tab,
        query: &str,
        found: Option<Matches>,
    ) -> Option<ResultRow> {
        if let Some(draft) = self.views.drafts.get(&(self.server, route))
            && let Some(text) = aulora_chat::matching_text(draft, query)
        {
            return Some(ResultRow {
                target: Destination::Page(route),
                preview: format!("Draft: {}", excerpt(text)).into(),
                matches: 0,
            });
        }
        let title = navigation::title(route).to_lowercase();
        if let Some(found) = found {
            let message = self.search_message(route, found.current());
            return Some(ResultRow {
                target: Destination::Page(route),
                preview: message.preview(query, navigation::title(route)),
                matches: found.len(),
            });
        }
        let title_hit = title.contains(query)
            || (!matches!(route, THEO | Tab(15..=17))
                && query
                    .strip_prefix('#')
                    .is_some_and(|q| title.starts_with(q)));
        title_hit.then(|| ResultRow {
            target: Destination::Page(route),
            preview: "".into(),
            matches: 0,
        })
    }

    fn search_open(&self, w: &Window, cx: &App) -> bool {
        self.live.is_none()
            && self.popup.is_none()
            && self.stands_in(cx).is_none()
            && self.search.focus_handle(cx).is_focused(w)
            && !self.search.read(cx).content.trim().is_empty()
    }

    pub(super) fn refresh_lookup(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.search_open(w, cx) {
            let content = self.search.read(cx).content.clone();
            if self.lookup.query != content || self.lookup.dirty {
                self.search_for(content, w, cx);
            }
        } else {
            self.lookup.stop();
        }
        if !self.views.finds.is_empty() && !self.detached {
            let width = self.width(w);
            let columns = self.columns(width);
            for (pane, _) in columns.iter() {
                if !columns.collapsed(width) || pane == self.workspace.focused() {
                    let tab = self.workspace.root().leaf(pane).unwrap().active();
                    self.refresh_find(tab, w, cx);
                }
            }
        }
    }

    fn search_for(&mut self, content: SharedString, w: &Window, cx: &mut Context<Self>) {
        let query = content.trim().to_lowercase();
        let same = self.lookup.query == content;
        self.lookup.query = content;
        self.lookup.dirty = false;
        // Enter was meant for the phrase that was there then.
        self.lookup.open &= same;
        let mut chats = CHATS.to_vec();
        chats.retain(|route| self.has_sample(*route, cx));
        let count: usize = chats.iter().map(|route| self.message_count(*route)).sum();
        if count > SHORT {
            let chats = chats.into_iter().map(|route| (route, self.hays(route)));
            let chats = chats.collect();
            let phrase = query.clone();
            let scan = Scan::start(chats, query, w, cx, move |shell, hits, w, cx| {
                shell.found(&phrase, hits, same, w, cx)
            });
            self.lookup.scan = Some(scan);
            return;
        }
        // The results are there now, and so is the choice.
        self.lookup.open = false;
        let rows = |route| {
            let found = self.message_matches(route, &query);
            found.map_or_else(Vec::new, |found| found.rows().to_vec())
        };
        let hits: Hits = chats
            .into_iter()
            .map(|route| (route, rows(route)))
            .collect();
        self.show_results(&query, hits, same, cx);
    }

    /// A search on the other thread is over. Its phrase, the messages or the
    /// servers can have changed since, and then the next frame searches again.
    fn found(
        &mut self,
        query: &str,
        hits: Hits,
        same: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search_open(w, cx) {
            return self.lookup.stop();
        }
        if self.is_outdated(cx) {
            // Enter still counts if the phrase is the same.
            self.lookup.dirty = true;
            self.lookup.scan = None;
            return;
        }
        self.show_results(query, hits, same, cx);
        let first = self.lookup.rows.get(self.lookup.index);
        let first = first.map(|row| row.target);
        if std::mem::take(&mut self.lookup.open)
            && let Some(target) = first
        {
            self.open_result(target, w, cx);
        }
    }

    /// Whether the results on screen are for something else than what is asked
    /// now.
    fn is_outdated(&self, cx: &App) -> bool {
        self.lookup.dirty || self.lookup.query != self.search.read(cx).content
    }

    /// A press on a result. During the next search the old ones are still on
    /// screen, but no answer to it.
    fn press_result(&mut self, target: Destination, w: &mut Window, cx: &mut Context<Self>) {
        if !self.lookup.searching() && !self.is_outdated(cx) {
            self.open_result(target, w, cx);
        }
    }

    /// `same` keeps the chosen row, as only what is behind the results changed.
    fn show_results(&mut self, query: &str, hits: Hits, same: bool, cx: &App) {
        let chats = hits.into_iter();
        let mut rows: Vec<_> = chats
            .filter_map(|(route, found)| self.conversation_row(route, query, Matches::new(found)))
            .collect();
        self.work_results(query, &mut rows, cx);
        self.feature_results(query, &mut rows, cx);
        let search = &mut self.lookup;
        search.index = same
            .then(|| search.rows.get(search.index))
            .flatten()
            .and_then(|old| rows.iter().position(|r| r.target == old.target))
            .unwrap_or(0);
        search.rows = rows;
        search.scroll.scroll_to_item(search.index);
        search.scan = None;
    }

    fn open_result(&mut self, target: Destination, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.lookup.rows.iter().find(|row| row.target == target) else {
            return;
        };
        let route = target.route();
        let phrase = (row.matches != 0).then(|| self.lookup.query.clone());
        if let Destination::Found(page) = target {
            let server = self.server_info(cx).id.clone();
            let _lent = self.lend(page, "Feature::search", cx);
            features::search(page, &server, self.lookup.query.trim(), cx);
        }
        self.visit(route, false, false, false, w, cx);
        self.search.update(cx, |f, cx| f.reset(w, cx));
        self.lookup = Search::default();
        if let Some(phrase) = phrase {
            self.open_find(Some(phrase), w, cx);
        } else {
            self.reveal_result(target, w, cx);
        }
    }

    pub(super) fn lookup_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.search.focus_handle(cx).is_focused(w) && m == Modifiers::default() {
            if key == "escape" {
                self.search.update(cx, |f, cx| f.reset(w, cx));
                self.lookup = Search::default();
                w.focus(&self.target(self.workspace.current().active(), cx), cx);
                return true;
            }
            if self.search_open(w, cx) && matches!(key, "up" | "down" | "enter") {
                self.refresh_lookup(w, cx);
                let search = &mut self.lookup;
                if search.searching() {
                    // The rows on screen answer an older question.
                    search.open |= key == "enter";
                    return true;
                }
                let count = search.rows.len();
                if count == 0 {
                    return true;
                }
                let index = search.index;
                if key == "enter" {
                    let target = search.rows[index].target;
                    self.open_result(target, w, cx);
                } else {
                    search.index = (index + if key == "up" { count - 1 } else { 1 }) % count;
                    search.scroll.scroll_to_item(search.index);
                    cx.notify();
                }
                return true;
            }
        }
        self.find_key(key, m, w, cx)
    }

    pub(super) fn search_panel(&self, w: &Window, cx: &Context<Self>) -> Option<Control> {
        if !self.search_open(w, cx) {
            return None;
        }
        let colors = self.colors();
        let search = &self.lookup;
        let (left, width) = navigation::search_bounds(w.viewport_size().width);
        Some(
            col()
                .absolute()
                .top(s(12))
                .left(left)
                .id("conversation-results")
                .stable("conversation-results")
                .role(Role::ListBox)
                .aria_label("Search results")
                .w(width)
                .max_h(s(84))
                .occlude()
                .overflow_y_scroll()
                .track_scroll(&search.scroll)
                .p_1()
                .rounded(s(2))
                .bg(c(colors.surface_1))
                .border_1()
                .border_color(c(colors.border))
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if e.position.y >= s(12) && this.search.focus_handle(cx).is_focused(w) {
                        w.focus(&this.target(this.workspace.current().active(), cx), cx);
                    }
                }))
                .when(search.rows.is_empty(), |x| {
                    let state = if search.searching() {
                        "Searching…"
                    } else {
                        "No matches"
                    };
                    x.child(label(state).p_3().text_color(c(colors.text_muted)))
                })
                .children(search.rows.iter().enumerate().map(|(i, result)| {
                    let target = result.target;
                    let name = target.label();
                    let selected = search.index == i;
                    let count = if result.matches > 1 {
                        format!("{} matches", result.matches)
                    } else {
                        String::new()
                    };
                    col()
                        .id(("conversation-result", i))
                        .stable(format!("conversation-result.{i}"))
                        .role(Role::ListBoxOption)
                        .aria_selected(selected)
                        .aria_label(format!("{name} {} {count}", result.preview))
                        .flex_none()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .rounded(s(1))
                        .when(!search.searching(), |x| x.cursor_pointer())
                        .when(search.searching(), |x| {
                            x.opacity(0.6).a11y_synthetic_children(document::disable)
                        })
                        .when(selected, |x| {
                            x.bg(c(colors.surface_3)).aria_active_descendant()
                        })
                        .hover(|x| x.bg(c(colors.surface_2)))
                        .child(
                            row()
                                .justify_between()
                                .child(bold(name).min_w_0().truncate())
                                .when(!count.is_empty(), |x| {
                                    x.child(tiny(count).text_color(c(colors.text_muted)))
                                }),
                        )
                        .when(!result.preview.is_empty(), |x| {
                            x.child(
                                label(result.preview.clone())
                                    .truncate()
                                    .text_color(c(colors.text_muted)),
                            )
                        })
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.press_result(target, w, cx)),
                        )
                })),
        )
    }
}

fn seed(route: Tab) -> &'static [(&'static str, &'static str)] {
    fixture::conversation(route).map_or(&[], aulora_chat::Conversation::sample_messages)
}
