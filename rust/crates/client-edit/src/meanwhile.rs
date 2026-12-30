//! What somebody typed into a Google document while others were faster, beside what stands there
//! now. No older version of it is here, but each step names the words that it was made for. Those,
//! the words after it and the words of today say who has changed what.
//!
//! **Others' words never go unless somebody chooses that.** What only this person has changed in a
//! paragraph is chosen at once, and everything else waits for them. So does every cell: it is known
//! by its name alone, and after a new row above it that name is another cell.

use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
    ops::Range,
};

use aulora_api::{
    documents::{CellContent, CellFormat, Content, Edits, SheetEdit, SlideEdit, WordEdit},
    files::{self, Review, Side},
};

use crate::{
    compare::{By, Region, hunks, quoted, together},
    grid::Area,
    look::{Line, Spot, line_change, lines, place, tables},
    region,
    told::did,
    typed::{Around, numbered, said, usual},
};

/// A paragraph with at least so many of a thousand words in common is taken for the same one.
const ALIKE: usize = 500;

/// Where it goes in the document as it is now.
#[derive(Clone, Debug, PartialEq)]
enum To {
    Line(Spot),
    Cell(Cell),
}

#[derive(Clone, Debug, PartialEq)]
struct Cell {
    sheet: String,
    cell: String,
    seen: CellContent,
    content: CellContent,
    /// The format that its number needs. Without that a day would be a number of five digits.
    number: Option<String>,
    /// Without one of its own, the format that the cell has to have for it.
    under: Option<String>,
    /// Others have given the cell another format since then.
    is_moved: bool,
    /// Both formats as they were when it was typed.
    typed: (Option<String>, Option<String>),
}

impl Cell {
    fn name(&self) -> (&str, &str) {
        (&self.sheet, &self.cell)
    }

    /// The same words for the same cell.
    fn is(&self, other: &Self) -> bool {
        self.name() == other.name() && self.content == other.content && self.typed == other.typed
    }

    /// Whether a choice for this one is one for the other, too. The words alone don't say that: `1`
    /// can be a number or a text.
    fn still(&self, other: &Self) -> bool {
        let under = match (&self.under, &other.under) {
            (Some(own), Some(other)) => own == other,
            _ => true,
        };
        under && self.is(other) && self.seen == other.seen && self.number == other.number
    }

    fn format(&self) -> Option<SheetEdit> {
        let number = self.number.as_deref()?;
        Some(numbered(&self.sheet, &self.cell, Some(number)))
    }
}

/// Words that differ, in bytes of both texts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    now: Range<usize>,
    mine: Range<usize>,
    by: By,
}

/// A paragraph or a cell.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    to: To,
    name: String,
    now: String,
    mine: String,
    parts: Vec<Part>,
    /// A cell that isn't on screen. It read so when it was last here.
    is_away: bool,
}

/// Both side by side. [`Side::Current`] is the document as it is now, and [`Side::Other`] what
/// this person typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Meanwhile {
    places: Vec<Place>,
    /// Each part by its place.
    changes: Vec<(usize, usize)>,
    /// With the cell, if it is one.
    there: Vec<(String, Option<Cell>)>,
    rest: Vec<String>,
}

/// Several steps in one paragraph are one here.
struct OwnLine {
    spot: Spot,
    /// What it read before. After a save that others wrote over, what it reads since.
    was: String,
    /// Whether [`was`](Self::was) is from before both changes.
    is_base: bool,
    mine: String,
}

struct OwnCell {
    sheet: String,
    cell: String,
    /// As for a line.
    was: CellContent,
    is_base: bool,
    mine: CellContent,
    /// The format that was given to it afterwards.
    number: Option<String>,
    /// The format by which its number was read.
    under: Option<String>,
}

fn around(format: Option<&str>, region: region::Region) -> Around<'_> {
    Around {
        format,
        region,
        ..Around::default()
    }
}

/// The format of a number, if a step changes nothing else.
fn number_alone(format: &CellFormat) -> Option<&String> {
    let alone = CellFormat {
        number: format.number.clone(),
        ..CellFormat::default()
    };
    format.number.as_ref().filter(|_| *format == alone)
}

/// A text after a step. The places of a step count characters.
fn after(seen: &str, range: Range<usize>, new: &str) -> Option<String> {
    let byte = |at: usize| {
        let ends = std::iter::once(seen.len());
        seen.char_indices()
            .map(|(byte, _)| byte)
            .chain(ends)
            .nth(at)
    };
    let range = byte(range.start)?..byte(range.end)?;
    seen.get(range.clone())?;
    let mut text = seen.to_owned();
    text.replace_range(range, new);
    Some(text)
}

fn add_line(
    all: &mut Vec<OwnLine>,
    spot: Spot,
    seen: &str,
    range: Range<usize>,
    new: &str,
) -> bool {
    let Some(mine) = after(seen, range, new) else {
        return false;
    };
    let known = all
        .iter_mut()
        .find(|own| own.spot == spot && own.mine == seen);
    match known {
        Some(own) => own.mine = mine,
        None => all.push(OwnLine {
            spot,
            was: seen.to_owned(),
            is_base: true,
            mine,
        }),
    }
    true
}

// Finding a paragraph again.

fn far(a: Spot, b: Spot) -> usize {
    match (a, b) {
        (Spot::Paragraph(a), Spot::Paragraph(b)) => a.abs_diff(b),
        (
            Spot::Slide {
                slide: a,
                text: shape,
                paragraph,
            },
            Spot::Slide {
                slide: b,
                text: other,
                paragraph: line,
            },
        ) => {
            // Another slide is further away than anything on this one.
            let on_slide = shape.abs_diff(other) * 1_000 + paragraph.abs_diff(line);
            a.abs_diff(b) * 1_000_000 + on_slide
        }
        _ => usize::MAX,
    }
}

fn bag(text: &str) -> HashMap<&str, usize> {
    let mut all = HashMap::new();
    for token in tokens(text) {
        let word = &text[token];
        if !word.trim().is_empty() {
            *all.entry(word).or_default() += 1;
        }
    }
    all
}

/// How many of a thousand words two texts share.
fn share(a: &HashMap<&str, usize>, b: &HashMap<&str, usize>) -> usize {
    let both: usize = a
        .iter()
        .map(|(word, count)| b.get(word).map_or(0, |there| *count.min(there)))
        .sum();
    let all = a.values().sum::<usize>() + b.values().sum::<usize>();
    (2_000 * both).checked_div(all).unwrap_or(0)
}

/// Whether a text of the document is this paragraph, word for word.
fn stands(own: &OwnLine, text: &str) -> bool {
    text == own.was || text == own.mine
}

/// The line that a paragraph is now, and whether that is certain.
fn find(own: &OwnLine, lines: &[Line], used: &BTreeSet<usize>) -> Option<(usize, bool)> {
    let free = || {
        let lines = lines.iter().enumerate();
        lines.filter_map(move |(at, line)| {
            let spot = line.spot.filter(|_| line.locked.is_none())?;
            (!used.contains(&at)).then_some((at, far(own.spot, spot), line.text.as_str()))
        })
    };
    let exact = free().filter(|(.., text)| stands(own, text));
    if let Some((at, away, _)) = exact.clone().min_by_key(|(_, away, _)| *away) {
        return Some((at, away == 0 || exact.count() == 1));
    }
    let was = bag(&own.was);
    let near = free().map(|(at, away, text)| (share(&was, &bag(text)), Reverse(away), at));
    let mut near: Vec<_> = near.filter(|(share, ..)| *share >= ALIKE).collect();
    near.sort_unstable();
    let (share, away, at) = near.pop()?;
    let is_only = near.last().is_none_or(|(next, ..)| *next < share);
    Some((at, away.0 == 0 || is_only))
}

