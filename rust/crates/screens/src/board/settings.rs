//! The list of boards, and everything about a board that isn't a card: its menu, name,
//! columns, labels and people, what a filter shows, and the search over all boards.

use aulora_api::{
    Id,
    board::{Board, BoardSummary},
};
use aulora_boards::{BoardSpot, COLORS, Open};
use aulora_client_board::Filter;

use super::{
    Act, Ask, List, Pane, Seen, Text, one, tile,
    words::{PRIORITIES, freshness, many, priority, state},
};

/// What the colors are called, in the order of [`COLORS`].
const COLOR_NAMES: [&str; COLORS.len()] = [
    "Orange", "Blue", "Green", "Yellow", "Purple", "Pink", "Teal", "Gray",
];

fn color_name(color: &str) -> &'static str {
    let at = COLORS
        .iter()
        .position(|own| own.eq_ignore_ascii_case(color));
    at.and_then(|at| COLOR_NAMES.get(at).copied())
        .unwrap_or("Another color")
}

fn named(board: &BoardSummary) -> &str {
    if board.name.is_empty() {
        "A board that can’t be read"
    } else {
        &board.name
    }
}

/// One thing that a filter lets through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sift {
    Person(Id),
    Nobody,
    Label(String),
    Priority(aulora_api::board::Priority),
}

impl Sift {
    /// Turns it on or off.
    pub(super) fn turn(&self, filter: &mut Filter) {
        match self {
            Self::Person(user) => {
                if !filter.assignees.remove(user) {
                    filter.assignees.insert(user.clone());
                }
            }
            Self::Nobody => filter.unassigned = !filter.unassigned,
            Self::Label(label) => {
                if !filter.labels.remove(label) {
                    filter.labels.insert(label.clone());
                }
            }
            Self::Priority(one) => {
                if filter.priorities.contains(one) {
                    filter.priorities.retain(|own| own != one);
                } else {
                    filter.priorities.push(*one);
                }
            }
        }
    }
}

/// What a filter does, for the line above the columns. Nothing without one.
pub fn sifted(filter: &Filter) -> Option<String> {
    let mut parts = vec![];
    let text = filter.text.trim();
    if !text.is_empty() {
        parts.push(format!("“{text}”"));
    }
    let people = filter.assignees.len() + usize::from(filter.unassigned);
    for (count, one, more) in [
        (people, "person", "people"),
        (filter.labels.len(), "label", "labels"),
        (filter.priorities.len(), "priority", "priorities"),
    ] {
        if count > 0 {
            parts.push(many(count, one, more));
        }
    }
    (!parts.is_empty()).then(|| format!("Only cards with {}", parts.join(", ")))
}

