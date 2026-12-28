//! What a picker shows and how one moves in it, without drawing anything.
use crate::{Emoji, Group, Recent, Support, Tone, all, find, search::search, spoken};
use std::ops::Range;

/// One emoji that can be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// What to draw and to send, with its skin tone.
    pub text: String,
    pub emoji: &'static Emoji,
}

impl Cell {
    /// For a screen reader and a tooltip.
    pub fn spoken(&self) -> String {
        spoken(&self.text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Recent,
    Group(Group),
    /// What a search found. It has no heading.
    Found,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Self::Recent => "Recently used",
            Self::Group(group) => group.name(),
            Self::Found => "Search results",
        }
    }
}

/// What a virtual list draws, from top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Heading(Section),
    /// Positions in [`Picker::cells`].
    Cells(Range<usize>),
}

/// Where a cell is, for the grid that a screen reader is told about. Everything counts
/// from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Among all rows, headings too. Scroll to this one.
    pub row: usize,
    pub column: usize,
    /// Among the rows of emojis alone, and how many of those there are.
    pub line: usize,
    pub lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The one that comes before. In a layout from right to left, swap these two.
    Left,
    Right,
    Up,
    Down,
    /// To the begin and end of the row.
    Home,
    End,
    /// To the very first and last, with Ctrl or Command.
    First,
    Last,
    /// By as many rows as can be seen.
    PageUp(usize),
    PageDown(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// Scroll there, and let the screen reader speak.
    To(Place),
    /// Up from the first row: the search field is there.
    Leave,
}

/// Everything that a picker shows. Opening it makes a new one, so that the recent ones
/// don't change places under someone's finger.
#[derive(Clone, Debug)]
pub struct Picker {
    support: Support,
    columns: usize,
    query: String,
    tone: Option<Tone>,
    recent: Vec<String>,
    cells: Vec<Cell>,
    rows: Vec<Row>,
    /// In `cells`. Meaningless while there are none.
    at: usize,
}

impl Picker {
    /// `columns` is how many fit next to each other.
    pub fn new(recent: &Recent, support: Support, columns: usize) -> Self {
        let mut picker = Self {
            support,
            columns: columns.max(1),
            query: String::new(),
            tone: recent.tone,
            recent: recent.emojis().into_iter().map(str::to_owned).collect(),
            cells: vec![],
            rows: vec![],
            at: 0,
        };
        picker.fill();
        picker
    }

    fn cell(&self, emoji: &'static Emoji) -> Cell {
        let tone = self.tone.filter(|_| self.support.draws_tones(emoji));
        Cell {
            text: emoji.with(tone),
            emoji,
        }
    }