// Comparing it.

/// Words, spaces and signs. Whoever writes without spaces has each sign by itself.
fn tokens(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Space,
        Sign,
    }
    let kind = |letter: char| match letter {
        _ if letter.is_whitespace() => Kind::Space,
        '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => Kind::Sign,
        _ if letter.is_ascii_punctuation() => Kind::Sign,
        _ => Kind::Word,
    };
    let mut all: Vec<Range<usize>> = vec![];
    let mut last = Kind::Sign;
    for (at, letter) in text.char_indices() {
        let own = kind(letter);
        let end = at + letter.len_utf8();
        match all.last_mut() {
            Some(open) if own == last && own != Kind::Sign => open.end = end,
            _ => all.push(at..end),
        }
        last = own;
    }
    all
}

/// The same number for the same words.
fn numbers<'a>(
    text: &'a str,
    tokens: &[Range<usize>],
    known: &mut HashMap<&'a str, u32>,
) -> Vec<u32> {
    let mut all = Vec::with_capacity(tokens.len());
    for token in tokens {
        let next = known.len() as u32;
        all.push(*known.entry(&text[token.clone()]).or_insert(next));
    }
    all
}

/// All between the first and the last difference.
fn whole(now: &[u32], mine: &[u32]) -> Region {
    let front = now.iter().zip(mine).take_while(|(a, b)| a == b).count();
    let back = now[front..].iter().rev().zip(mine[front..].iter().rev());
    let back = back.take_while(|(a, b)| a == b).count();
    Region {
        current: front..now.len() - back,
        other: front..mine.len() - back,
        by: By::Both,
    }
}

/// Where somebody has to choose, or can. What only others have changed stays as it is.
fn parts(was: Option<&str>, now: &str, mine: &str) -> Vec<Part> {
    let (here, own) = (tokens(now), tokens(mine));
    let mut known = HashMap::new();
    let (now_is, mine_is) = (
        numbers(now, &here, &mut known),
        numbers(mine, &own, &mut known),
    );
    let regions = match was {
        Some(was) => {
            let old = numbers(was, &tokens(was), &mut known);
            together(&hunks(&old, &now_is), &hunks(&old, &mine_is))
        }
        None => vec![whole(&now_is, &mine_is)],
    };
    let bytes = |tokens: &[Range<usize>], range: Range<usize>, end: usize| {
        let start = tokens.get(range.start).map_or(end, |token| token.start);
        let last = range.end.checked_sub(1).filter(|_| !range.is_empty());
        start..last.map_or(start, |last| tokens[last].end)
    };
    let mut all: Vec<Part> = vec![];
    for region in regions {
        let differs = now_is[region.current.clone()] != mine_is[region.other.clone()];
        if region.by == By::Current || !differs {
            continue;
        }
        let part = Part {
            now: bytes(&here, region.current, now.len()),
            mine: bytes(&own, region.other, mine.len()),
            by: region.by,
        };
        // Two words beside each other are one change to whoever wrote them.
        if let Some(before) = all.last_mut()
            && before.by == part.by
        {
            let between = &now[before.now.end..part.now.start];
            let same = *between == mine[before.mine.end..part.mine.start];
            if same && between.trim().is_empty() {
                (before.now.end, before.mine.end) = (part.now.end, part.mine.end);
                continue;
            }
        }
        all.push(part);
    }
    all
}

fn name_of(spot: Spot) -> String {
    match spot {
        Spot::Paragraph(index) => format!("Paragraph {}", index + 1),
        Spot::Slide { slide, .. } => format!("Slide {}", slide + 1),
    }
}

impl Meanwhile {
    /// `edits` is all that isn't saved, and `reviews` what the server says that others wrote over.
    /// `now` is the tab that is shown as a whole, or, for a sheet, the cells of `area` in the one
    /// of this name. Nothing if there is nothing to compare. Numbers have a point, for whoever
    /// doesn't know the region.
    pub fn new(
        edits: Option<&Edits>,
        reviews: &[Review],
        now: &Content,
        area: Option<(&str, &Area)>,
    ) -> Option<Self> {
        Self::in_region(region::Region::default(), edits, reviews, now, area)
    }

    /// The same with numbers as people write them there.
    pub fn in_region(
        region: region::Region,
        edits: Option<&Edits>,
        reviews: &[Review],
        now: &Content,
        area: Option<(&str, &Area)>,
    ) -> Option<Self> {
        let (mut own_lines, mut own_cells) = (vec![], vec![]);
        let mut made = Self {
            places: vec![],
            changes: vec![],
            there: vec![],
            rest: vec![],
        };
        for review in reviews {
            let spot = match &review.at {
                Some(files::Place::Paragraph { index }) => Spot::Paragraph(*index),
                Some(files::Place::Text {
                    slide,
                    text,
                    paragraph,
                }) => Spot::Slide {
                    slide: *slide,
                    text: *text,
                    paragraph: *paragraph,
                },
                Some(files::Place::Cell { sheet, cell }) => {
                    // From the words nobody can tell what was typed: `=1+1` can be a text.
                    let Some(holds) = &review.cell else {
                        made.lose(&review.yours);
                        continue;
                    };
                    own_cells.push(OwnCell {
                        sheet: sheet.clone(),
                        cell: cell.clone(),
                        was: holds.now.clone().unwrap_or(CellContent::Empty),
                        is_base: false,
                        mine: holds.yours.clone(),
                        number: None,
                        under: holds.number.clone(),
                    });
                    continue;
                }
                None => {
                    made.lose(&review.yours);
                    continue;
                }
            };
            own_lines.push(OwnLine {
                spot,
                was: review.now.clone().unwrap_or_default(),
                is_base: false,
                mine: review.yours.clone(),
            });
        }
        if let Some(edits) = edits {
            made.rest
                .extend(collect(edits, &mut own_lines, &mut own_cells));
        }
        made.put_lines(own_lines, now);
        made.put_cells(own_cells, now, area, region);
        if made.places.is_empty() && made.there.is_empty() {
            return None;
        }
        made.count();
        Some(made)
    }

    fn lose(&mut self, mine: &str) {
        let words = format!("No place was found any more for {}.", quoted(mine));
        self.rest.push(words);
    }

    /// It is in the document, by this person or by somebody else.
    fn is_there(&mut self, mine: &str, name: &str) {
        let words = format!("{name} already reads {}.", quoted(mine));
        self.there.push((words, None));
    }

