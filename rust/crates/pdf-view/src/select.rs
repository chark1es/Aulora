//! Letters on a page: which one is at a place, which lines a part of the text covers, and where
//! some words are. Places are in points from the page's upper left corner. It draws nothing.

use std::{ops::Range, sync::Arc};

use aulora_api::files::PageText;
use aulora_client_edit::find;

/// Left, top, right and bottom.
pub type Area = [f32; 4];

/// How much a line above or below counts more than a letter beside.
const LINE: f32 = 4.;

/// Between two letters of the document, before the one with this number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub page: usize,
    pub at: usize,
}

/// What somebody has selected. `from` stays when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chosen {
    pub from: Spot,
    pub to: Spot,
}

impl Chosen {
    pub fn is_empty(self) -> bool {
        self.from == self.to
    }

    pub fn pages(self) -> std::ops::RangeInclusive<usize> {
        self.from.min(self.to).page..=self.from.max(self.to).page
    }

    /// The letters of one page that belong to it.
    pub fn on(self, page: usize, text: &PageText) -> Range<usize> {
        let (first, last) = (self.from.min(self.to), self.from.max(self.to));
        let count = text.boxes.len();
        let start = if page == first.page { first.at } else { 0 };
        let end = if page == last.page { last.at } else { count };
        start.min(count)..end.min(count).max(start.min(count))
    }
}

/// What is known of a page that somebody has selected something of.
#[derive(Clone, Copy)]
pub enum Known<'a> {
    Text(&'a PageText),
    Waits,
    Failed,
}

/// Whether all of a selection is here. A part of it must never pass for the whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    /// Nothing is selected.
    Nothing,
    /// This page is still on its way.
    Waits(usize),
    /// This page can't be read.
    Failed(usize),
    /// All that the server could read. If there is a page, that wasn't all of its text.
    Whole(Option<usize>),
}

impl Cover {
    pub fn is_whole(self) -> bool {
        matches!(self, Self::Whole(_))
    }

    /// What to say about it, and whether it is a problem.
    pub fn said(self) -> Option<(String, bool)> {
        match self {
            Self::Nothing | Self::Whole(None) => None,
            Self::Waits(page) => Some((
                format!("Page {} of what you selected is still loading.", page + 1),
                false,
            )),
            Self::Failed(page) => Some((
                format!(
                    "Page {} of what you selected couldn’t be read, so nothing of it can be copied or marked.",
                    page + 1
                ),
                true,
            )),
            Self::Whole(Some(page)) => Some((
                format!(
                    "Not all of the text on page {} could be read, so some of it can be missing in what you selected.",
                    page + 1
                ),
                false,
            )),
        }
    }
}

pub fn cover<'a>(chosen: Option<Chosen>, known: impl Fn(usize) -> Known<'a>) -> Cover {
    let Some(chosen) = chosen.filter(|chosen| !chosen.is_empty()) else {
        return Cover::Nothing;
    };
    let (mut waits, mut cut) = (None, None);
    for page in chosen.pages() {
        match known(page) {
            Known::Failed => return Cover::Failed(page),
            Known::Waits => {
                waits.get_or_insert(page);
            }
            // What is missing can stand anywhere on it.
            Known::Text(text) if !text.complete => {
                cut.get_or_insert(page);
            }
            Known::Text(_) => {}
        }
    }
    waits.map_or(Cover::Whole(cut), Cover::Waits)
}

fn is_drawn(area: &Area) -> bool {
    area[2] > area[0] && area[3] > area[1]
}

fn away(from: f32, to: f32, at: f32) -> f32 {
    (from - at).max(at - to).max(0.)
}

/// The nearest place between two letters. Nothing on a page without any.
pub fn nearest(text: &PageText, (x, y): (f32, f32)) -> Option<usize> {
    let drawn = text.boxes.iter().enumerate().filter(|(_, it)| is_drawn(it));
    let far = |area: &Area| away(area[0], area[2], x) + LINE * away(area[1], area[3], y);
    let (at, area) = drawn.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)))?;
    Some(at + usize::from(x > (area[0] + area[2]) / 2.))
}

/// Whether there is a letter right here, for the shape of the pointer and for a click beside
/// all text.
pub fn is_on_text(text: &PageText, (x, y): (f32, f32)) -> bool {
    let on = |area: &Area| away(area[0], area[2], x) + away(area[1], area[3], y) < 3.;
    text.boxes.iter().any(|area| is_drawn(area) && on(area))
}

