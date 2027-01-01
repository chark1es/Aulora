//! What somebody typed into a Google document while others were faster, beside what stands there
//! now. No older version of it is here, but each step names the words that it was made for. Those,
//! the words after it and the words of today say who has changed what.
//!
//! **Nothing goes anywhere unless somebody chooses that.** A paragraph is only known by its number and
//! its words, and a cell by its name. After something above it went or came, both can be those of
//! another one, also if it reads as before: a second project whose status is pending, too. So each
//! place is named with what stands before it, and none is chosen beforehand.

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
    look::{Line, Look, Spot, line_change, lines, place, tables},
    region,
    told::did,
    typed::{Around, means_same, numbered, said, usual},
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
    /// Parts of its text look different now, and what is typed over it has one look.
    is_parted: bool,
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
        let look = self.is_parted == other.is_parted;
        look && under && self.is(other) && self.seen == other.seen && self.number == other.number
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
    /// Some of the letters that would go look different than the others.
    is_mixed: bool,
    /// How those letters look, see [`look_of`].
    looks: String,
}

/// A paragraph or a cell.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    to: To,
    name: String,
    now: String,
    mine: String,
    parts: Vec<Part>,
    /// What stands around a paragraph, see [`around_line`]. Another one doesn't have the same.
    before: String,
    /// Another paragraph has the same words, so only its place tells them apart.
    is_repeated: bool,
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
    /// With the cell that it is in.
    there: Vec<(String, Cell)>,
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
pub(crate) fn after(seen: &str, range: Range<usize>, new: &str) -> Option<String> {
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

/// So many places are offered if nobody can say which one it is.
const OFFERED: usize = 4;

/// Where something that somebody typed can belong, as places in the lines of today.
enum Home {
    /// All of it stands at its place already, and in whichever paragraph that is by now.
    There(usize),
    /// The same place, and nothing else looks like it. It can be another one all the same.
    Here(usize),
    /// It can be one of these, and only the person knows. None if nothing is left of it.
    Perhaps(Vec<usize>),
}

/// Finds where each belongs. **A paragraph is known by its place and its words together.** The same
/// words elsewhere can be another paragraph, another box of a slide, or the same one after a new line
/// above it.
fn homes(own: &[OwnLine], lines: &[Line]) -> Vec<Home> {
    let can = |at: usize| lines[at].spot.is_some() && lines[at].locked.is_none();
    let text = |at: usize| lines[at].text.as_str();
    let spots: HashMap<Spot, usize> = (0..lines.len())
        .filter(|at| can(*at))
        .filter_map(|at| Some((lines[at].spot?, at)))
        .collect();
    // Each place by the first change that is for it. Two can't both go into one line.
    let mut taken = HashMap::new();
    let mut places = vec![];
    for (nth, own) in own.iter().enumerate() {
        let at = spots.get(&own.spot).copied();
        let at = at.filter(|at| *taken.entry(*at).or_insert(nth) == nth);
        // Whether it stands there word for word, as before or as they typed it.
        let stands = at.is_some_and(|at| text(at) == own.was || text(at) == own.mine);
        places.push((at, stands));
    }
    // Where one still stands is no place for another, and a line can be that of any that has its
    // words and doesn't stand at its own place.
    let held: HashMap<usize, usize> = places
        .iter()
        .enumerate()
        .filter_map(|(nth, (at, stands))| Some(((*at).filter(|_| *stands)?, nth)))
        .collect();
    let mut wanted: HashMap<&str, Vec<usize>> = HashMap::new();
    for (nth, own) in own.iter().enumerate() {
        if !places[nth].1 {
            wanted.entry(&own.was).or_default().push(nth);
        }
    }
    let home = |nth: usize| {
        let (own, (at, stands)) = (&own[nth], places[nth]);
        let is_wanted = |at: usize| {
            let by = wanted.get(text(at));
            by.is_some_and(|by| by.iter().any(|other| *other != nth))
        };
        let place = at.filter(|at| stands || !is_wanted(*at));
        let away = |at: usize| {
            lines[at]
                .spot
                .map_or(usize::MAX, |spot| far(own.spot, spot))
        };
        let is_other = |at: &usize| {
            let is_free = can(*at) && held.get(at).is_none_or(|by| *by == nth);
            is_free && Some(*at) != place && text(*at) != own.mine
        };
        // Lines that read as this one did.
        let same = (0..lines.len()).filter(|at| text(*at) == own.was);
        let mut others: Vec<usize> = same.filter(is_other).collect();
        others.sort_by_key(|at| away(*at));
        let mut offers = vec![];
        if let Some(at) = place.filter(|_| stands) {
            let is_there = text(at) == own.mine;
            if others.is_empty() && is_there {
                return Home::There(at);
            }
            if others.is_empty() && !is_wanted(at) {
                return Home::Here(at);
            }
            offers.extend((!is_there).then_some(at));
        } else {
            let was = bag(&own.was);
            let alike = |at: usize| Some(share(&was, &bag(text(at)))).filter(|it| *it >= ALIKE);
            let here = place.and_then(alike);
            if others.is_empty() {
                let near = (0..lines.len()).filter(is_other);
                let near = near.filter(|at| !is_wanted(*at));
                let mut near: Vec<_> = near.filter_map(|at| Some((alike(at)?, at))).collect();
                near.sort_by_key(|(share, at)| (Reverse(*share), away(*at)));
                let best = near.first().map(|(share, _)| *share);
                if let Some(at) = place.filter(|_| here > best) {
                    return Home::Here(at);
                }
                others.extend(near.into_iter().map(|(_, at)| at));
            }
            // A box of a slide can have quite other words by now, and still be the same one.
            let is_box = matches!(own.spot, Spot::Slide { .. });
            offers.extend(place.filter(|_| here.is_some() || is_box));
        }
        offers.extend(others);
        offers.truncate(OFFERED);
        Home::Perhaps(offers)
    };
    (0..own.len()).map(home).collect()
}

/// What stands before a line, on the same slide if it is on one.
fn before(lines: &[Line], at: usize) -> &str {
    let above = lines[..at].iter().rev();
    let mut above = above.take_while(|line| !matches!(line.look, Look::Slide(_)));
    let found = above.find(|line| line.spot.is_some() && !line.text.trim().is_empty());
    found.map_or("", |line| &line.text)
}

/// By what a choice for a line is known again in a newer version: the lines before and behind it, and
/// how many read as it does. A box that went leaves its number and its words to the next one.
fn around_line(lines: &[Line], at: usize) -> String {
    let behind = lines[at + 1..].iter();
    let mut behind = behind.take_while(|line| !matches!(line.look, Look::Slide(_)));
    let behind = behind.find(|line| line.spot.is_some() && !line.text.trim().is_empty());
    let behind = behind.map_or("", |line| &line.text);
    let same = lines.iter().filter(|line| line.text == lines[at].text);
    format!("{}\0{behind}\0{}", before(lines, at), same.count())
}

/// How these letters look, for whoever compares it with another time. It is empty if nothing is said of
/// them.
fn look_of(line: &Line, letters: &Range<usize>) -> String {
    let inside = line.parts.iter().filter_map(|part| {
        let start = part.range.start.max(letters.start);
        let end = part.range.end.min(letters.end);
        let is_in = start < end;
        is_in.then(|| {
            let at = start - letters.start..end - letters.start;
            format!("{at:?}{:?}", part.format)
        })
    });
    inside.collect()
}

/// Whether some of these letters look different than the others.
fn is_mixed(line: &Line, letters: &Range<usize>) -> bool {
    let is_inside = |at: usize| letters.start < at && at < letters.end;
    let mut looks = line.parts.iter().map(|part| &part.range);
    looks.any(|range| is_inside(range.start) || is_inside(range.end))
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
            is_mixed: false,
            looks: String::new(),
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

/// The same with what stands before it, so that somebody knows which one it is.
fn name_with(spot: Spot, before: &str) -> String {
    const MOST: usize = 40;
    let mut name = name_of(spot);
    if let Spot::Slide { text, .. } = spot {
        name = format!("{name}, box {}", text + 1);
    }
    let short = match before.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", &before[..end]),
        None => before.to_owned(),
    };
    if !short.is_empty() {
        name = format!("{name}, after {}", quoted(&short));
    }
    name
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
        let is_perhaps_there = made.put_lines(own_lines, now);
        made.put_cells(own_cells, now, area, region);
        if made.places.is_empty() && made.there.is_empty() && !is_perhaps_there {
            return None;
        }
        made.count();
        Some(made)
    }

    fn lose(&mut self, mine: &str) {
        let words = format!("No place was found any more for {}.", quoted(mine));
        self.rest.push(words);
    }

    /// The words stand where they were typed. **That doesn't say that they are this person's:** after the
    /// paragraph went, or its box, the next one has its number, and can have been approved long before. So
    /// it is no place for them, and only the person drops them.
    fn can_be_another(&mut self, mine: &str, name: &str) {
        self.rest.push(format!(
            "{name} already reads {}, but nobody can say whether that is yours.",
            quoted(mine)
        ));
    }

    /// True if some of it can be there already.
    fn put_lines(&mut self, mut own: Vec<OwnLine>, now: &Content) -> bool {
        let lines = lines(now);
        // Typed and taken back again.
        own.retain(|own| !own.is_base || own.was != own.mine);
        let mut used = BTreeSet::new();
        let (mut placed, mut is_perhaps_there) = (vec![], false);
        for (own, home) in own.iter().zip(homes(&own, &lines)) {
            let (offers, sure) = match home {
                Home::There(at) => {
                    let name = lines[at]
                        .spot
                        .map(|spot| name_with(spot, before(&lines, at)));
                    self.can_be_another(&own.mine, &name.unwrap_or_default());
                    is_perhaps_there = true;
                    continue;
                }
                Home::Here(at) => (vec![at], true),
                Home::Perhaps(all) => (all, false),
            };
            let mut has_place = false;
            for at in offers {
                let line = &lines[at];
                // Two steps can't both begin with the same words.
                let Some(spot) = line.spot.filter(|_| !used.contains(&at)) else {
                    continue;
                };
                let name = name_with(spot, before(&lines, at));
                let was = own.is_base.then_some(own.was.as_str());
                let mut parts = parts(was, &line.text, &own.mine);
                if parts.is_empty() {
                    if sure {
                        // Others have made the same change, and more.
                        self.can_be_another(&line.text, &name);
                        (has_place, is_perhaps_there) = (true, true);
                    }
                    continue;
                }
                for part in &mut parts {
                    part.is_mixed = is_mixed(line, &part.now);
                    part.looks = look_of(line, &part.now);
                    // That nobody else has changed these words doesn't say that they are the same ones.
                    if !sure || part.by == By::Other {
                        part.by = By::Unknown;
                    }
                }
                has_place |= used.insert(at);
                let place = Place {
                    to: To::Line(spot),
                    name,
                    before: around_line(&lines, at),
                    is_repeated: lines.iter().filter(|own| own.text == line.text).count() > 1,
                    now: line.text.clone(),
                    mine: own.mine.clone(),
                    parts,
                    is_away: false,
                };
                placed.push((at, place));
            }
            if !has_place {
                self.lose(&own.mine);
                let same = lines.iter().find(|line| line.text == own.mine);
                if let Some(spot) = same.and_then(|line| line.spot) {
                    self.rest.push(format!(
                        "{} reads the same, but nobody can say whether that is yours.",
                        name_of(spot)
                    ));
                }
            }
        }
        placed.sort_unstable_by_key(|(at, _)| *at);
        self.places
            .extend(placed.into_iter().map(|(_, place)| place));
        is_perhaps_there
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
            let is_back = own.is_base && own.was == own.mine;
            // Typed and taken back again.
            if is_back && own.number.is_none() {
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
            // Nor are 20 dollars, typed as such, the 20 euros that somebody has written there meanwhile.
            let holds = cell.as_ref().and_then(|cell| cell.holds.as_ref());
            let is_other = own.number.as_deref().is_some_and(|number| {
                let is_same = holds.unwrap_or(&CellContent::Empty) == &own.mine;
                !is_away && is_same && !means_same(&own.mine, Some(number), there)
            });
            let is_moved = moved.is_some() || is_other;
            // Only its format was another one.
            if is_back && !is_other {
                self.rest.extend(format().into_iter().flatten());
                continue;
            }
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
            let is_same = seen == own.mine && !is_other;
            if is_same && own.number.as_deref().is_some_and(|own| Some(own) != there) {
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
                is_parted: cell.as_ref().is_some_and(|cell| cell.is_parted),
            };
            // The same number can be another amount by now. That is only seen where the cell is.
            if to.seen == to.content && !is_moved && !is_away {
                let words = format!("{name} already reads {}.", quoted(&mine));
                self.there.push((words, to));
                continue;
            }
            let part = Part {
                now: 0..now.len(),
                mine: 0..mine.len(),
                by: if is_old { By::Unknown } else { By::Both },
                is_mixed: false,
                looks: String::new(),
            };
            self.places.push(Place {
                to: To::Cell(to),
                name,
                before: String::new(),
                is_repeated: false,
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
                if let Some((words, cell)) = old.there.iter().find(|(_, cell)| cell.is(own)) {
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

    /// The document is another one by now, so whoever took theirs looks once more: for each cell, and for
    /// a paragraph if others have the same words or if parts of it look different. Two projects with the
    /// same status can have changed places, and then only what stands further away says which is which.
    pub fn ask_again(&self, picks: &mut [Option<Side>]) {
        for (at, pick) in picks.iter_mut().enumerate() {
            let is_repeated = self.at(at).is_some_and(|(place, _)| place.is_repeated);
            let is_open = self.cell(at).is_some() || is_repeated || self.is_mixed(at);
            if is_open && *pick == Some(Side::Other) {
                *pick = None;
            }
        }
    }

    /// Whether this is a cell on screen that reads as it did when somebody typed into it, and would
    /// lose nothing of its look.
    pub fn is_as_before(&self, change: usize) -> bool {
        let is_here = self.at(change).is_some_and(|(place, _)| !place.is_away);
        let is_whole = self.cell(change).is_some_and(|cell| !cell.is_parted);
        is_here && is_whole && self.by(change) == By::Unknown
    }

    /// A cell that isn't on screen and has to be seen first: nobody knows there what a formula would
    /// read, as what the same number is shown by now, or whether parts of a text look different.
    fn is_blind(&self, change: usize) -> bool {
        let is_away = self.at(change).is_some_and(|(place, _)| place.is_away);
        let of = |cell: &Cell| {
            matches!(cell.content, CellContent::Formula(_))
                || matches!(cell.seen, CellContent::Text(_))
                || cell.seen == cell.content
        };
        is_away && self.cell(change).is_some_and(of)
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

    /// By what a change of a paragraph is known again. The look of the letters that would go belongs to
    /// it: whoever chose before somebody made some of them bold hasn't seen that.
    fn key(&self, change: usize) -> [&str; 5] {
        let words = |side| self.words(change, side);
        let mine = self.text(change, Side::Other);
        let (before, looks) = match self.at(change) {
            Some((place, part)) => (place.before.as_str(), part.looks.as_str()),
            None => ("", ""),
        };
        [
            mine,
            words(Side::Current),
            words(Side::Other),
            before,
            looks,
        ]
    }

    /// [`By::Both`] or [`By::Unknown`]. What only others have changed is no choice, and that nobody
    /// else has changed the words doesn't say that this is still the same place.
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

    /// Whether what would go has more than one look.
    fn is_mixed(&self, change: usize) -> bool {
        let is_parted = self.cell(change).is_some_and(|cell| cell.is_parted);
        is_parted || self.at(change).is_some_and(|(_, part)| part.is_mixed)
    }

    /// Who has changed it, in a sentence.
    pub fn who(&self, change: usize) -> &'static str {
        if self.is_blind(change) {
            return "This isn’t on screen. Scroll there first: nobody can say from here what it would come to.";
        }
        if self.at(change).is_some_and(|(place, _)| place.is_away) {
            return "This isn’t on screen. Yours only goes there if it still reads as you last saw it.";
        }
        if self.cell(change).is_some_and(|cell| cell.is_moved) {
            return "Others have changed how this cell shows numbers. Yours comes with the format that it was typed in. Choose one.";
        }
        if self.is_mixed(change) {
            return "Parts of this look different. Yours gives all of it one look. Choose one.";
        }
        if self.is_as_before(change) {
            return "This reads as before, but it can be another cell by now, such as after a new row. Choose one.";
        }
        match self.by(change) {
            By::Both => "Others have changed this too. Choose one.",
            _ => "This can be another place by now. Choose one.",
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

    /// What was typed into cells and is in the document already. Nothing is lost there.
    pub fn there(&self) -> impl Iterator<Item = &str> {
        self.there.iter().map(|(words, _)| words.as_str())
    }

    /// What can't be taken over here. **Show it, and offer to copy it:** it is gone once somebody
    /// goes on.
    pub fn rest(&self) -> &[String] {
        &self.rest
    }

    /// What is chosen before anybody has looked: nothing.
    pub fn first_picks(&self) -> Vec<Option<Side>> {
        vec![None; self.len()]
    }

    /// The choices for a newer look at the same document. A choice stays where it still is between
    /// the same words, and the rest begins anew.
    pub fn carry(&self, picks: &[Option<Side>], new: &Self) -> Vec<Option<Side>> {
        /// The changes of paragraphs by their words. A paragraph can have gone elsewhere.
        fn by_words(of: &Meanwhile) -> HashMap<[&str; 5], Vec<usize>> {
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
        let pick = |at| picks.get(found(at)?).copied().flatten();
        (0..new.len()).map(pick).collect()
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
        assert_eq!((own.len(), own.by(0)), (1, By::Unknown));
        assert_eq!(own.place(0), "Paragraph 2, after “Plan”");
        assert_eq!(own.text(0, Side::Current), now[1]);
        assert_eq!(own.text(0, Side::Other), "The blue lake is cold");
        assert_eq!(own.marks(0, Side::Other), [(4..9, true)]);
        assert!(own.marks(0, Side::Current).is_empty());
        assert_eq!(own.first_picks(), [None]);
        let lines = made(&now, own.steps(&[MINE]).unwrap());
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
        let all = own.steps(&vec![MINE; own.len()]).unwrap();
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
        assert_eq!((own.len(), own.by(0)), (1, By::Unknown));
        assert_eq!(own.marks(0, Side::Other), [(6..9, true)]);
    }

    #[test]
    fn a_paragraph_is_found_where_it_went() {
        let steps = || typed(1, &["Bring a coat", "Bring a warm coat"]);
        // Nobody can tell a new line above it from another paragraph with the same words.
        let own = beside(steps(), &["Plan", "New", "Tides", "Bring a coat"]).unwrap();
        assert_eq!(own.place(0), "Paragraph 4, after “Tides”");
        assert_eq!((own.by(0), own.first_picks()), (By::Unknown, vec![None]));
        // It went, and others have written into it.
        let own = beside(
            steps(),
            &["New", "Plan", "Please bring a coat, Bring a coat"],
        )
        .unwrap();
        assert_eq!(own.place(0), "Paragraph 3, after “Plan”");
        // Two could be it, so both are offered and none is chosen.
        let now = ["Bring a coat", "Tides", "Bring a coat"];
        let own = beside(steps(), &now).unwrap();
        assert_eq!((own.len(), own.first_picks()), (2, vec![None; 2]));
        let lines = made(&now, own.steps(&[THEIRS, MINE]).unwrap());
        assert_eq!(lines, ["Bring a coat", "Tides", "Bring a warm coat"]);
        // The same if one of them stands where it was: it can be the other one, one line lower.
        let own = beside(steps(), &["Bring a coat", "Bring a coat"]).unwrap();
        assert_eq!((own.len(), own.first_picks()), (2, vec![None; 2]));
        let own = beside(steps(), &["Tides", "Bring a coat"]).unwrap();
        assert_eq!(own.place(0), "Paragraph 2, after “Tides”");
        assert_eq!(own.first_picks(), [None]);
    }

    /// The status of each of two projects, typed while there was no connection. Meanwhile somebody has
    /// put the second project first, and only its name says so.
    #[test]
    fn two_changes_of_the_same_words_are_not_chosen_after_their_headings_changed_places() {
        let mut steps = typed(1, &["Pending", "Approved"]);
        steps.extend(typed(3, &["Pending", "Rejected"]));
        let own = beside(steps, &["Bridge", "Pending", "Harbour", "Pending"]).unwrap();
        assert_eq!((own.len(), own.first_picks()), (2, vec![None; 2]));
        assert_eq!(own.place(0), "Paragraph 2, after “Bridge”");
        assert_eq!(own.place(1), "Paragraph 4, after “Harbour”");
        assert_eq!(own.steps(&own.first_picks()), Err(0));
    }

    /// The first project is gone, and the second one has its number and its words.
    #[test]
    fn what_took_the_place_of_another_is_not_chosen() {
        let steps = || typed(1, &["Pending", "Approved"]);
        let old = beside(steps(), &["Bridge", "Pending", "Harbour", "Pending"]).unwrap();
        let new = beside(steps(), &["Harbour", "Pending"]).unwrap();
        assert_eq!((new.len(), new.first_picks()), (1, vec![None]));
        assert_eq!(new.place(0), "Paragraph 2, after “Harbour”");
        assert!(new.who(0).contains("another place by now"));
        // Nor is a choice that was for the first one.
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [None]);
        // It can have been written there, and be somebody else's.
        let there = beside(steps(), &["Harbour", "Approved"]).unwrap();
        assert_eq!((there.len(), there.there().count()), (0, 0));
        assert_eq!(
            there.rest(),
            [
                "Paragraph 2, after “Harbour” already reads “Approved”, but nobody can say whether that is yours."
            ]
        );
    }

    /// Theo has rejected the first project, and Mira's change was for that one.
    #[test]
    fn a_change_never_goes_to_another_box_with_the_same_words() {
        let two = |first: &str, second: &str| {
            let mut deck = slides(&[first]);
            let Content::Deck(own) = &mut deck else {
                unreachable!()
            };
            let mut other = own.slides[0].shapes[0].clone();
            (other.id, other.text) = (3, Some(1));
            other.paragraphs[0].text = second.into();
            own.slides[0].shapes.push(other);
            deck
        };
        let on = |text: usize| Spot::Slide {
            slide: 0,
            text,
            paragraph: 0,
        };
        let steps = line_change(on(0), "Pending", "Approved").unwrap();
        let beside = |now: &Content| Meanwhile::new(Some(&steps), &[], now, None).unwrap();
        let own = beside(&two("Rejected", "Pending"));
        assert_eq!((own.len(), own.first_picks()), (2, vec![None; 2]));
        let places = [own.place(0), own.place(1)];
        assert_eq!(
            places,
            ["Slide 1, box 1", "Slide 1, box 2, after “Rejected”"]
        );
        let wanted = line_change(on(0), "Rejected", "Approved");
        assert_eq!(own.steps(&[MINE, THEIRS]), Ok(wanted));
        // That somebody else's box says so already is no reason to forget it.
        let own = beside(&two("Rejected", "Approved"));
        assert_eq!((own.len(), own.there().count()), (1, 0));
        assert_eq!(
            (own.place(0), own.first_picks()),
            ("Slide 1, box 1", vec![None])
        );
        // Council 9, 510 of seat 5: nor does the box at its place. That can be the second one, which was
        // approved before, and has the number of the first one since somebody took that away.
        for now in [two("Approved", "Rejected"), slides(&["Approved"])] {
            let own = beside(&now);
            assert_eq!((own.len(), own.there().count()), (0, 0));
            assert_eq!(
                own.rest(),
                [
                    "Slide 1, box 1 already reads “Approved”, but nobody can say whether that is yours."
                ]
            );
        }
        // It reads as before, and nobody can say whether it is still the same box.
        let own = beside(&two("Pending", "Rejected"));
        assert_eq!(
            (own.place(0), own.first_picks()),
            ("Slide 1, box 1", vec![None])
        );
        // Somebody takes the first one away. The other one gets its number, and no choice for it.
        let both = beside(&two("Pending", "Pending"));
        let left = beside(&slides(&["Pending"]));
        assert_eq!((left.len(), left.first_picks()), (1, vec![None]));
        assert_eq!(both.carry(&[MINE, THEIRS], &left), [None]);
    }

    #[test]
    fn the_same_words_in_another_paragraph_are_not_mine() {
        let steps = || typed(0, &["Pending", "Approved"]);
        let own = beside(steps(), &["Rejected", "Boats", "Approved"]);
        assert_eq!(
            own, None,
            "nothing is left of it, and that is said elsewhere"
        );
        let mut both = steps();
        both.extend(typed(1, &["Boats", "Red boats"]));
        let own = beside(both, &["Rejected", "Boats", "Approved"]).unwrap();
        assert_eq!((own.len(), own.there().count()), (1, 0));
        assert_eq!(
            own.rest(),
            [
                "No place was found any more for “Approved”.",
                "Paragraph 3 reads the same, but nobody can say whether that is yours.",
            ]
        );
    }

    #[test]
    fn letters_of_several_looks_are_not_replaced_without_a_word() {
        let mut now = document(&["red tall tiles"]);
        if let Content::Word(word) = &mut now
            && let Block::Paragraph(own) = &mut word.blocks[0]
        {
            own.runs.push(aulora_api::documents::Run {
                start: 0,
                end: 3,
                format: TextFormat {
                    bold: Some(true),
                    ..TextFormat::default()
                },
            });
        }
        let own = |mine: &str| {
            let steps = Edits::Word(typed(0, &["red tall tiles", mine]));
            Meanwhile::new(Some(&steps), &[], &now, None).unwrap()
        };
        let mixed = own("blue short tiles");
        assert_eq!(mixed.first_picks(), [None]);
        assert!(mixed.who(0).contains("Yours gives all of it one look"));
        assert!(!own("red tall boats").who(0).contains("one look"));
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
        assert!(own.is_empty() && own.there().count() == 0);
        // It can be somebody else's, too, so the person says that it isn't needed any more.
        assert_eq!(
            own.rest(),
            ["Paragraph 1 already reads “High tides”, but nobody can say whether that is yours."]
        );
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
        assert_eq!(own.place(0), "Paragraph 2, after “New”");
        assert_eq!(own.first_picks(), [None]);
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
            lines: vec![],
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

    /// Mira looks at other cells by now, and can't see that her 20 dollars are euros.
    #[test]
    fn an_amount_that_is_not_on_screen_is_never_said_to_be_there() {
        let number = CellContent::Number;
        let review = Review {
            yours: "20".into(),
            at: Some(files::Place::Cell {
                sheet: "Costs".into(),
                cell: "A1".into(),
            }),
            now: Some("20".into()),
            cell: Some(ReviewedCell {
                yours: number(20.),
                number: Some("\"$\"0".into()),
                now: Some(number(20.)),
            }),
        };
        let own = |sheet: &str, rows: Range<usize>| {
            let (now, area) = (costs(&[]), Area::new(rows, 0..26));
            let review = std::slice::from_ref(&review);
            Meanwhile::new(None, review, &now, Some((sheet, &area))).unwrap()
        };
        for away in [own("Costs", 800..1_000), own("Plan", 0..200)] {
            assert_eq!((away.len(), away.there().count()), (1, 0));
            assert_eq!(away.first_picks(), [None]);
            assert!(away.who(0).contains("Scroll there first"));
            // Nobody can put it there without seeing it, and leaving it is a choice like any other.
            assert_eq!(away.steps(&[MINE]), Err(0));
            assert_eq!(away.steps(&[THEIRS]), Ok(None));
        }
    }

    #[test]
    fn a_text_with_several_looks_is_asked_about_by_itself() {
        let text = |text: &str| CellContent::Text(text.into());
        let edits = Edits::Workbook(vec![
            set("A1", text("tiles"), text("boats")),
            set("A2", text("sand"), text("stones")),
        ]);
        let own = |parted: &[&str]| {
            let mut now = costs(&[("A1", text("tiles")), ("A2", text("sand"))]);
            if let Content::Workbook(book) = &mut now {
                book.cells[0].parted = parted.iter().map(|&cell| cell.into()).collect();
            }
            let area = Area::new(0..200, 0..26);
            Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap()
        };
        let (old, new) = (own(&[]), own(&["A2"]));
        assert!(old.is_as_before(0) && old.is_as_before(1));
        // One button for all of them doesn't take it along.
        assert!(new.is_as_before(0) && !new.is_as_before(1));
        assert!(new.who(1).contains("Yours gives all of it one look"));
        // Whoever chose before that hasn't seen it.
        assert_eq!(old.carry(&[MINE, MINE], &new), [MINE, None]);
    }

    /// Somebody can have made a part of it bold since then, and nobody sees that from here.
    #[test]
    fn a_text_that_is_not_on_screen_is_seen_before_it_is_replaced() {
        let text = |text: &str| CellContent::Text(text.into());
        let edits = Edits::Workbook(vec![
            set("A1", text("high tide"), text("low tide")),
            set("A2", text("sand"), CellContent::Empty),
            set("A3", CellContent::Number(1.), CellContent::Number(2.)),
        ]);
        let area = Area::new(800..1_000, 0..26);
        let own = Meanwhile::new(Some(&edits), &[], &costs(&[]), Some(("Costs", &area))).unwrap();
        for at in [0, 1] {
            assert!(own.who(at).contains("Scroll there first"));
            let picks = [0, 1, 2].map(|own| if own == at { MINE } else { THEIRS });
            assert_eq!(own.steps(&picks), Err(at));
        }
        assert_eq!(own.steps(&[THEIRS; 3]), Ok(None));
        // A number has one look, and the server says whether it is still that one.
        assert!(matches!(own.steps(&[THEIRS, THEIRS, MINE]), Ok(Some(_))));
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
        assert_eq!(new.place(0), "Paragraph 2, after “blue”");
        assert_eq!(
            (new.len(), old.carry(&[THEIRS, MINE], &new)),
            (1, vec![None])
        );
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
        // Somebody has written the number there without its format, and that is no day.
        let same = own(46_384.);
        assert_eq!((same.len(), same.there().count()), (1, 0));
        assert!(same.rest().is_empty());
        assert_eq!(same.by(0), By::Both);
        let wanted = vec![set("A1", number(46_384.), number(46_384.)), format()];
        assert_eq!(same.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
    }

    /// Council 9, 508 of seat 4: Mira types `$20` into an empty cell, and somebody has written €20 there.
    #[test]
    fn an_amount_that_was_typed_with_its_currency_is_not_there_in_another_one() {
        const DOLLARS: &str = "\"$\"0";
        let number = CellContent::Number;
        let format = || numbered("Costs", "A1", Some(DOLLARS));
        let area = Area::new(0..200, 0..26);
        let own = |was: CellContent, now: f64, shows: &str| {
            let edits = Edits::Workbook(vec![set("A1", was, number(20.)), format()]);
            let now = showing(costs(&[("A1", number(now))]), shows);
            Meanwhile::new(Some(&edits), &[], &now, Some(("Costs", &area))).unwrap()
        };
        // Also if the cell held the 20 before, and only the dollars are new.
        for was in [CellContent::Empty, number(20.)] {
            for shows in ["\"€\"0", "\"$\"0,", "0%", "yyyy-mm-dd"] {
                let other = own(was.clone(), 20., shows);
                assert_eq!((other.len(), other.there().count()), (1, 0), "{shows}");
                assert_eq!(other.first_picks(), [None]);
                assert!(other.rest().is_empty(), "{shows}");
                assert!(!other.is_as_before(0));
                assert!(other.who(0).contains("the format that it was typed in"));
                assert_eq!(other.steps(&[THEIRS]), Ok(None));
                let wanted = vec![set("A1", number(20.), number(20.)), format()];
                assert_eq!(other.steps(&[MINE]), Ok(Some(Edits::Workbook(wanted))));
            }
        }
        let euros = own(CellContent::Empty, 20., "\"€\"0");
        let both = [Side::Current, Side::Other].map(|side| euros.text(0, side).to_owned());
        assert!(both[0].contains('€') && both[1].contains('$'), "{both:?}");
        // The same money in other letters is the same amount.
        let same = own(CellContent::Empty, 20., "[$$-409]0");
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
        // It can be the one at its place with other words, or the slide went on by one.
        assert_eq!((own.len(), own.first_picks()), (2, vec![None; 2]));
        assert_eq!(own.place(1), "Slide 2, box 1");
        assert_eq!(
            own.steps(&[THEIRS, MINE]),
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
        let now = "green tiles and wood";
        let old = beside(typed(1, &texts), &["Plan", now]).unwrap();
        assert_eq!(old.first_picks(), [None; 2]);
        // Somebody writes further above, and it still stands behind the same words.
        let new = beside(typed(1, &texts), &["New", "Plan", now]).unwrap();
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [MINE, THEIRS]);
        // Behind other words it can be another one.
        let new = beside(typed(1, &texts), &["New", "Boats", now]).unwrap();
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [None; 2]);
        // Now the word itself is another one.
        let new = beside(typed(1, &texts), &["Plan", "grey tiles and wood"]).unwrap();
        assert_eq!(old.carry(&[MINE, THEIRS], &new), [None, THEIRS]);
    }

    /// Council 9, 503 of seat 4: the two projects change places while Mira looks at other changes. What
    /// stands right around each status is the same, and only the names further up say which one it is.
    #[test]
    fn a_choice_for_words_that_come_twice_is_asked_for_again() {
        let project = |name: &'static str| [name, "Status", "Pending", "Owner"];
        let [bridge, harbour] = [project("Bridge"), project("Harbour")];
        let mut steps = typed(2, &["Pending", "Approved"]);
        steps.extend(typed(6, &["Pending", "Rejected"]));
        steps.extend(typed(8, &["High tides", "Low tides"]));
        let end = ["High tides"];
        let old = beside(steps.clone(), &[&bridge[..], &harbour, &end].concat()).unwrap();
        let new = beside(steps, &[&harbour[..], &bridge, &end].concat()).unwrap();
        let picks = [MINE, MINE, MINE];
        let mut kept = old.carry(&picks, &new);
        new.ask_again(&mut kept);
        // The words that are there only once are still the same ones.
        assert_eq!(kept, [None, None, MINE]);
        assert_eq!(new.steps(&kept), Err(0));
        // That something stays as it is does no harm anywhere.
        let mut kept = old.carry(&[THEIRS, THEIRS, MINE], &new);
        new.ask_again(&mut kept);
        assert_eq!(kept, [THEIRS, THEIRS, MINE]);
    }

    /// Council 9, 504 of seat 4: somebody makes the first letters bold after Mira has chosen.
    #[test]
    fn a_choice_does_not_take_away_a_look_that_came_after_it() {
        let steps = Edits::Word(typed(0, &["Pending", "Rejected"]));
        let bold = |range: Option<Range<usize>>| {
            let mut now = document(&["Pending"]);
            if let Content::Word(word) = &mut now
                && let Block::Paragraph(own) = &mut word.blocks[0]
            {
                let run = range.map(|range| aulora_api::documents::Run {
                    start: range.start,
                    end: range.end,
                    format: TextFormat {
                        bold: Some(true),
                        ..TextFormat::default()
                    },
                });
                own.runs = run.into_iter().collect();
            }
            Meanwhile::new(Some(&steps), &[], &now, None).unwrap()
        };
        let (plain, part, all) = (bold(None), bold(Some(0..3)), bold(Some(0..7)));
        assert_eq!(plain.carry(&[MINE], &bold(None)), [MINE]);
        for new in [&part, &all] {
            assert_eq!(plain.carry(&[MINE], new), [None]);
        }
        assert!(part.who(0).contains("Yours gives all of it one look"));
        assert_eq!(part.carry(&[MINE], &bold(Some(0..4))), [None]);
        // Of a newer document they are asked in any case.
        let mut kept = [MINE];
        part.ask_again(&mut kept);
        assert_eq!(kept, [None]);
    }
}