    fn put_lines(&mut self, mut own: Vec<OwnLine>, now: &Content) {
        let lines = lines(now);
        // Whoever still stands there word for word comes first, so that no other one is taken for it.
        own.sort_by_key(|own| !lines.iter().any(|line| stands(own, &line.text)));
        let mut used = BTreeSet::new();
        let mut placed = vec![];
        for own in own {
            // Typed and taken back again.
            if own.is_base && own.was == own.mine {
                continue;
            }
            let Some((at, sure)) = find(&own, &lines, &used) else {
                self.lose(&own.mine);
                continue;
            };
            let line = &lines[at];
            let Some(spot) = line.spot else { continue };
            used.insert(at);
            if line.text == own.mine {
                self.is_there(&own.mine, &name_of(spot));
                continue;
            }
            let mut parts = parts(
                own.is_base.then_some(own.was.as_str()),
                &line.text,
                &own.mine,
            );
            if parts.is_empty() {
                // Others have made the same change, and more.
                self.is_there(&line.text, &name_of(spot));
                continue;
            }
            if !sure {
                parts.iter_mut().for_each(|part| part.by = By::Unknown);
            }
            let place = Place {
                to: To::Line(spot),
                name: name_of(spot),
                now: line.text.clone(),
                mine: own.mine,
                parts,
                is_away: false,
            };
            placed.push((at, place));
        }
        placed.sort_unstable_by_key(|(at, _)| *at);
        self.places
            .extend(placed.into_iter().map(|(_, place)| place));
    }

    fn put_cells(
        &mut self,
        own: Vec<OwnCell>,
        now: &Content,
        area: Option<(&str, &Area)>,
        region: region::Region,
    ) {
        if own.is_empty() {
            return;
        }
        let all = tables(now, region);
        for own in own {
            let step = |number| Edits::Workbook(vec![numbered(&own.sheet, &own.cell, number)]);
            let format = || own.number.as_deref().map(|number| did(&step(Some(number))));
            // Typed and taken back again. Only its format can be another one.
            if own.is_base && own.was == own.mine {
                self.rest.extend(format().into_iter().flatten());
                continue;
            }
            let name = format!("{}, {}", own.sheet, own.cell);
            let shown = area.filter(|(sheet, _)| *sheet == own.sheet);
            let at = place(&own.cell).filter(|at| shown.is_some_and(|(_, area)| area.has(*at)));
            let is_away = at.is_none();
            let cell = at.and_then(|(row, column)| {
                let table = all.iter().find(|table| table.name == own.sheet)?;
                table.get(row, column)
            });
            let there = cell.as_ref().and_then(|cell| cell.format.as_ref());
            let there = there.and_then(|format| format.number.as_deref());
            let typed = (own.number.clone(), own.under.clone());
            let shows = own.number.as_deref().or(own.under.as_deref()).or(there);
            let mine = said(&own.mine, around(shows, region));
            // `20` typed as dollars is no `20` in a cell that shows euros by now.
            let is_plain = own.number.is_none() && matches!(own.mine, CellContent::Number(_));
            let moved = own.under.clone();
            let moved = moved.filter(|own| is_plain && !is_away && own.as_str() != usual(there));
            let is_moved = moved.is_some();
            if cell.as_ref().is_some_and(|cell| cell.locked) {
                self.lose(&mine);
                continue;
            }
            let seen = if is_away {
                own.was.clone()
            } else {
                let holds = cell.as_ref().and_then(|cell| cell.holds.clone());
                holds.unwrap_or(CellContent::Empty)
            };
            let now = said(&seen, around(there, region));
            // The words prove nothing: an empty cell reads like the next one, and a formula can read
            // other cells by now.
            let is_old = own.is_base && own.was == seen && !is_moved;
            if seen == own.mine && own.number.as_deref().is_some_and(|own| Some(own) != there) {
                self.rest.extend(format().into_iter().flatten());
            }
            let under = match is_away {
                true => own.under,
                false => Some(usual(there).to_owned()),
            };
            let to = Cell {
                sheet: own.sheet,
                cell: own.cell,
                seen,
                content: own.mine,
                number: own.number.or(moved),
                under: under.filter(|_| is_plain && !is_moved),
                is_moved,
                typed,
            };
            if to.seen == to.content && !is_moved {
                let words = format!("{name} already reads {}.", quoted(&mine));
                self.there.push((words, Some(to)));
                continue;
            }
            let part = Part {
                now: 0..now.len(),
                mine: 0..mine.len(),
                by: if is_old { By::Unknown } else { By::Both },
            };
            self.places.push(Place {
                to: To::Cell(to),
                name,
                now,
                mine,
                parts: vec![part],
                is_away,
            });
        }
    }

    fn count(&mut self) {
        let each = self.places.iter().enumerate();
        self.changes = each
            .flat_map(|(at, place)| (0..place.parts.len()).map(move |part| (at, part)))
            .collect();
    }

    /// Takes over how cells were that somebody has scrolled away from since `old`. The server looks
    /// whether they still hold that.
    pub fn recall(&mut self, old: &Self) {
        let (mut places, mut there) = (vec![], vec![]);
        for mut place in std::mem::take(&mut self.places) {
            if place.is_away
                && let To::Cell(own) = &place.to
            {
                if let Some((words, cell)) = old
                    .there
                    .iter()
                    .find(|(_, cell)| cell.as_ref().is_some_and(|cell| cell.is(own)))
                {
                    there.push((words.clone(), cell.clone()));
                    continue;
                }
                let known = old
                    .places
                    .iter()
                    .find(|before| matches!(&before.to, To::Cell(cell) if cell.is(own)));
                if let Some(known) = known {
                    place = known.clone();
                }
            }
            places.push(place);
        }
        self.places = places;
        self.there.extend(there);
        self.count();
    }

    /// Nobody knows whether what was typed has arrived. Then somebody else can have taken it back
    /// again, and the old words don't say that nobody has written since. So nothing is chosen by
    /// itself.
    pub fn doubt_all(&mut self) {
        let parts = self.places.iter_mut().flat_map(|place| &mut place.parts);
        for part in parts.filter(|part| part.by == By::Other) {
            part.by = By::Unknown;
        }
    }

    /// The sheet is another one by now, so whoever took theirs for a cell looks once more.
    pub fn ask_again(&self, picks: &mut [Option<Side>]) {
        for (at, pick) in picks.iter_mut().enumerate() {
            if self.cell(at).is_some() && *pick == Some(Side::Other) {
                *pick = None;
            }
        }
    }

    /// Whether this is a cell on screen that reads as it did when somebody typed into it.
    pub fn is_as_before(&self, change: usize) -> bool {
        let is_here = self.at(change).is_some_and(|(place, _)| !place.is_away);
        is_here && self.cell(change).is_some() && self.by(change) == By::Unknown
    }

    /// A formula for a cell that isn't on screen. Nobody can see there what it would read.
    fn is_blind(&self, change: usize) -> bool {
        let is_away = self.at(change).is_some_and(|(place, _)| place.is_away);
        let content = self.cell(change).map(|cell| &cell.content);
        is_away && matches!(content, Some(CellContent::Formula(_)))
    }

    /// How many choices there are.
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    fn at(&self, change: usize) -> Option<(&Place, &Part)> {
        let (place, part) = self.changes.get(change)?;
        let place = &self.places[*place];
        Some((place, &place.parts[*part]))
    }

    /// Which cell a change is in, if it isn't in a paragraph.
    fn cell(&self, change: usize) -> Option<&Cell> {
        match &self.at(change)?.0.to {
            To::Cell(cell) => Some(cell),
            To::Line(_) => None,
        }
    }

    /// By what a change of a paragraph is known again.
    fn key(&self, change: usize) -> [&str; 3] {
        let words = |side| self.words(change, side);
        let mine = self.text(change, Side::Other);
        [mine, words(Side::Current), words(Side::Other)]
    }