impl Seen<'_> {
    /// The boards that someone may open, or those that are archived.
    pub(super) fn boards(&self, list: &mut List<'_>, archived: bool) {
        let all = self.boards.list();
        for board in all.iter().filter(|board| board.archived == archived) {
            let detail = if board.private { "Private" } else { "" };
            let act = Act::Open(Pane::Board(board.id.clone()));
            list.tap(
                &format!("board {}", board.id),
                named(board),
                detail,
                act,
                "Open",
            );
        }
        let hidden = all.iter().filter(|board| board.archived).count();
        if !archived && hidden > 0 {
            let words = many(hidden, "archived board", "archived boards");
            list.tap("archived", words, "", Act::Open(Pane::Archived), "Open");
        }
    }

    /// What someone reads instead of a list without boards.
    pub(super) fn no_boards(&self, archived: bool) -> Option<String> {
        let is_coming = self.is_online() || self.boards.is_reading();
        if let Some(words) = freshness(self.boards.fresh(), is_coming, self.now.server) {
            return Some(words);
        }
        let mut all = self.boards.list().iter();
        if all.any(|board| board.archived == archived) {
            return None;
        }
        Some(
            if archived {
                "There are no archived boards."
            } else if self.boards.may_create(self.now).is_ok() {
                "There are no boards yet. Make one to sort work into cards and columns."
            } else {
                "There are no boards that you can see. Whoever manages boards can add you to one."
            }
            .into(),
        )
    }

    pub(super) fn menu(&self, list: &mut List<'_>, open: &Open, board: &Board) {
        let id = &board.id;
        self.to_strays(list, id);
        let archived = open.live().map_or(0, |live| live.archived().len());
        if archived > 0 {
            let words = many(archived, "archived card", "archived cards");
            list.tap(
                "cards",
                words,
                "",
                Act::Open(Pane::Stored(id.clone())),
                "Open",
            );
        }
        let private = if board.private {
            format!("Private, {}", many(board.members.len(), "person", "people"))
        } else {
            "Everyone who may see boards".into()
        };
        list.heading("Board");
        for (key, words, detail, pane) in [
            (
                "about",
                "Name and description",
                String::new(),
                Pane::About(id.clone()),
            ),
            (
                "columns",
                "Columns",
                board.columns.len().to_string(),
                Pane::Columns(id.clone()),
            ),
            (
                "labels",
                "Labels",
                board.labels.len().to_string(),
                Pane::Labels(id.clone()),
            ),
            (
                "people",
                "Who can see it",
                private,
                Pane::People(id.clone()),
            ),
        ] {
            list.tap(key, words, detail, Act::Open(pane), "Open");
        }
        if self.may(id, |rights| rights.manage()) {
            let words = if board.archived { "Restore" } else { "Archive" };
            let act = Act::ArchiveBoard(id.clone(), !board.archived);
            list.tap("archive", words, "", act, words);
            let saw = self.boards.board_seen(id).unwrap_or_default();
            let ask = Pane::Ask(Ask::DeleteBoard(id.clone(), saw));
            list.tap("delete", "Delete…", "", Act::Open(ask), "Delete")
                .is_danger = true;
        }
    }

    fn written(&self, open: &Open, spot: &BoardSpot) -> String {
        state(open.form(spot))
            .map(|(words, _)| words)
            .unwrap_or_default()
    }

    /// The name and the description of a board.
    pub(super) fn about(&self, list: &mut List<'_>, open: &Open, board: &Board) {
        let may = self.may(&board.id, |rights| rights.change_board());
        for (key, spot, none) in [
            ("name", BoardSpot::Name, "No name"),
            ("description", BoardSpot::Description, "No description"),
        ] {
            let (text, detail) = (open.text(&spot), self.written(open, &spot));
            let text = if text.trim().is_empty() { none } else { text };
            if may {
                let write = Pane::Write(Text::Board(board.id.clone(), spot));
                list.tap(key, text, detail, Act::Open(write), "Edit");
            } else {
                list.row(key, text, detail);
            }
        }
    }

    pub(super) fn columns(&self, list: &mut List<'_>, open: &Open, board: &Board) {
        let id = &board.id;
        let may = self.may(id, |rights| rights.change_board());
        for column in &board.columns {
            let spot = BoardSpot::Column(column.id.clone());
            let mut detail = match column.wip_limit {
                Some(limit) => format!("At most {}", many(limit as usize, "card", "cards")),
                None => "Any number of cards".into(),
            };
            let unsaved = self.written(open, &spot);
            if !unsaved.is_empty() {
                detail = unsaved;
            }
            let (key, name) = (format!("column {}", column.id), open.text(&spot));
            if may {
                let pane = Pane::Column(id.clone(), column.id.clone());
                list.tap(&key, name, detail, Act::Open(pane), "Change");
            } else {
                list.row(&key, name, detail);
            }
        }
        if may {
            let write = Text::Board(id.clone(), BoardSpot::NewColumn);
            let act = Act::Open(Pane::Write(write));
            list.tap("new", "Add a column", "", act, "Add");
        }
    }

    /// What someone can do with a column.
    pub(super) fn column(&self, list: &mut List<'_>, board: &Board, column: &str) {
        let id = &board.id;
        let found = board.columns.iter().position(|own| own.id == column);
        let Some(at) = found.filter(|_| self.may(id, |rights| rights.change_board())) else {
            return;
        };
        let write = Text::Board(id.clone(), BoardSpot::Column(column.into()));
        list.tap(
            "rename",
            "Rename",
            "",
            Act::Open(Pane::Write(write)),
            "Edit",
        );
        let limit = board.columns[at].wip_limit;
        let detail = limit.map_or("None".into(), |limit| limit.to_string());
        let write = Text::Limit(id.clone(), column.into());
        let act = Act::Open(Pane::Write(write));
        list.tap("limit", "Most cards at once", detail, act, "Change");
        let before = |at: usize| board.columns.get(at).map(|own| own.id.clone());
        let to = |before| Act::MoveColumn(id.clone(), column.into(), before);
        if at > 0 {
            list.tap("left", "Move to the left", "", to(before(at - 1)), "Move");
        }
        if at + 1 < board.columns.len() {
            list.tap("right", "Move to the right", "", to(before(at + 2)), "Move");
        }
        let name = board.columns[at].name.clone();
        let act = Act::RemoveColumn(id.clone(), column.into(), name);
        list.tap(
            "remove",
            "Remove",
            "Only a column without cards",
            act,
            "Remove",
        );
    }

    pub(super) fn labels(&self, list: &mut List<'_>, open: &Open, board: &Board) {
        let id = &board.id;
        let may = self.may(id, |rights| rights.change_board());
        for label in &board.labels {
            let spot = BoardSpot::Label(label.id.clone());
            let key = format!("label {}", label.id);
            let mut detail = self.written(open, &spot);
            if detail.is_empty() {
                detail = color_name(&label.color).into();
            }
            let row = if may {
                let pane = Pane::Label(id.clone(), label.id.clone());
                list.tap(&key, open.text(&spot), detail, Act::Open(pane), "Change")
            } else {
                list.row(&key, open.text(&spot), detail)
            };
            row.color = Some(label.color.clone());
        }
        if may {
            let write = Text::Board(id.clone(), BoardSpot::NewLabel);
            list.tap(
                "new",
                "Add a label",
                "",
                Act::Open(Pane::Write(write)),
                "Add",
            );
        } else if board.labels.is_empty() {
            list.row("none", "This board has no labels yet", "");
        }
    }

    /// What someone can do with a label.
    pub(super) fn label(&self, list: &mut List<'_>, board: &Board, label: &str) {
        let id = &board.id;
        let found = board.labels.iter().find(|own| own.id == label);
        let Some(own) = found.filter(|_| self.may(id, |rights| rights.change_board())) else {
            return;
        };
        let write = Text::Board(id.clone(), BoardSpot::Label(label.into()));
        list.tap(
            "rename",
            "Rename",
            "",
            Act::Open(Pane::Write(write)),
            "Edit",
        );
        list.heading("Color");
        for (color, name) in COLORS.iter().zip(COLOR_NAMES) {
            let act = Act::ColorLabel(id.clone(), label.into(), (*color).into());
            let row = list.tap(name, name, "", act, "Choose");
            row.color = Some((*color).into());
            one(row, own.color.eq_ignore_ascii_case(color));
        }
        list.heading("Label");
        let act = Act::RemoveLabel(id.clone(), label.into(), own.name.clone());
        list.tap(
            "remove",
            "Remove",
            "Only a label that no card has",
            act,
            "Remove",
        );
    }

    /// Who can see a board.
    pub(super) fn readers(&self, list: &mut List<'_>, board: &Board) {
        let id = &board.id;
        let may = self.may(id, |rights| rights.share());
        for (key, words, detail, private) in [
            ("open", "Everyone who may see boards", "", false),
            (
                "private",
                "Only chosen people",
                "And whoever manages boards",
                true,
            ),
        ] {
            let row = if may && board.private != private {
                let act = Act::Private(id.clone(), private);
                list.tap(key, words, detail, act, "Choose")
            } else {
                list.row(key, words, detail)
            };
            one(row, board.private == private);
        }
        if !board.private {
            return;
        }
        list.heading("People");
        for (user, name) in self.everyone(&board.members) {
            let on = board.members.contains(&user);
            let key = format!("person {user}");
            let row = if may {
                let act = Act::Member(id.clone(), user, !on);
                list.tap(&key, name, "", act, if on { "Remove" } else { "Add" })
            } else if on {
                list.row(&key, name, "")
            } else {
                continue;
            };
            row.check = Some(on);
        }
    }

    /// The archived cards of a board, last changed first.
    pub(super) fn stored(&self, list: &mut List<'_>, open: &Open) {
        let cards = open.live().map(|live| live.archived());
        for card in cards.unwrap_or_default() {
            let title = if card.damaged {
                tile::UNREADABLE
            } else {
                &card.title
            };
            let act = Act::Open(Pane::Card(card.id.clone()));
            let row = list.tap(&format!("card {}", card.id), title, "", act, "Open");
            row.more = Some(super::action(
                self.account,
                Act::Open(Pane::Choices(card.id.clone())),
            ));
        }
    }

    pub(super) fn filter(&self, list: &mut List<'_>, board: &Board, filter: &Filter) {
        let id = &board.id;
        let text = filter.text.trim();
        let write = Act::Open(Pane::Write(Text::Filter(id.clone())));
        let title = if text.is_empty() {
            "Any title".into()
        } else {
            format!("Title with “{text}”")
        };
        list.tap("text", title, "", write, "Write");
        if !filter.is_empty() {
            list.tap(
                "clear",
                "Show all cards",
                "",
                Act::Unfilter(id.clone()),
                "Clear",
            );
        }
        let sift = |sift| Act::Filter(id.clone(), sift);
        list.heading("Priority");
        for each in PRIORITIES {
            let words = priority(each);
            let act = sift(Sift::Priority(each));
            list.tap(words, words, "", act, "Change").check =
                Some(filter.priorities.contains(&each));
        }
        if !board.labels.is_empty() {
            list.heading("Labels");
        }
        for label in &board.labels {
            let act = sift(Sift::Label(label.id.clone()));
            let key = format!("label {}", label.id);
            let row = list.tap(&key, label.name.as_str(), "", act, "Change");
            row.color = Some(label.color.clone());
            row.check = Some(filter.labels.contains(&label.id));
        }
        list.heading("People");
        let row = list.tap("nobody", "Nobody", "", sift(Sift::Nobody), "Change");
        row.check = Some(filter.unassigned);
        let chosen: Vec<Id> = filter.assignees.iter().cloned().collect();
        for (user, name) in self.people(board, &chosen) {
            let on = filter.assignees.contains(&user);
            let act = sift(Sift::Person(user.clone()));
            let row = list.tap(&format!("person {user}"), name, "", act, "Change");
            row.check = Some(on);
        }
    }

    /// What the search over all boards has found.
    pub(super) fn hits(&self, list: &mut List<'_>, view: u64) -> Option<String> {
        let search = self.boards.search(view)?;
        for hit in &search.hits {
            let card = &hit.card;
            let title = if card.damaged {
                tile::UNREADABLE
            } else {
                &card.title
            };
            let board = self
                .boards
                .listed(&hit.board)
                .map(named)
                .unwrap_or_default();
            let facts = tile::facts(card, self.now.server);
            let facts = facts.iter().map(|fact| fact.spoken.as_str());
            let detail: Vec<&str> = std::iter::once(board).chain(facts).collect();
            let act = Act::Open(Pane::Card(card.id.clone()));
            let key = format!("hit {}", card.id);
            list.tap(&key, title, detail.join(", "), act, "Open");
        }
        if search.is_busy {
            return Some("Searching…".into());
        }
        if search.has_more() {
            list.tap("more", "Search older cards", "", Act::MoreHits, "Search");
        }
        let nothing = search.hits.is_empty() && !search.has_more();
        let nothing = nothing.then(|| "No card has that in its title or description.".into());
        search.problem.clone().or(nothing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::board::Priority;

    #[test]
    fn a_choice_of_the_filter_goes_on_and_off() {
        let mira = Id::new("mira").unwrap();
        let mut filter = Filter::default();
        assert_eq!(sifted(&filter), None);
        let choices = [
            Sift::Person(mira),
            Sift::Nobody,
            Sift::Label("wood".into()),
            Sift::Priority(Priority::High),
        ];
        for choice in &choices {
            choice.turn(&mut filter);
        }
        filter.text = " rope ".into();
        assert_eq!(
            sifted(&filter).as_deref(),
            Some("Only cards with “rope”, 2 people, 1 label, 1 priority")
        );
        filter.text.clear();
        for choice in &choices {
            choice.turn(&mut filter);
        }
        assert!(filter.is_empty());
    }

    #[test]
    fn every_color_has_a_name_of_its_own() {
        let mut names: Vec<&str> = COLORS.iter().map(|color| color_name(color)).collect();
        assert!(!names.contains(&"Another color"));
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), COLORS.len());
        assert_eq!(color_name("#123456"), "Another color");
    }
}
