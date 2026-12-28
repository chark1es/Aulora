//! Search the same server models the open tabs are displaying. A result
//! identifies a record, so moving a card or inserting an earlier appointment
//! cannot change what an already painted row opens.
use super::*;
use aulora_notes::Section;
use aulora_schedule::Kind;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Destination {
    Page(Tab),
    Review(usize),
    Card(aulora_board::CardId),
    Note(aulora_notes::EntryId),
    Schedule(Tab, aulora_schedule::EntryId),
}

impl Destination {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Note(_) => "Notes",
            _ => navigation::title(self.route()),
        }
    }

    pub(super) fn route(self) -> Tab {
        match self {
            Self::Page(route) | Self::Schedule(route, _) => route,
            Self::Review(_) => GITHUB,
            Self::Card(_) => BOARD,
            Self::Note(_) => NOTES,
        }
    }
}

impl ResultRow {
    fn item(target: Destination, preview: impl Into<SharedString>) -> Self {
        Self {
            target,
            preview: preview.into(),
            matches: 0,
        }
    }
}

impl Shell {
    pub(super) fn work_results(&self, query: &str, rows: &mut Vec<ResultRow>, cx: &App) {
        use Destination::*;
        for route in [BOARD, NOTES, CALENDAR, MEETINGS, GITHUB, GUIDE, INBOX] {
            let title = navigation::title(route);
            if title.to_lowercase().contains(query) || (route == NOTES && "notes".contains(query)) {
                rows.push(ResultRow::item(Page(route), ""));
            }
        }
        let found = document::paper_matches(query);
        if let Some(&index) = found.first() {
            let text = document::paper_blocks().nth(index).unwrap();
            rows.push(ResultRow {
                target: Page(ROADMAP),
                preview: if index == 0 {
                    "".into()
                } else {
                    excerpt(text).into()
                },
                matches: found.len(),
            });
        }
        for (index, (source, title, detail)) in preview::REVIEWS.into_iter().enumerate() {
            if [source, title, detail]
                .iter()
                .any(|part| part.to_lowercase().contains(query))
            {
                rows.push(ResultRow::item(
                    Review(index),
                    format!("{source} · {title}"),
                ));
            }
        }
        let board = &self.boards.read(cx)[self.server];
        for card in board.cards().iter().filter(|card| card.matches(query)) {
            let title = aulora_chat::matching_text(&card.title, query).unwrap_or(&card.title);
            let preview = match card.owner {
                Some(name) if !card.title.to_lowercase().contains(query) => {
                    format!("{name} · {}", excerpt(title))
                }
                _ => excerpt(title),
            };
            rows.push(ResultRow::item(Card(card.id), preview));
        }
        let notes = &self.notes.read(cx)[self.server];
        for entry in Section::ALL
            .into_iter()
            .flat_map(|section| notes.entries(section))
        {
            if let Some(text) = aulora_chat::matching_text(entry.text(), query) {
                rows.push(ResultRow::item(Note(entry.id()), excerpt(text)));
            }
        }
        // A meeting also appears in the calendar. List it only once.
        for entry in self.schedules.read(cx)[self.server].entries() {
            if entry.matches(query) || entry.notes.to_lowercase().contains(query) {
                let route = if entry.kind == Kind::Meeting {
                    MEETINGS
                } else {
                    CALENDAR
                };
                let title = aulora_chat::matching_text(&entry.title, query).unwrap_or(&entry.title);
                rows.push(ResultRow::item(
                    Schedule(route, entry.id),
                    format!("{} · {}", entry.date, excerpt(title)),
                ));
            }
        }
    }

    pub(super) fn reveal_result(
        &mut self,
        target: Destination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.workspace.current().active();
        match target {
            Destination::Page(_) => {}
            Destination::Review(index) => {
                self.views.reviews.insert(tab, index);
                cx.notify();
            }
            Destination::Card(id) => self.reveal_card(tab, id, w, cx),
            Destination::Note(id) => {
                if self.notes.read(cx)[self.server].get(id).is_some() {
                    self.views.notes[&tab].reveal_entry(id, w, cx);
                }
            }
            Destination::Schedule(_, id) => self.reveal_schedule_entry(tab, id, w, cx),
        }
    }
}