    /// Never [`By::Current`]: what only others have changed is no choice.
    pub fn by(&self, change: usize) -> By {
        self.at(change).map_or(By::Unknown, |(_, part)| part.by)
    }

    /// Such as `Paragraph 4` or `Budget, B7`.
    pub fn place(&self, change: usize) -> &str {
        self.at(change).map_or("", |(place, _)| &place.name)
    }

    /// The whole paragraph or cell that a change is in.
    pub fn text(&self, change: usize, side: Side) -> &str {
        self.at(change).map_or("", |(place, _)| match side {
            Side::Current => &place.now,
            Side::Other => &place.mine,
        })
    }

    /// Where [`text`](Self::text) of a side differs, in bytes, and which of these is this change.
    pub fn marks(&self, change: usize, side: Side) -> Vec<(Range<usize>, bool)> {
        let Some((place, own)) = self.at(change) else {
            return vec![];
        };
        let mark = |part: &Part| {
            let range = match side {
                Side::Current => part.now.clone(),
                Side::Other => part.mine.clone(),
            };
            (!range.is_empty()).then_some((range, part == own))
        };
        place.parts.iter().filter_map(mark).collect()
    }

    /// The words that would come or go by a choice.
    fn words(&self, change: usize, side: Side) -> &str {
        let text = self.text(change, side);
        self.at(change).map_or("", |(_, part)| match side {
            Side::Current => &text[part.now.clone()],
            Side::Other => &text[part.mine.clone()],
        })
    }

    /// Who has changed it, in a sentence.
    pub fn who(&self, change: usize) -> &'static str {
        if self.is_blind(change) {
            return "This isn’t on screen. Scroll there first: a formula only goes into a cell that you see.";
        }
        if self.at(change).is_some_and(|(place, _)| place.is_away) {
            return "This isn’t on screen. Yours only goes there if it still reads as you last saw it.";
        }
        if self.cell(change).is_some_and(|cell| cell.is_moved) {
            return "Others have changed how this cell shows numbers. Yours comes with the format that it was typed in. Choose one.";
        }
        if self.is_as_before(change) {
            return "This reads as before, but it can be another cell by now, such as after a new row. Choose one.";
        }
        match self.by(change) {
            By::Current | By::Other => "Only you have changed this.",
            By::Both => "Others have changed this too. Choose one.",
            By::Unknown => "This can be another place by now. Choose one.",
        }
    }

    /// All about a change, for a screen reader.
    pub fn spoken(&self, change: usize, pick: Option<Side>) -> String {
        let taken = match pick {
            Some(Side::Current) => "It stays as it is now.",
            Some(Side::Other) => "Yours is taken.",
            None => "Nothing is chosen yet.",
        };
        format!(
            "Change {} of {}, {}. {} Now: {}. Yours: {}. {taken} All of it reads now: {}.",
            change + 1,
            self.len(),
            self.place(change),
            self.who(change),
            quoted(self.words(change, Side::Current)),
            quoted(self.words(change, Side::Other)),
            quoted(self.text(change, Side::Current)),
        )
    }

    /// What was typed and is in the document already. Nothing is lost there.
    pub fn there(&self) -> impl Iterator<Item = &str> {
        self.there.iter().map(|(words, _)| words.as_str())
    }

    /// What can't be taken over here. **Show it, and offer to copy it:** it is gone once somebody
    /// goes on.
    pub fn rest(&self) -> &[String] {
        &self.rest
    }

    /// What is chosen before anybody has looked: what nobody else has touched.
    pub fn first_picks(&self) -> Vec<Option<Side>> {
        let pick = |change| (self.by(change) == By::Other).then_some(Side::Other);
        (0..self.len()).map(pick).collect()
    }

    /// The choices for a newer look at the same document. A choice stays where it still is between
    /// the same words, and the rest begins anew.
    pub fn carry(&self, picks: &[Option<Side>], new: &Self) -> Vec<Option<Side>> {
        /// The changes of paragraphs by their words. A paragraph can have gone elsewhere.
        fn by_words(of: &Meanwhile) -> HashMap<[&str; 3], Vec<usize>> {
            let mut all: HashMap<_, Vec<usize>> = HashMap::new();
            for at in 0..of.len() {
                if of.cell(at).is_none() {
                    all.entry(of.key(at)).or_default().push(at);
                }
            }
            all
        }
        let (then, now) = (by_words(self), by_words(new));
        let cells: HashMap<_, usize> = (0..self.len())
            .filter_map(|at| Some((self.cell(at)?.name(), at)))
            .collect();
        let found = |at: usize| {
            if let Some(cell) = new.cell(at) {
                let old = *cells.get(&cell.name())?;
                return self.cell(old)?.still(cell).then_some(old);
            }
            // With one more or less of the same words, nobody can say which of them it was.
            let key = new.key(at);
            let (old, own) = (then.get(&key)?, now.get(&key)?);
            let nth = own.iter().position(|one| *one == at)?;
            (old.len() == own.len()).then(|| old[nth])
        };
        let before = self.first_picks();
        let first = new.first_picks().into_iter().enumerate();
        let pick = |(at, first): (usize, Option<Side>)| {
            let kept = found(at).and_then(|old| {
                let pick = picks.get(old).copied().flatten()?;
                // What was chosen by itself isn't once somebody has to say.
                (first.is_some() || before[old] != Some(pick)).then_some(pick)
            });
            kept.or(first)
        };
        first.map(pick).collect()
    }

    /// What to send so that the document gets what was chosen, and nothing if all of it stays as
    /// it is. The first change without a choice if there is one, or else the first formula for a
    /// cell that isn't on screen.
    pub fn steps(&self, picks: &[Option<Side>]) -> Result<Option<Edits>, usize> {
        let pick = |at: usize| picks.get(at).copied().flatten();
        if let Some(open) = (0..self.len()).find(|at| pick(*at).is_none()) {
            return Err(open);
        }
        let is_blind = |at: &usize| pick(*at) == Some(Side::Other) && self.is_blind(*at);
        if let Some(blind) = (0..self.len()).find(is_blind) {
            return Err(blind);
        }
        let (mut paragraphs, mut slides, mut cells) = (vec![], vec![], vec![]);
        let mut from = 0;
        for place in &self.places {
            let taken = |part: &usize| pick(from + part) == Some(Side::Other);
            // From the last to the first, so that none moves the place of another.
            let taken: Vec<usize> = (0..place.parts.len()).rev().filter(taken).collect();
            from += place.parts.len();
            match &place.to {
                To::Line(spot) => {
                    let mut text = place.now.clone();
                    for part in taken {
                        let part = &place.parts[part];
                        let mut new = text.clone();
                        new.replace_range(part.now.clone(), &place.mine[part.mine.clone()]);
                        // One step for each, so that what stands between keeps its look.
                        match line_change(*spot, &text, &new) {
                            Some(Edits::Word(more)) => paragraphs.extend(more),
                            Some(Edits::Deck(more)) => slides.extend(more),
                            _ => {}
                        }
                        text = new;
                    }
                }
                To::Cell(own) if !taken.is_empty() => {
                    cells.push(SheetEdit::Set {
                        sheet: own.sheet.clone(),
                        cell: own.cell.clone(),
                        seen: own.seen.clone(),
                        content: own.content.clone(),
                        number: own.under.clone(),
                    });
                    cells.extend(own.format());
                }
                To::Cell(_) => {}
            }
        }
        // A document is of one kind.
        Ok(if !paragraphs.is_empty() {
            Some(Edits::Word(paragraphs))
        } else if !slides.is_empty() {
            Some(Edits::Deck(slides))
        } else {
            (!cells.is_empty()).then_some(Edits::Workbook(cells))
        })
    }
}