    fn fill(&mut self) {
        let mut sections: Vec<(Section, Vec<Cell>)> = vec![];
        if self.query.trim().is_empty() {
            // One that nobody knows here comes from a newer version. It stays in the stored
            // text and isn't shown.
            let recent = self.recent.iter().filter_map(|text| {
                let emoji = find(text)?.emoji;
                let text = text.clone();
                self.support.draws(emoji).then_some(Cell { text, emoji })
            });
            sections.push((Section::Recent, recent.collect()));
            for group in Group::ALL {
                let own = all().iter().filter(|emoji| emoji.group == group);
                let drawn = own.filter(|emoji| self.support.draws(emoji));
                let cells = drawn.map(|emoji| self.cell(emoji)).collect();
                sections.push((Section::Group(group), cells));
            }
        } else {
            let found = search(&self.query, &self.support).into_iter();
            sections.push((
                Section::Found,
                found.map(|emoji| self.cell(emoji)).collect(),
            ));
        }
        self.cells.clear();
        self.rows.clear();
        for (section, cells) in sections {
            if cells.is_empty() {
                continue;
            }
            if section != Section::Found {
                self.rows.push(Row::Heading(section));
            }
            let mut start = self.cells.len();
            self.cells.extend(cells);
            while start < self.cells.len() {
                let end = (start + self.columns).min(self.cells.len());
                self.rows.push(Row::Cells(start..end));
                start = end;
            }
        }
        self.at = self.at.min(self.cells.len().saturating_sub(1));
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// For each letter in the search field. The best match is selected, so that Enter
    /// takes it.
    pub fn set_query(&mut self, query: &str) {
        if query != self.query {
            query.clone_into(&mut self.query);
            self.at = 0;
            self.fill();
        }
    }

    pub fn tone(&self) -> Option<Tone> {
        self.tone
    }

    /// Store it as [`Recent::tone`] too.
    pub fn set_tone(&mut self, tone: Option<Tone>) {
        self.tone = tone;
        self.fill();
    }

    /// The window has another width now. The same emoji stays selected.
    pub fn set_columns(&mut self, columns: usize) {
        if columns.max(1) != self.columns {
            self.columns = columns.max(1);
            self.fill();
        }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The sections with the row of their heading, for the buttons that lead there.
    pub fn sections(&self) -> Vec<(Section, usize)> {
        let headings = self.rows.iter().enumerate();
        let headings = headings.filter_map(|(row, content)| match content {
            Row::Heading(section) => Some((*section, row)),
            Row::Cells(_) => None,
        });
        headings.collect()
    }

    /// The section that a row belongs to, to mark its button while someone scrolls.
    pub fn section_of(&self, row: usize) -> Option<Section> {
        let before = self.rows.iter().take(row + 1).rev();
        let mut headings = before.filter_map(|content| match content {
            Row::Heading(section) => Some(*section),
            Row::Cells(_) => None,
        });
        headings.next()
    }

    /// Selects the first emoji of a section.
    pub fn jump(&mut self, section: Section) -> Option<Place> {
        let heading = self
            .sections()
            .into_iter()
            .find(|(own, _)| *own == section)?;
        let Row::Cells(cells) = self.rows.get(heading.1 + 1)? else {
            return None;
        };
        self.at = cells.start;
        self.place()
    }

    pub fn selected(&self) -> Option<&Cell> {
        self.cells.get(self.at)
    }

    /// With a pointer. `cell` is a position in [`cells`](Self::cells).
    pub fn select(&mut self, cell: usize) -> Option<Place> {
        if cell < self.cells.len() {
            self.at = cell;
        }
        self.place()
    }

    fn lines(&self) -> Vec<(usize, Range<usize>)> {
        let rows = self.rows.iter().enumerate();
        let lines = rows.filter_map(|(row, content)| match content {
            Row::Cells(cells) => Some((row, cells.clone())),
            Row::Heading(_) => None,
        });
        lines.collect()
    }

    /// Where the selected emoji is. `None` if there is none.
    pub fn place(&self) -> Option<Place> {
        let lines = self.lines();
        let line = lines
            .iter()
            .position(|(_, cells)| cells.contains(&self.at))?;
        let (row, cells) = &lines[line];
        Some(Place {
            row: *row,
            column: self.at - cells.start,
            line,
            lines: lines.len(),
        })
    }

    /// `None` if there is nothing to move in.
    pub fn press(&mut self, key: Key) -> Option<Move> {
        let place = self.place()?;
        let lines = self.lines();
        // The same column in another row, or its last one if it is shorter.
        let below = |line: usize| {
            let cells = &lines[line.min(lines.len() - 1)].1;
            (cells.start + place.column).min(cells.end - 1)
        };
        let row = &lines[place.line].1;
        self.at = match key {
            Key::Left => self.at.saturating_sub(1),
            Key::Right => (self.at + 1).min(self.cells.len() - 1),
            Key::Up if place.line == 0 => return Some(Move::Leave),
            Key::Up => below(place.line - 1),
            Key::Down if place.line + 1 == lines.len() => self.at,
            Key::Down => below(place.line + 1),
            Key::Home => row.start,
            Key::End => row.end - 1,
            Key::First => 0,
            Key::Last => self.cells.len() - 1,
            Key::PageUp(rows) => below(place.line.saturating_sub(rows.max(1))),
            Key::PageDown(rows) => below(place.line.saturating_add(rows.max(1))),
        };
        self.place().map(Move::To)
    }

    /// The choices for one emoji, for a menu that opens on it: without a tone, with each,
    /// and for two people with two of them. Only itself if it takes none here.
    pub fn choices(&self, cell: &Cell) -> Vec<Cell> {
        let emoji = cell.emoji;
        if !self.support.draws_tones(emoji) {
            return vec![cell.clone()];
        }
        let mut texts = vec![emoji.with(None)];
        texts.extend(Tone::ALL.map(|tone| emoji.with(Some(tone))));
        if self.support.draws_two(emoji) {
            for first in Tone::ALL {
                let others = Tone::ALL.into_iter().filter(|second| *second != first);
                texts.extend(others.filter_map(|second| emoji.with_two(first, second)));
            }
        }
        let cells = texts.into_iter().map(|text| Cell { text, emoji });
        cells.collect()
    }

    /// Say this politely after each change of the search. Nothing while it is empty.
    pub fn announcement(&self) -> Option<String> {
        if self.query.trim().is_empty() {
            return None;
        }
        Some(match self.cells.len() {
            0 => "No emoji found".into(),
            1 => "1 emoji found".into(),
            count => format!("{count} emojis found"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(columns: usize) -> Picker {
        Picker::new(&Recent::default(), Support::default(), columns)
    }
    fn at(picker: &Picker) -> &str {
        &picker.selected().unwrap().text
    }

    #[test]
    fn it_shows_everything_in_groups() {
        let mut recent = Recent::default();
        recent.used("🎉", "party popper");
        recent.used("👍🏽", "thumbs up, medium skin tone");
        recent.used("not-an-emoji", "");
        let picker = Picker::new(&recent, Support::default(), 8);
        let names: Vec<&str> = picker.sections().iter().map(|(s, _)| s.name()).collect();
        assert_eq!(
            names[..3],
            ["Recently used", "Smileys and emotions", "People and body"]
        );
        assert_eq!(names.len(), 10);
        assert_eq!(picker.cells().len(), 1923 + 2);
        assert_eq!(picker.rows()[1], Row::Cells(0..2));
        assert_eq!(at(&picker), "👍🏽");
        assert_eq!(picker.section_of(1), Some(Section::Recent));
        assert_eq!(picker.section_of(3), Some(Section::Group(Group::Smileys)));
        // Each cell is in one row, and no row is too long.
        let mut next = 0;
        for row in picker.rows() {
            if let Row::Cells(cells) = row {
                assert!(cells.start == next && (1..=8).contains(&cells.len()));
                next = cells.end;
            }
        }
        assert_eq!(next, picker.cells().len());
        // Without recent ones there is no such section.
        assert_eq!(self::picker(8).sections().len(), 9);
    }

    #[test]
    fn keys_move_through_rows_of_different_length() {
        let mut picker = picker(10);
        // 172 smileys: the last of their rows has two.
        let place = picker.jump(Section::Group(Group::Smileys)).unwrap();
        let (row, column, line) = (place.row, place.column, place.line);
        assert_eq!((row, column, line), (1, 0, 0));
        assert_eq!(picker.press(Key::Up), Some(Move::Leave));
        let mut press = |key| match picker.press(key) {
            Some(Move::To(place)) => (place.line, place.column),
            other => panic!("{other:?}"),
        };
        assert_eq!(press(Key::Left), (0, 0));
        assert_eq!(press(Key::End), (0, 9));
        assert_eq!(press(Key::Right), (1, 0));
        assert_eq!(press(Key::Left), (0, 9));
        assert_eq!(press(Key::PageDown(16)), (16, 9));
        // The shorter row takes its last one, and the heading is passed over.
        assert_eq!(press(Key::Down), (17, 1));
        assert_eq!(press(Key::Down), (18, 1));
        assert_eq!(press(Key::Home), (18, 0));
        assert_eq!(press(Key::PageUp(4)), (14, 0));
        assert_eq!(press(Key::PageUp(99)), (0, 0));
        let (last, _) = press(Key::Last);
        assert_eq!(press(Key::Down).0, last);
        assert_eq!(press(Key::PageDown(5)).0, last);
        assert_eq!(press(Key::First), (0, 0));
    }

    #[test]
    fn a_search_selects_the_best_and_says_how_many() {
        let mut picker = picker(8);
        assert_eq!(picker.announcement(), None);
        picker.press(Key::Down);
        picker.set_query("rocket");
        assert_eq!(at(&picker), "🚀");
        assert_eq!(picker.rows()[0], Row::Cells(0..picker.cells().len().min(8)));
        assert!(picker.announcement().unwrap().contains("found"));
        picker.set_query("zzzz");
        assert_eq!(picker.announcement().as_deref(), Some("No emoji found"));
        assert_eq!((picker.selected(), picker.place()), (None, None));
        assert_eq!(picker.press(Key::Down), None);
        picker.set_query("");
        assert_eq!(at(&picker), "😀");
    }

    #[test]
    fn the_tone_and_the_width_keep_the_selection() {
        let mut picker = picker(8);
        picker.set_query("thumbs up");
        picker.set_tone(Some(Tone::Dark));
        assert_eq!(at(&picker), "👍🏿");
        assert_eq!(
            picker.selected().unwrap().spoken(),
            "thumbs up, dark skin tone"
        );
        picker.set_query("");
        picker.select(100);
        let before = at(&picker).to_owned();
        picker.set_columns(5);
        assert_eq!(at(&picker), before);
        assert_eq!(picker.place().unwrap().column, 0);
        picker.set_columns(0);
        assert_eq!(picker.columns(), 1);
    }

    #[test]
    fn two_people_can_differ() {
        let picker = picker(8);
        let cell = |text: &str| picker.cell(find(text).unwrap().emoji);
        assert_eq!(picker.choices(&cell("😀")).len(), 1);
        assert_eq!(picker.choices(&cell("👍")).len(), 6);
        let shaking = picker.choices(&cell("🤝"));
        assert_eq!(shaking.len(), 26);
        assert_eq!(shaking[6].text, "🫱🏻‍🫲🏼");
        assert_eq!(picker.choices(&cell("🧑‍🤝‍🧑")).len(), 26);
        // Where new tones can't be drawn, the plain one is offered.
        let mut recent = Recent::default();
        recent.tone = Some(Tone::Dark);
        let old = Picker::new(&recent, Support::probe(|_| false), 8);
        let cell = old.cell(find("🤝").unwrap().emoji);
        assert_eq!(cell.text, "🤝");
        assert_eq!(old.choices(&cell).len(), 1);
    }
}
