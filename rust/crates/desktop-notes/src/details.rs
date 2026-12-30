//! What is beside a note: its folder, its tags and its links, or what happened to it.

use aulora_api::{Id, notes::DeleteNote};
use aulora_notebook::{Act, Against, Doing, Notebook, Page, words};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{AnyElement, Context, Div, Role, Stateful, Toggled, div, prelude::*};

use crate::{
    list::dot,
    moment, named,
    note::{NoteView, Side},
};

/// A panel can't be a second document.
const LINKS: usize = 50;

impl NoteView {
    pub fn side(
        &self,
        side: Side,
        book: &Notebook,
        page: &Page,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let title = match side {
            Side::Details => "Details",
            Side::History => "History",
        };
        let close = self.button("side.close", "Close", Kind::Quiet, cx, |this, _, cx| {
            this.close_side(cx);
            cx.notify();
        });
        let body = match side {
            Side::Details => self.details(book, page, cx),
            Side::History => self.history(page, cx),
        };
        div()
            .id(self.control("side"))
            .accessibility_id(self.control("side"))
            .role(Role::Complementary)
            .aria_label(title)
            .track_focus(&self.side_focus)
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .w(kit::space(72))
            .h_full()
            .p_4()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(kit::color(colors.border))
            .bg(kit::color(colors.surface_1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(kit::section(self.control("side.title"), title)),
                    )
                    .child(close),
            )
            .children(body)
    }