/// Puts steps in the same place together. Gives those without words of their own back in plain
/// language, such as another format.
fn collect(edits: &Edits, lines: &mut Vec<OwnLine>, cells: &mut Vec<OwnCell>) -> Vec<String> {
    let mut rest = vec![];
    match edits {
        Edits::Word(all) => {
            for step in all {
                let placed = match step {
                    WordEdit::Type {
                        paragraph,
                        seen,
                        start,
                        end,
                        new,
                    } => add_line(lines, Spot::Paragraph(*paragraph), seen, *start..*end, new),
                    _ => false,
                };
                if !placed {
                    rest.extend(did(&Edits::Word(vec![step.clone()])));
                }
            }
        }
        Edits::Deck(all) => {
            for step in all {
                let placed = match step {
                    SlideEdit::Type {
                        slide,
                        text,
                        paragraph,
                        seen,
                        start,
                        end,
                        new,
                    } => {
                        let spot = Spot::Slide {
                            slide: *slide,
                            text: *text,
                            paragraph: *paragraph,
                        };
                        add_line(lines, spot, seen, *start..*end, new)
                    }
                    _ => false,
                };
                if !placed {
                    rest.extend(did(&Edits::Deck(vec![step.clone()])));
                }
            }
        }
        Edits::Workbook(all) => {
            let joined = all.iter().filter_map(|step| match step {
                SheetEdit::MergeCells { sheet, range } => Some((sheet, Area::named(range)?)),
                _ => None,
            });
            let joined: Vec<(&String, Area)> = joined.collect();
            for step in all {
                if let SheetEdit::FormatCells {
                    sheet,
                    range,
                    format,
                } = step
                    && let Some(number) = number_alone(format)
                    && let Some(own) = cells
                        .iter_mut()
                        .find(|own| own.sheet == *sheet && own.cell == *range)
                {
                    own.number = Some(number.clone());
                    continue;
                }
                let SheetEdit::Set {
                    sheet,
                    cell,
                    seen,
                    content,
                    number,
                } = step
                else {
                    rest.extend(did(&Edits::Workbook(vec![step.clone()])));
                    continue;
                };
                // It was only emptied so that it could be shown as one with others. That is said, and
                // nobody wants it empty without that.
                let goes = |(own, area): &(&String, Area)| {
                    let at = place(cell).filter(|at| area.has(*at) && area.first() != *at);
                    *own == sheet && at.is_some()
                };
                if *content == CellContent::Empty && joined.iter().any(goes) {
                    continue;
                }
                let known = cells
                    .iter_mut()
                    .find(|own| own.sheet == *sheet && own.cell == *cell);
                match known {
                    Some(own) => (own.mine, own.under) = (content.clone(), number.clone()),
                    None => cells.push(OwnCell {
                        sheet: sheet.clone(),
                        cell: cell.clone(),
                        was: seen.clone(),
                        is_base: true,
                        mine: content.clone(),
                        number: None,
                        under: number.clone(),
                    }),
                }
            }
        }
        _ => rest.extend(did(edits)),
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{
        Block, Cell as Filled, Cells, Deck, Locked, Paragraph, Shape, ShapeKind, Sheet, Slide,
        SlideParagraph, TextFormat, Word, Workbook,
    };
    use aulora_api::files::ReviewedCell;

    const MINE: Option<Side> = Some(Side::Other);
    const THEIRS: Option<Side> = Some(Side::Current);

    fn document(lines: &[&str]) -> Content {
        let block = |(index, text): (usize, &&str)| {
            Block::Paragraph(Paragraph {
                index,
                text: (*text).into(),
                locked: vec![],
                runs: vec![],
                links: vec![],
                style: None,
                align: None,
                list: None,
            })
        };
        Content::Word(Word {
            styles: vec![],
            blocks: lines.iter().enumerate().map(block).collect(),
        })
    }

    /// The steps by which a paragraph got from one text to the next.
    fn typed(paragraph: usize, texts: &[&str]) -> Vec<WordEdit> {
        let step = |pair: &[&str]| match line_change(Spot::Paragraph(paragraph), pair[0], pair[1]) {
            Some(Edits::Word(mut all)) => all.remove(0),
            other => panic!("{other:?}"),
        };
        texts.windows(2).map(step).collect()
    }

    fn beside(steps: Vec<WordEdit>, now: &[&str]) -> Option<Meanwhile> {
        Meanwhile::new(Some(&Edits::Word(steps)), &[], &document(now), None)
    }

    /// The document after these steps, each made as the server does: only over what it has seen.
    fn made(now: &[&str], edits: Option<Edits>) -> Vec<String> {
        let mut lines: Vec<String> = now.iter().map(|&line| line.into()).collect();
        let Some(Edits::Word(steps)) = edits else {
            panic!("{edits:?}")
        };
        for step in steps {
            let WordEdit::Type {
                paragraph,
                seen,
                start,
                end,
                new,
            } = step
            else {
                panic!("{step:?}")
            };
            assert_eq!(lines[paragraph], seen);
            lines[paragraph] = after(&seen, start..end, &new).unwrap();
        }
        lines
    }

    #[test]
    fn changes_in_other_words_of_a_paragraph_both_stay() {
        let now = ["Plan", "The lake is cold today"];
        let steps = typed(1, &["The lake is cold", "The blue lake is cold"]);
        let own = beside(steps, &now).unwrap();
        assert_eq!((own.len(), own.by(0)), (1, By::Other));
        assert_eq!(own.place(0), "Paragraph 2");
        assert_eq!(own.text(0, Side::Current), now[1]);
        assert_eq!(own.text(0, Side::Other), "The blue lake is cold");
        assert_eq!(own.marks(0, Side::Other), [(4..9, true)]);
        assert!(own.marks(0, Side::Current).is_empty());
        let picks = own.first_picks();
        assert_eq!(picks, [MINE]);
        let lines = made(&now, own.steps(&picks).unwrap());
        assert_eq!(lines, ["Plan", "The blue lake is cold today"]);
    }

    #[test]
    fn where_others_changed_the_same_words_somebody_has_to_choose() {
        let now = ["green tiles and slate"];
        let steps = typed(0, &["red tiles and wood", "blue tiles and wood"]);
        let own = beside(steps, &now).unwrap();
        assert_eq!((own.len(), own.by(0)), (1, By::Both));
        assert_eq!(own.steps(&own.first_picks()), Err(0));
        assert_eq!(own.steps(&[THEIRS]), Ok(None));
        let lines = made(&now, own.steps(&[MINE]).unwrap());
        assert_eq!(lines, ["blue tiles and slate"]);
        assert_eq!(
            own.spoken(0, None),
            "Change 1 of 1, Paragraph 1. Others have changed this too. Choose one. Now: “green”. \
             Yours: “blue”. Nothing is chosen yet. All of it reads now: “green tiles and slate”."
        );
    }

    #[test]
    fn each_change_of_a_paragraph_is_a_choice_of_its_own() {
        let texts = [
            "one two three four five",
            "öne two three four five",
            "öne two three four fiver",
        ];
        let now = ["one two 3 four five"];
        let own = beside(typed(0, &texts), &now).unwrap();
        assert_eq!(own.len(), 2);
        assert_eq!(own.marks(1, Side::Current), [(0..3, false), (15..19, true)]);
        let after = |picks: &[Option<Side>]| made(&now, own.steps(picks).unwrap()).remove(0);
        assert_eq!(after(&[MINE, THEIRS]), "öne two 3 four five");
        assert_eq!(after(&[THEIRS, MINE]), "one two 3 four fiver");
        assert_eq!(after(&[MINE, MINE]), "öne two 3 four fiver");
        // Without others in between it is what was typed.
        let old = [texts[0]];
        let own = beside(typed(0, &texts), &old).unwrap();
        let all = own.steps(&own.first_picks()).unwrap();
        assert_eq!(made(&old, all), [texts[2]]);
    }

    #[test]
    fn words_beside_each_other_are_one_change() {
        let steps = typed(0, &["red tall tiles, please", "blue short tiles, please"]);
        let own = beside(steps, &["red tall tiles, please!"]).unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(own.marks(0, Side::Other), [(0..10, true)]);
        // Signs that stand without spaces count one by one.
        let steps = typed(0, &["湖水很冷", "湖水不冷"]);
        let own = beside(steps, &["湖水很冷吗"]).unwrap();
        assert_eq!((own.len(), own.by(0)), (1, By::Other));
        assert_eq!(own.marks(0, Side::Other), [(6..9, true)]);
    }

    #[test]
    fn a_paragraph_is_found_where_it_went() {
        let steps = || typed(1, &["Bring a coat", "Bring a warm coat"]);
        let own = beside(steps(), &["Plan", "New", "Tides", "Bring a coat"]).unwrap();
        assert_eq!((own.place(0), own.by(0)), ("Paragraph 4", By::Other));
        // It went, and others have written into it.
        let own = beside(
            steps(),
            &["New", "Plan", "Please bring a coat, Bring a coat"],
        )
        .unwrap();
        assert_eq!(own.place(0), "Paragraph 3");
        // Two could be it, so nothing is chosen for them.
        let own = beside(steps(), &["Bring a coat", "Tides", "Bring a coat"]).unwrap();
        assert_eq!((own.by(0), own.first_picks()), (By::Unknown, vec![None]));
        // One of two that still stands there is it.
        let own = beside(steps(), &["Bring a coat", "Bring a coat"]).unwrap();
        assert_eq!((own.place(0), own.by(0)), ("Paragraph 2", By::Other));
    }

    #[test]
    fn what_has_no_place_any_more_is_said_and_never_put_elsewhere() {
        let steps = || typed(0, &["Bring a coat", "Bring a warm coat"]);
        assert_eq!(beside(steps(), &["Tides", "Boats"]), None);
        let mut both = steps();
        both.extend(typed(1, &["Tides", "High tides"]));
        both.push(WordEdit::FormatText {
            paragraph: 1,
            seen: "High tides".into(),
            start: 0,
            end: 4,
            format: TextFormat::default(),
            clear: false,
        });
        let own = beside(both, &["Tides"]).unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(
            own.rest(),
            [
                "You changed how some text looks",
                "No place was found any more for “Bring a warm coat”."
            ]
        );
    }

    #[test]
    fn a_paragraph_that_can_not_be_changed_is_no_place() {
        let mut now = document(&["Bring a coat"]);
        if let Content::Word(word) = &mut now
            && let Block::Paragraph(own) = &mut word.blocks[0]
        {
            own.locked.push(Locked {
                start: 0,
                end: 1,
                reason: "A picture.".into(),
            });
        }
        let steps = Edits::Word(typed(0, &["Bring a coat", "Bring a warm coat"]));
        assert_eq!(Meanwhile::new(Some(&steps), &[], &now, None), None);
    }

    #[test]
    fn what_has_arrived_is_not_offered_again() {
        // Google never said so, but it is there.
        let steps = typed(0, &["Tides", "High tides"]);
        let own = beside(steps, &["High tides"]).unwrap();
        assert!(own.is_empty() && own.rest().is_empty());
        let there: Vec<&str> = own.there().collect();
        assert_eq!(there, ["Paragraph 1 already reads “High tides”."]);
        assert_eq!(own.steps(&[]), Ok(None));
        // Typed and taken back again is nothing at all.
        assert_eq!(beside(typed(0, &["a", "ab", "a"]), &["a"]), None);
    }

    #[test]
    fn what_others_wrote_over_can_be_put_back() {
        let review = Review {
            yours: "blue tiles".into(),
            at: Some(files::Place::Paragraph { index: 0 }),
            now: Some("red tiles".into()),
            cell: None,
        };
        // It went on by one paragraph since then.
        let now = ["New", "red tiles"];
        let own = Meanwhile::new(None, std::slice::from_ref(&review), &document(&now), None);
        let own = own.unwrap();
        assert_eq!((own.place(0), own.by(0)), ("Paragraph 2", By::Both));
        assert_eq!(
            made(&now, own.steps(&[MINE]).unwrap()),
            ["New", "blue tiles"]
        );
        let gone = Review { at: None, ..review };
        assert_eq!(Meanwhile::new(None, &[gone], &document(&now), None), None);
    }

    fn costs(cells: &[(&str, CellContent)]) -> Content {
        let cell = |(at, holds): &(&str, CellContent)| Filled {
            at: (*at).into(),
            holds: holds.clone(),
            result: None,
            format: 0,
        };
        Content::Workbook(Workbook {
            sheets: vec![Sheet {
                name: "Costs".into(),
                hidden: false,
                cells: true,
                columns: vec![],
                rows: vec![],
                merged: vec![],
                frozen: (0, 0),
            }],
            formats: vec![],
            cells: vec![Cells {
                sheet: 0,
                cells: cells.iter().map(cell).collect(),
                parted: vec![],
            }],
            from_1904: false,
        })
    }

    fn set(cell: &str, seen: CellContent, new: CellContent) -> SheetEdit {
        SheetEdit::Set {
            sheet: "Costs".into(),
            cell: cell.into(),
            seen,
            content: new,
            number: None,
        }
    }

    /// The same step for a number that was read by this format.
    fn under(mut step: SheetEdit, format: &str) -> SheetEdit {
        if let SheetEdit::Set { number, .. } = &mut step {
            *number = Some(format.into());
        }
        step
    }

    /// Gives the first cell this format.
    fn showing(mut content: Content, format: &str) -> Content {
        if let Content::Workbook(book) = &mut content {
            let own = CellFormat {
                number: Some(format.into()),
                ..CellFormat::default()
            };
            book.formats = vec![CellFormat::default(), own];
            book.cells[0].cells[0].format = 1;
        }
        content
    }

    #[test]
    fn a_number_goes_along_with_the_format_that_it_was_typed_in() {
        const DOLLARS: &str = "\"$\"0";
        const EUROS: &str = "\"€\"0";
        let number = CellContent::Number;
        let step = |seen: f64| set("A1", number(seen), number(20.));
        let edits = Edits::Workbook(vec![under(step(1.), DOLLARS)]);
        let area = Area::new(0..200, 0..26);
        let own = |now: f64, format| {
            let now = showing(costs(&[("A1", number(now))]), format);
            Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap()
        };
        let same = own(1., DOLLARS);
        assert_eq!((same.by(0), same.first_picks()), (By::Unknown, vec![None]));
        let wanted = Edits::Workbook(vec![under(step(1.), DOLLARS)]);
        assert_eq!(same.steps(&[MINE]), Ok(Some(wanted)));
        // Somebody has made euros of it.
        let other = own(1., EUROS);
        assert_eq!((other.by(0), other.first_picks()), (By::Both, vec![None]));
        assert!(other.who(0).contains("the format that it was typed in"));
        let wanted = vec![step(1.), numbered("Costs", "A1", Some(DOLLARS))];
        assert_eq!(other.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
        // A choice for dollars is none for them.
        assert_eq!(same.carry(&[THEIRS], &other), [None]);
        // 20 euros aren't the 20 dollars either.
        let there = own(20., EUROS);
        assert_eq!((there.len(), there.there().count()), (1, 0));
        assert_eq!(own(20., DOLLARS).len(), 0);
    }

    /// The save has arrived, and right after it somebody has made euros of the cell.
    #[test]
    fn an_amount_that_others_wrote_over_comes_back_in_its_own_currency() {
        const DOLLARS: &str = "\"$\"0";
        const EUROS: &str = "\"€\"0";
        let number = CellContent::Number;
        let area = Area::new(0..200, 0..26);
        let own = |now: f64, format| {
            let review = Review {
                yours: "20".into(),
                at: Some(files::Place::Cell {
                    sheet: "Costs".into(),
                    cell: "A1".into(),
                }),
                now: Some(now.to_string()),
                cell: Some(ReviewedCell {
                    yours: number(20.),
                    number: Some(DOLLARS.into()),
                    now: Some(number(now)),
                }),
            };
            let there = showing(costs(&[("A1", number(now))]), format);
            Meanwhile::new(None, &[review], &there, Some(("Costs", &area))).unwrap()
        };
        // Also if the number is the same: 20 euros aren't 20 dollars.
        for now in [30., 20.] {
            let other = own(now, EUROS);
            assert_eq!((other.len(), other.first_picks()), (1, vec![None]));
            assert!(other.who(0).contains("the format that it was typed in"));
            let wanted = vec![
                set("A1", number(now), number(20.)),
                numbered("Costs", "A1", Some(DOLLARS)),
            ];
            assert_eq!(other.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
        }
        let same = own(30., DOLLARS);
        let wanted = vec![under(set("A1", number(30.), number(20.)), DOLLARS)];
        assert_eq!(same.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
    }

    #[test]
    fn a_text_that_others_wrote_over_does_not_become_a_formula() {
        let text = |text: &str| CellContent::Text(text.into());
        let review = |yours: CellContent| Review {
            yours: "=1+1".into(),
            at: Some(files::Place::Cell {
                sheet: "Costs".into(),
                cell: "A1".into(),
            }),
            now: Some("25%".into()),
            cell: Some(ReviewedCell {
                yours,
                number: None,
                now: Some(text("25%")),
            }),
        };
        let now = costs(&[("A1", text("25%"))]);
        let area = Area::new(0..200, 0..26);
        let own = |review| Meanwhile::new(None, &[review], &now, Some(("Costs", &area)));
        for (yours, reads) in [
            (text("=1+1"), "'=1+1"),
            (CellContent::Formula("1+1".into()), "=1+1"),
        ] {
            let own = own(review(yours.clone())).unwrap();
            assert_eq!(own.text(0, Side::Other), reads);
            let wanted = vec![set("A1", text("25%"), yours)];
            assert_eq!(own.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
        }
        // The words alone don't say which of the two it was, so nothing is made of them.
        let mut alone = vec![review(text("=1+1")), review(text("=1+1"))];
        alone[0].cell = None;
        let own = Meanwhile::new(None, &alone, &now, Some(("Costs", &area))).unwrap();
        let lost = "No place was found any more for “=1+1”.";
        assert_eq!((own.len(), own.rest()), (1, &[lost.to_owned()][..]));
    }

    #[test]
    fn a_choice_never_goes_to_another_paragraph_that_reads_the_same() {
        let mut steps = typed(0, &["red", "blue"]);
        steps.extend(typed(1, &["red", "blue"]));
        let old = beside(steps.clone(), &["red", "red"]).unwrap();
        assert_eq!(old.len(), 2);
        // Somebody has written the first one, so only the second one is left.
        let new = beside(steps, &["blue", "red"]).unwrap();
        assert_eq!((new.len(), new.place(0)), (1, "Paragraph 2"));
        assert_eq!(old.carry(&[THEIRS, MINE], &new), [MINE]);
    }

    #[test]
    fn a_cell_is_taken_as_a_whole() {
        let number = CellContent::Number;
        let edits = Edits::Workbook(vec![
            set("A1", number(1.), number(2.)),
            set("A1", number(2.), number(3.)),
            set("B2", CellContent::Empty, CellContent::Text("late".into())),
            set("C1", number(5.), number(6.)),
            set("D1", number(5.), number(6.)),
            set("D1", number(6.), number(5.)),
        ]);
        let now = costs(&[("A1", number(1.)), ("B2", number(9.)), ("C1", number(6.))]);
        let area = Area::new(0..200, 0..26);
        let own = Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap();
        assert_eq!((own.len(), own.place(1)), (2, "Costs, B2"));
        assert_eq!((own.by(0), own.by(1)), (By::Unknown, By::Both));
        let there: Vec<&str> = own.there().collect();
        assert_eq!(there, ["Costs, C1 already reads “6”."]);
        let wanted = vec![
            under(set("A1", number(1.), number(3.)), "General"),
            set("B2", number(9.), CellContent::Text("late".into())),
        ];
        assert_eq!(own.steps(&[MINE, MINE]), Ok(Some(Edits::Workbook(wanted))));
    }

    /// The server refused `=B6*2` for the empty B7, because somebody has added a row above. B7 is
    /// empty again, and another row.
    #[test]
    fn no_cell_is_chosen_only_because_it_reads_as_before() {
        let formula = CellContent::Formula("B6*2".into());
        let number = CellContent::Number;
        let edits = Edits::Workbook(vec![
            set("B7", CellContent::Empty, formula.clone()),
            set("C7", CellContent::Empty, number(4.)),
        ]);
        let compare = |rows| {
            let area = Area::new(rows, 0..26);
            let now = costs(&[("B6", number(1.))]);
            Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap()
        };
        let own = compare(0..200);
        assert_eq!((own.first_picks(), own.len()), (vec![None; 2], 2));
        assert!(own.is_as_before(0) && own.who(0).contains("another cell by now"));
        let wanted = vec![
            set("B7", CellContent::Empty, formula),
            under(set("C7", CellContent::Empty, number(4.)), "General"),
        ];
        assert_eq!(own.steps(&[MINE; 2]), Ok(Some(Edits::Workbook(wanted))));
        // The sheet is read once more, and that says nothing about its rows either.
        let mut picks = [MINE, THEIRS];
        own.ask_again(&mut picks);
        assert_eq!(picks, [None, THEIRS]);
        // Nobody sees what a formula reads down there. A number needs the same words in its cell.
        let away = compare(800..1_000);
        assert_eq!(away.first_picks(), [None; 2]);
        assert!(!away.is_as_before(0) && away.who(0).contains("Scroll there first"));
        assert_eq!(away.steps(&[MINE; 2]), Err(0));
        assert!(matches!(away.steps(&[THEIRS, MINE]), Ok(Some(_))));
    }

    /// Google never said whether it has them. They can have been there, and somebody took them back.
    #[test]
    fn nothing_is_chosen_while_nobody_knows_what_arrived() {
        let steps = || typed(0, &["The lake is cold", "The blue lake is cold"]);
        let mut own = beside(steps(), &["The lake is cold"]).unwrap();
        assert_eq!(own.first_picks(), [MINE]);
        own.doubt_all();
        assert_eq!((own.by(0), own.first_picks()), (By::Unknown, vec![None]));
        assert_eq!(own.steps(&own.first_picks()), Err(0));
    }

    #[test]
    fn a_day_that_was_typed_comes_back_as_one() {
        let number = CellContent::Number;
        let format = || numbered("Costs", "A1", Some("yyyy-mm-dd"));
        let edits = Edits::Workbook(vec![set("A1", number(1.5), number(46_384.)), format()]);
        let area = Area::new(0..200, 0..26);
        let own = |now: f64| {
            let now = costs(&[("A1", number(now))]);
            let region = region::Region::of("de_DE");
            let area = Some(("Costs", &area));
            Meanwhile::in_region(region, Some(&edits), &[], &now, area).unwrap()
        };
        let other = own(2.5);
        let texts = (other.text(0, Side::Current), other.text(0, Side::Other));
        assert_eq!(texts, ("2,5", "2026-12-28"));
        assert!(other.rest().is_empty());
        let wanted = vec![set("A1", number(2.5), number(46_384.)), format()];
        assert_eq!(other.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
        // Somebody has written the number there without its format, and that is said.
        let same = own(46_384.);
        assert_eq!(same.rest(), ["You changed how A1 looks"]);
        assert_eq!((same.len(), same.there().count()), (0, 1));
    }

    #[test]
    fn nothing_is_emptied_for_cells_that_do_not_become_one() {
        let number = CellContent::Number;
        let text = |text: &str| CellContent::Text(text.into());
        let edits = Edits::Workbook(vec![
            set("A1", number(1.), number(2.)),
            set("C1", text("June"), CellContent::Empty),
            SheetEdit::MergeCells {
                sheet: "Costs".into(),
                range: "B1:C1".into(),
            },
        ]);
        let now = costs(&[
            ("A1", number(1.)),
            ("B1", text("May")),
            ("C1", text("June")),
        ]);
        let area = Area::new(0..200, 0..26);
        let own = Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap();
        assert_eq!((own.len(), own.place(0)), (1, "Costs, A1"));
        assert_eq!(own.rest(), ["You joined the cells B1:C1"]);
    }

    #[test]
    fn a_choice_for_a_cell_stays_when_somebody_scrolls_away() {
        let number = CellContent::Number;
        let edits = Edits::Workbook(vec![
            set("A1", number(1.), number(3.)),
            set("A2", number(5.), number(6.)),
            set("A3", number(7.), number(8.)),
            set("Z900", CellContent::Empty, number(7.)),
        ]);
        let now = costs(&[("A1", number(1.)), ("A2", number(9.)), ("A3", number(8.))]);
        let compare = |now: &Content, rows| {
            let area = Area::new(rows, 0..26);
            Meanwhile::new(Some(&edits), &[], now, Some(("Costs", &area))).unwrap()
        };
        let top = compare(&now, 0..200);
        // Nobody has seen the last one since, so it only goes over what it held before.
        assert_eq!(top.first_picks(), [None; 3]);
        assert!(top.who(2).starts_with("This isn’t on screen."));
        // Mira wants neither the first nor the last one any more.
        let picks = [THEIRS, MINE, THEIRS];
        let mut end = compare(&costs(&[]), 800..1_000);
        end.recall(&top);
        let kept = top.carry(&picks, &end);
        assert_eq!((end.len(), &kept[..]), (3, &picks[..]));
        // The third one was there already, and is no choice down here either.
        assert_eq!(end.there().count(), 1);
        let steps = vec![under(set("A2", number(9.), number(6.)), "General")];
        assert_eq!(end.steps(&kept), Ok(Some(Edits::Workbook(steps))));
        // Without that nobody would know here what the second one holds.
        assert_eq!(compare(&costs(&[]), 800..1_000).len(), 4);
        // Whatever somebody writes into a cell meanwhile asks again.
        let now = costs(&[("A1", number(2.)), ("A2", number(9.)), ("A3", number(8.))]);
        let mut again = compare(&now, 0..200);
        again.recall(&end);
        assert_eq!(end.carry(&kept, &again), [None, MINE, THEIRS]);
    }

    fn slides(texts: &[&str]) -> Content {
        let slide = |text: &&str| Slide {
            hidden: false,
            layout: None,
            notes: false,
            background: None,
            shapes: vec![Shape {
                id: 2,
                name: "Text".into(),
                kind: ShapeKind::Shape,
                placeholder: None,
                geometry: None,
                inherited: false,
                grouped: false,
                fill: None,
                shade: None,
                image: None,
                line: aulora_api::documents::Line {
                    paint: None,
                    width: None,
                },
                text: Some(0),
                paragraphs: vec![SlideParagraph {
                    text: (*text).into(),
                    locked: vec![],
                    runs: vec![],
                    align: None,
                    level: 0,
                    list: None,
                }],
            }],
        };
        Content::Deck(Deck {
            slides: texts.iter().map(slide).collect(),
            ..Deck::default()
        })
    }

    #[test]
    fn a_line_of_a_slide_goes_where_its_slide_is_now() {
        let on = |slide: usize| Spot::Slide {
            slide,
            text: 0,
            paragraph: 0,
        };
        let steps = line_change(on(0), "Tides", "High tides").unwrap();
        let now = slides(&["New", "Tides", "Boats"]);
        let own = Meanwhile::new(Some(&steps), &[], &now, None).unwrap();
        assert_eq!((own.place(0), own.by(0)), ("Slide 2", By::Other));
        assert_eq!(
            own.steps(&[MINE]),
            Ok(line_change(on(1), "Tides", "High tides"))
        );
        // Another line of the same slide is nearer than any of the next one.
        let line = Spot::Slide {
            slide: 0,
            text: 2,
            paragraph: 5,
        };
        assert!(far(on(0), line) < far(on(0), on(1)));
    }

    #[test]
    fn a_paragraph_that_still_stands_there_is_not_taken_for_another() {
        // The first one is gone, and the second one looks much like it.
        let mut steps = typed(0, &["Bring a red coat", "Bring a warm red coat"]);
        steps.extend(typed(1, &["Bring a blue coat", "Bring a new blue coat"]));
        let own = beside(steps, &["Bring a blue coat"]).unwrap();
        assert_eq!(own.text(0, Side::Other), "Bring a new blue coat");
        assert_eq!((own.len(), own.rest().len()), (1, 1));
    }

    #[test]
    fn choices_stay_while_others_go_on_elsewhere() {
        let texts = ["red tiles and wood", "blue tiles and slate"];
        let now = ["green tiles and wood"];
        let old = beside(typed(0, &texts), &now).unwrap();
        assert_eq!(old.first_picks(), [None, MINE]);
        // Somebody writes above it.
        let new = beside(typed(0, &texts), &["New", now[0]]).unwrap();
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [MINE, THEIRS]);
        // Now the word itself is another one.
        let new = beside(typed(0, &texts), &["grey tiles and wood"]).unwrap();
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [None, THEIRS]);
    }
}