/// One area for each line.
pub fn lines(text: &PageText, letters: Range<usize>) -> Vec<Area> {
    let mut lines: Vec<Area> = vec![];
    for area in text.boxes.get(letters).unwrap_or_default() {
        if !is_drawn(area) {
            continue;
        }
        let high = area[3] - area[1];
        if let Some(line) = lines.last_mut() {
            let common = line[3].min(area[3]) - line[1].max(area[1]);
            let beside = area[0] - line[2];
            // Another column can stand at the same height, and in some scripts the next letter
            // is to the left.
            let near = beside < 3. * high && line[0] - area[2] < 3. * high;
            if common > high.min(line[3] - line[1]) / 2. && near {
                *line = [
                    line[0].min(area[0]),
                    line[1].min(area[1]),
                    line[2].max(area[2]),
                    line[3].max(area[3]),
                ];
                continue;
            }
        }
        lines.push(*area);
    }
    lines
}

pub fn words(text: &PageText, letters: &Range<usize>) -> String {
    let all = text.text.chars();
    all.skip(letters.start).take(letters.len()).collect()
}

/// The letters around this one that are like it: a word, or a gap.
pub fn word(text: &PageText, at: usize) -> Range<usize> {
    let all: Vec<char> = text.text.chars().collect();
    let Some(own) = all.get(at.min(all.len().saturating_sub(1))) else {
        return 0..0;
    };
    let kind = |letter: &char| (letter.is_alphanumeric(), letter.is_whitespace());
    let same = |letter: &&char| kind(letter) == kind(own);
    let at = at.min(all.len() - 1);
    let before = all[..at].iter().rev().take_while(same).count();
    let after = all[at..].iter().take_while(same).count();
    at - before..at + after
}

/// The end of the next word, or the start of the one before.
pub fn step(text: &PageText, at: usize, on: bool) -> usize {
    let all: Vec<char> = text.text.chars().collect();
    let at = at.min(all.len());
    let gap = |letter: &&char| !letter.is_alphanumeric();
    let own = |letter: &&char| letter.is_alphanumeric();
    if on {
        let rest = &all[at..];
        let gaps = rest.iter().take_while(gap).count();
        at + gaps + rest[gaps..].iter().take_while(own).count()
    } else {
        let rest = &all[..at];
        let gaps = rest.iter().rev().take_while(gap).count();
        let rest = &rest[..at - gaps];
        at - gaps - rest.iter().rev().take_while(own).count()
    }
}

/// Letters as somebody types them, one space for every gap, and nothing for the hyphens that a
/// line may end with.
/// Each has the number of the letter that it comes from.
fn folded(text: &str) -> Vec<(char, usize)> {
    let mut folded: Vec<(char, usize)> = vec![];
    for (at, letter) in text.chars().enumerate() {
        if letter.is_whitespace() {
            if folded.last().is_some_and(|(last, _)| *last != ' ') {
                folded.push((' ', at));
            }
            continue;
        }
        folded.extend(find::folded(letter).map(|typed| (typed, at)));
    }
    folded
}

/// What somebody looks for, for [`find`].
pub fn needle(phrase: &str) -> Arc<[char]> {
    folded(phrase.trim())
        .into_iter()
        .map(|(it, _)| it)
        .collect()
}