    /// One choice of several. Without the right to choose, it only says how it is.
    fn option(
        &self,
        name: &str,
        words: String,
        (on, single): (bool, bool),
        edits: bool,
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let look = kit::Row {
            chosen: on,
            ..kit::Row::default()
        };
        let role = if single {
            Role::RadioButton
        } else {
            Role::CheckBox
        };
        let toggled = if on { Toggled::True } else { Toggled::False };
        kit::row(colors, self.control(name), words.clone(), words, look)
            .role(role)
            .aria_toggled(toggled)
            .when(on, |x| x.child("✓"))
            .when(edits, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| does(this, cx)))
            })
            .when(!edits, |x| x.cursor_default())
    }

    fn details(&self, book: &Notebook, page: &Page, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let now = self.now(cx);
        let edits = book.now_may(Doing::Edit, now);
        let deletes = book.now_may(Doing::Delete, now);
        let mut all: Vec<AnyElement> = vec![
            kit::note(colors, self.control("details.readers"), words::READERS).into_any_element(),
        ];
        let summary = book.summary(&self.id);
        let Some(note) = summary.or(page.note().map(|note| &note.summary)) else {
            return all;
        };
        if let Err(why) = &edits {
            all.push(
                kit::note(colors, self.control("details.why"), why.clone()).into_any_element(),
            );
        }
        let edits = edits.is_ok();
        let head = |key: &str, words: &'static str| {
            let title = kit::section(self.control(key), words);
            div().mt_3().child(title).into_any_element()
        };
        let places = book.places();
        all.push(head("details.folder", "Folder"));
        let none = (None, "Without a folder".to_owned(), 0);
        let folders = places.folders.iter().map(|branch| {
            let name = named(&branch.folder.name, "folder");
            (Some(branch.folder.id.clone()), name, branch.depth)
        });
        let folders = [none].into_iter().chain(folders);
        let folders = folders.map(|(folder, name, depth)| {
            let on = note.folder == folder;
            let key = folder.as_ref().map_or("none", Id::as_str);
            let key = format!("folder.{key}");
            let depth = u16::try_from(depth.min(6)).unwrap_or(6);
            self.option(&key, name, (on, true), edits, cx, move |this, cx| {
                let folder = folder.clone();
                this.act(cx, |book, note, now| book.file(note, folder, now));
            })
            .pl(kit::space(2 + depth * 3))
        });
        all.push(
            div()
                .id(self.control("folders"))
                .flex_none()
                .max_h(kit::space(60))
                .overflow_y_scroll()
                .children(folders.collect::<Vec<_>>())
                .into_any_element(),
        );
        if !places.tags.is_empty() {
            all.push(head("details.tags", "Tags"));
            let tags = places.tags.iter().map(|(tag, _)| {
                let on = note.tags.contains(&tag.id);
                let key = format!("tag.{}", tag.id);
                let id = tag.id.clone();
                let name = named(&tag.name, "tag");
                self.option(&key, name, (on, false), edits, cx, move |this, cx| {
                    this.act(cx, |book, note, now| book.tag(note, &id, !on, now));
                })
                .child(dot(&tag.color, colors))
            });
            all.push(
                div()
                    .id(self.control("tags"))
                    .flex_none()
                    .max_h(kit::space(60))
                    .overflow_y_scroll()
                    .children(tags.collect::<Vec<_>>())
                    .into_any_element(),
            );
        }
        let links = self.prose.links(colors);
        if !links.is_empty() {
            all.push(head("details.links", "Links"));
            let more = links.len().saturating_sub(LINKS);
            for (at, link) in links.into_iter().take(LINKS).enumerate() {
                let key = format!("link.{at}");
                let address = link.clone();
                let button = self.button(&key, link, Kind::Quiet, cx, move |this, _, cx| {
                    this.host.open_external(&address, cx);
                });
                all.push(button.w_full().justify_start().into_any_element());
            }
            if more > 0 {
                let words = format!("{more} more are in the text.");
                all.push(kit::note(colors, self.control("links.more"), words).into_any_element());
            }
        }
        all.push(head("details.more", "More"));
        if edits {
            let archived = note.archived;
            let words = if archived {
                "Bring back from the archive"
            } else {
                "Archive"
            };
            let button = self.button("archive", words, Kind::Other, cx, move |this, _, cx| {
                this.archive(!archived, cx);
            });
            all.push(button.into_any_element());
        }
        if deletes.is_ok() {
            // The text that stands here can be older than what the library knows.
            let own = page.note().map(|own| own.summary.revision);
            let seen = own.unwrap_or(note.revision);
            let button = self.button("delete", "Delete", Kind::Other, cx, move |this, w, cx| {
                let ask = (
                    "Delete this note?",
                    "Its history goes with it. It can’t be brought back. An archived note can.",
                    "Delete the note",
                );
                this.ask(ask, seen, w, cx, |this, seen, cx| {
                    this.act(cx, |book, note, now| {
                        let (note, revision) = (note.clone(), Some(seen));
                        book.act(Act::from(DeleteNote { note, revision }), now)
                    });
                });
            });
            all.push(button.into_any_element());
        }
        all
    }

    fn history(&self, page: &Page, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let id = self.control("history.hint");
        let hint = kit::note(colors, id, "The last 100 changes are kept.");
        let mut all = vec![hint.into_any_element()];
        let Some(history) = page.history() else {
            return all;
        };
        let picked = history.picked().map(|(number, _)| number);
        let Some(entries) = history.entries() else {
            let (words, problem) = match history.problem() {
                Some(why) => (why.to_owned(), true),
                None => ("Loading…".into(), false),
            };
            let status = kit::status(colors, self.control("history.state"), words, problem);
            all.push(status.into_any_element());
            if problem {
                let again = self.button(
                    "history.again",
                    "Try again",
                    Kind::Other,
                    cx,
                    |this, _, cx| {
                        this.with(cx, |book, note, now| book.look_again(note, now));
                    },
                );
                all.push(again.into_any_element());
            }
            return all;
        };
        if picked.is_some() {
            let back = self.button(
                "history.back",
                "Back to the note",
                Kind::Quiet,
                cx,
                |this, _, cx| {
                    this.with(cx, |book, note, now| book.stop_comparing(note, now));
                },
            );
            all.push(back.into_any_element());
        }
        let model = self.model.read(cx);
        for entry in entries {
            let number = entry.number;
            let who = model.called(&entry.actor, cx);
            let (what, when) = (words::action(entry.action), moment(entry.at));
            let chosen = picked == Some(number);
            let spoken = format!("{what} by {who}, {when}");
            let id = self.control(&format!("version.{number}"));
            let row = kit::entry(colors, id, spoken)
                .aria_selected(chosen)
                .when(chosen, |x| x.bg(kit::color(colors.surface_3)))
                .child(format!("{what} by {who}"))
                .child(kit::muted(colors, when))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.with(cx, |book, note, now| {
                        book.compare(note, number, Against::Before, now)
                    });
                }));
            all.push(row.into_any_element());
        }
        all
    }
}