/// Where these words are on a page, also over the end of a line. Never two in one place.
pub fn find(text: &str, phrase: &[char]) -> Vec<Range<usize>> {
    let all = folded(text);
    let mut found = vec![];
    let mut at = 0;
    while !phrase.is_empty() && at + phrase.len() <= all.len() {
        let here = &all[at..at + phrase.len()];
        if here.iter().map(|(letter, _)| letter).eq(phrase) {
            found.push(here[0].1..here[here.len() - 1].1 + 1);
            at += phrase.len();
        } else {
            at += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters of 10 by 10 points in lines that are 12 apart. A space isn't drawn.
    fn page(text: &str) -> PageText {
        let (mut x, mut y) = (0., 0.);
        let boxes = text.chars().map(|letter| {
            let own = [x, y, x + 10., y + 10.];
            if letter == '\n' {
                (x, y) = (0., y + 12.);
                return [0.; 4];
            }
            x += 10.;
            if letter == ' ' { [0.; 4] } else { own }
        });
        PageText {
            boxes: boxes.collect(),
            text: text.into(),
            complete: true,
            missing: false,
        }
    }

    fn find(text: &PageText, phrase: &str) -> Vec<Range<usize>> {
        super::find(&text.text, &needle(phrase))
    }

    #[test]
    fn a_selection_is_whole_only_with_all_of_its_pages() {
        let (whole, mut cut) = (page("Tiles"), page("Slate"));
        cut.complete = false;
        let at = |page| Spot { page, at: 2 };
        let chosen = Some(Chosen {
            from: at(4),
            to: at(1),
        });
        let text = |_| Known::Text(&whole);
        assert_eq!(cover(None, text), Cover::Nothing);
        assert_eq!(cover(chosen, text), Cover::Whole(None));
        // Whoever jumped from the first page to the last has never seen those in between.
        let jumped = |page| match page {
            1 | 4 => Known::Text(&whole),
            _ => Known::Waits,
        };
        assert_eq!(cover(chosen, jumped), Cover::Waits(2));
        let broken = |page| match page {
            3 => Known::Failed,
            _ => jumped(page),
        };
        assert_eq!(cover(chosen, broken), Cover::Failed(3));
        let short = |page| match page {
            3 => Known::Text(&cut),
            _ => Known::Text(&whole),
        };
        assert_eq!(cover(chosen, short), Cover::Whole(Some(3)));
        for (cover, says) in [(Cover::Waits(2), true), (Cover::Whole(None), false)] {
            assert_eq!((cover.said().is_some(), cover.is_whole()), (says, !says));
        }
    }

    #[test]
    fn a_click_finds_the_nearest_place_between_letters() {
        let page = page("Tiles\nare in");
        assert_eq!(nearest(&page, (2., 5.)), Some(0));
        assert_eq!(nearest(&page, (8., 5.)), Some(1));
        // Right of the first line, and under the last one.
        assert_eq!(nearest(&page, (300., 5.)), Some(5));
        assert_eq!(nearest(&page, (0., 90.)), Some(6));
        assert_eq!(nearest(&self::page(" \n"), (0., 0.)), None);
        assert!(is_on_text(&page, (12., 5.)) && !is_on_text(&page, (300., 5.)));
    }

    #[test]
    fn a_selection_has_one_area_for_each_line() {
        let mut page = page("Tiles\nare in");
        assert_eq!(
            lines(&page, 1..10),
            [[10., 0., 50., 10.], [0., 12., 30., 22.]]
        );
        assert_eq!(lines(&page, 0..99), Vec::<Area>::new());
        // Two columns stand beside each other.
        page.boxes[3] = [400., 0., 410., 10.];
        page.boxes[4] = [410., 0., 420., 10.];
        assert_eq!(lines(&page, 0..5).len(), 2);
    }

    #[test]
    fn a_selection_goes_over_pages_in_both_directions() {
        let page = page("Tiles");
        let (a, b) = (Spot { page: 1, at: 2 }, Spot { page: 3, at: 4 });
        for chosen in [Chosen { from: a, to: b }, Chosen { from: b, to: a }] {
            assert_eq!(chosen.pages(), 1..=3);
            assert_eq!(chosen.on(1, &page), 2..5);
            assert_eq!(chosen.on(2, &page), 0..5);
            assert_eq!(chosen.on(3, &page), 0..4);
        }
        // The page can have changed to a shorter one.
        let far = Chosen {
            from: Spot { page: 0, at: 9 },
            to: Spot { page: 0, at: 12 },
        };
        assert_eq!(far.on(0, &page), 5..5);
    }

    #[test]
    fn words_are_found_over_lines_and_in_any_case() {
        let page = page("The ROOF\ntiles, a ro\u{ad}\nof");
        assert_eq!(find(&page, "roof  Tiles"), std::slice::from_ref(&(4..14)));
        assert_eq!(words(&page, &(4..14)), "ROOF\ntiles");
        assert_eq!(find(&page, "e"), [2..3, 12..13]);
        assert!(find(&page, "  ").is_empty() && find(&page, "roofs").is_empty());
        assert_eq!(find(&self::page("aaaa"), "aa"), [0..2, 2..4]);
        let page = self::page("don\u{2019}t \u{fb01}nd");
        assert_eq!(find(&page, "'t find"), std::slice::from_ref(&(3..9)));
    }

    #[test]
    fn steps_go_from_word_to_word() {
        let page = page("The roof, tiles");
        assert_eq!(word(&page, 5), 4..8);
        assert_eq!((word(&page, 3), word(&page, 99)), (3..4, 10..15));
        assert_eq!((step(&page, 0, true), step(&page, 3, true)), (3, 8));
        assert_eq!((step(&page, 15, false), step(&page, 10, false)), (10, 4));
        assert_eq!((step(&page, 15, true), step(&page, 0, false)), (15, 0));
        assert_eq!(word(&self::page(""), 0), 0..0);
    }
}
