//! How a line or a cell looks, and changing that: bold and the like, colours and sizes, links,
//! headings, lists and which side a text is on. In a line it can be for a part of the letters, and
//! in a table for several cells.

use std::ops::Range;

use aulora_api::documents::{
    Align, CellFormat, Content, Deck, Edits, Horizontal, Link, ListItem, ListKind, Run, SheetEdit,
    SlideEdit, SlideParagraph, Style, TextFormat, Word, WordEdit, is_address,
};

use crate::{
    canvas::{COLORS, Look},
    cells::SIZES,
    grid::Area,
    look::{Spot, Table},
    structure::{Offer, find},
};

/// What all of a text is. Where only a part is, it says no.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// Something that is so or isn't. Its edits make it the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Toggle {
    pub offer: Offer,
    pub on: bool,
}

/// More levels of headings aren't offered.
const LEVELS: u8 = 3;
const HEADINGS: [(&str, &str); LEVELS as usize] = [
    ("heading.1", "Heading 1"),
    ("heading.2", "Heading 2"),
    ("heading.3", "Heading 3"),
];

/// What every letter in the range says of itself, or else its style.
fn all<T: Clone + PartialEq>(
    runs: &[Run],
    given: &TextFormat,
    range: &Range<usize>,
    own: impl Fn(&TextFormat) -> Option<T>,
) -> Option<T> {
    let style = own(given);
    let inside = |run: &&Run| run.start.max(range.start) < run.end.min(range.end);
    let mut said = runs
        .iter()
        .filter(inside)
        .map(|run| own(&run.format).or_else(|| style.clone()));
    let Some(first) = said.next() else {
        return style;
    };
    said.all(|own| own == first).then_some(first).flatten()
}

fn marks(runs: &[Run], given: &TextFormat, range: &Range<usize>) -> Marks {
    let is = |own: fn(&TextFormat) -> Option<bool>| all(runs, given, range, own).unwrap_or(false);
    Marks {
        bold: is(|it| it.bold),
        italic: is(|it| it.italic),
        underline: is(|it| it.underline),
        strike: is(|it| it.strike),
    }
}

/// What a style says, with the styles that it stands on.
pub fn given(styles: &[Style], id: Option<&String>) -> TextFormat {
    let mut all = TextFormat::default();
    let mut next = id;
    // A file can have styles that stand on each other in a circle.
    for _ in 0..styles.len() {
        let Some(own) = styles.iter().find(|own| Some(&own.id) == next) else {
            break;
        };
        all.bold = all.bold.or(own.format.bold);
        all.italic = all.italic.or(own.format.italic);
        all.underline = all.underline.or(own.format.underline);
        all.strike = all.strike.or(own.format.strike);
        all.size = all.size.or(own.format.size);
        all.color = all.color.or_else(|| own.format.color.clone());
        next = own.based_on.as_ref();
    }
    all
}

/// What a line looks like where its letters say nothing.
pub(crate) fn of_style(word: &Word, style: Option<&String>) -> Marks {
    marks(&[], &given(&word.styles, style), &(0..0))
}

pub(crate) fn of_cell(format: Option<&CellFormat>) -> Marks {
    let is = |own: fn(&CellFormat) -> Option<bool>| format.and_then(own).unwrap_or(false);
    Marks {
        bold: is(|it| it.bold),
        italic: is(|it| it.italic),
        underline: is(|it| it.underline),
        strike: is(|it| it.strike),
    }
}

/// Bold and the like, each with what it is now and the format that makes it the other.
fn each(marks: Marks) -> [(&'static str, &'static str, bool, TextFormat); 4] {
    let none = TextFormat::default;
    [
        (
            "bold",
            "Bold",
            marks.bold,
            TextFormat {
                bold: Some(!marks.bold),
                ..none()
            },
        ),
        (
            "italic",
            "Italic",
            marks.italic,
            TextFormat {
                italic: Some(!marks.italic),
                ..none()
            },
        ),
        (
            "underline",
            "Underlined",
            marks.underline,
            TextFormat {
                underline: Some(!marks.underline),
                ..none()
            },
        ),
        (
            "strike",
            "Struck through",
            marks.strike,
            TextFormat {
                strike: Some(!marks.strike),
                ..none()
            },
        ),
    ]
}

fn toggle(key: &'static str, words: &'static str, on: bool, edits: Edits) -> Toggle {
    Toggle {
        offer: Offer { key, words, edits },
        on,
    }
}

const SIDES: [(&str, &str, Align); 3] = [
    ("left", "Left", Align::Left),
    ("center", "In the middle", Align::Center),
    ("right", "Right", Align::Right),
];
const LISTS: [(&str, &str, ListKind); 2] = [
    ("list.bullet", "List", ListKind::Bullet),
    ("list.number", "Numbered list", ListKind::Number),
];

/// The letters of a line that a change is for.
struct Letters<'a> {
    spot: Spot,
    text: &'a str,
    runs: &'a [Run],
    given: TextFormat,
    range: Range<usize>,
}

impl<'a> Letters<'a> {
    /// `part` counts letters. Nothing in an empty line could be bold.
    fn find(content: &'a Content, spot: Spot, part: Option<&Range<usize>>) -> Option<Self> {
        let (text, runs, given) = match (content, spot) {
            (Content::Word(word), Spot::Paragraph(paragraph)) => {
                let (own, _) = find(&word.blocks, paragraph, None)?;
                let given = given(&word.styles, own.style.as_ref());
                (own.text.as_str(), own.runs.as_slice(), given)
            }
            (Content::Deck(deck), Spot::Slide { .. }) => {
                let own = deck_line(deck, spot)?;
                (
                    own.text.as_str(),
                    own.runs.as_slice(),
                    TextFormat::default(),
                )
            }
            _ => return None,
        };
        let count = text.chars().count();
        let part = part.map(|part| part.start.min(count)..part.end.min(count));
        let range = part.filter(|part| !part.is_empty()).unwrap_or(0..count);
        (count > 0).then_some(Self {
            spot,
            text,
            runs,
            given,
            range,
        })
    }

    fn says<T: Clone + PartialEq>(&self, own: impl Fn(&TextFormat) -> Option<T>) -> Option<T> {
        all(self.runs, &self.given, &self.range, own)
    }

    fn set(&self, format: TextFormat) -> Edits {
        let (seen, clear) = (self.text.to_owned(), false);
        let Range { start, end } = self.range;
        match self.spot {
            Spot::Paragraph(paragraph) => Edits::Word(vec![WordEdit::FormatText {
                paragraph,
                seen,
                start,
                end,
                format,
                clear,
            }]),
            Spot::Slide {
                slide,
                text,
                paragraph,
            } => Edits::Deck(vec![SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                seen,
                start,
                end,
                format,
                clear,
            }]),
        }
    }

    fn toggles(&self) -> [Toggle; 4] {
        let marks = marks(self.runs, &self.given, &self.range);
        each(marks).map(|(key, words, on, format)| toggle(key, words, on, self.set(format)))
    }
}

/// The links of a line of a Word file or a Google Doc.
fn links(content: &Content, spot: Spot) -> Option<&[Link]> {
    let (Content::Word(word), Spot::Paragraph(paragraph)) = (content, spot) else {
        return None;
    };
    let (own, _) = find(&word.blocks, paragraph, None)?;
    Some(&own.links)
}

fn touched<'a>(
    links: &'a [Link],
    range: &Range<usize>,
) -> impl Iterator<Item = &'a Link> + use<'a> {
    let Range { start, end } = *range;
    let all = links.iter();
    all.filter(move |link| link.start < end && start < link.end)
}

/// Whether the letters of a line can lead somewhere, and where they do already. A presentation
/// has no links here.
pub fn leads(content: &Content, spot: Spot, part: Option<&Range<usize>>) -> Option<Vec<String>> {
    let letters = Letters::find(content, spot, part)?;
    let all = touched(links(content, spot)?, &letters.range);
    Some(all.map(|link| link.target.clone()).collect())
}

/// What somebody means by an address that they type.
fn meant(typed: &str) -> String {
    let typed = typed.trim();
    let has_kind = typed.contains("://") || typed.to_ascii_lowercase().starts_with("mailto:");
    if has_kind || typed.is_empty() {
        typed.to_owned()
    } else if typed.contains('@') && !typed.contains('/') {
        format!("mailto:{typed}")
    } else {
        format!("https://{typed}")
    }
}

/// The step that lets the letters lead there, or with an empty address nowhere any more. Nothing
/// if they do already.
///
/// # Errors
///
/// Words for the person.
pub fn lead(
    content: &Content,
    spot: Spot,
    part: Option<&Range<usize>>,
    typed: &str,
) -> Result<Option<Edits>, &'static str> {
    const NONE: &str = "Only words of a document can lead somewhere.";
    let letters = Letters::find(content, spot, part).ok_or(NONE)?;
    let (links, Spot::Paragraph(paragraph)) = (links(content, spot).ok_or(NONE)?, spot) else {
        return Err(NONE);
    };
    let (target, range) = (meant(typed), letters.range.clone());
    let all: Vec<&Link> = touched(links, &range).collect();
    if target.is_empty() && all.is_empty() {
        return Ok(None);
    }
    if !target.is_empty() {
        if !is_address(&target) {
            return Err(
                "A link leads to a page, such as https://example.org, or to an address for mail.",
            );
        }
        match all.as_slice() {
            [] => {}
            [one] if one.start <= range.start && range.end <= one.end => {
                if one.target == target {
                    return Ok(None);
                }
            }
            _ => return Err("A part of these letters is a link already. Take that away first."),
        }
    }
    Ok(Some(Edits::Word(vec![WordEdit::Link {
        paragraph,
        seen: letters.text.to_owned(),
        start: range.start,
        end: range.end,
        target,
    }])))
}

/// Colours for the letters of a line, or for a part of them.
pub fn inks(content: &Content, spot: Spot, part: Option<&Range<usize>>) -> Vec<Look> {
    let Some(letters) = Letters::find(content, spot, part) else {
        return vec![];
    };
    let own = letters.says(|format| format.color.clone());
    let all = COLORS.iter().filter_map(|(name, color)| {
        let color = (*color)?;
        let low = name.to_lowercase();
        Some(Look {
            key: format!("ink.{low}"),
            words: format!("Text: {low}"),
            on: own
                .as_ref()
                .is_some_and(|own| own.eq_ignore_ascii_case(color)),
            color: Some(color),
            edits: letters.set(TextFormat {
                color: Some(color.to_owned()),
                ..TextFormat::default()
            }),
        })
    });
    all.collect()
}

/// How large the letters of a line are, or a part of them.
pub fn sizes(content: &Content, spot: Spot, part: Option<&Range<usize>>) -> Vec<Look> {
    let Some(letters) = Letters::find(content, spot, part) else {
        return vec![];
    };
    let own = letters.says(|format| format.size);
    let all = SIZES.iter().map(|&size| Look {
        key: format!("size.{size}"),
        words: size.to_string(),
        // Texts count in half points.
        on: own == Some(size * 2),
        color: None,
        edits: letters.set(TextFormat {
            size: Some(size * 2),
            ..TextFormat::default()
        }),
    });
    all.collect()
}

fn deck_line(deck: &Deck, spot: Spot) -> Option<&SlideParagraph> {
    let Spot::Slide {
        slide,
        text,
        paragraph,
    } = spot
    else {
        return None;
    };
    let mut shapes = deck.slides.get(slide)?.shapes.iter();
    let shape = shapes.find(|shape| shape.text == Some(text))?;
    shape.paragraphs.get(paragraph)
}

fn word_line(word: &Word, wanted: usize) -> Vec<Toggle> {
    let Some((own, _)) = find(&word.blocks, wanted, None) else {
        return vec![];
    };
    let (paragraph, seen) = (own.index, || own.text.clone());
    let change = |style, align, list, no_list| {
        Edits::Word(vec![WordEdit::FormatParagraph {
            paragraph,
            seen: seen(),
            style,
            align,
            list,
            no_list,
        }])
    };
    let mut all = vec![];
    for (level, (key, words)) in (1..=LEVELS).zip(HEADINGS) {
        let mut styles = word.styles.iter();
        let style = styles.find(|own| own.kind == "paragraph" && own.heading == Some(level));
        let Some(style) = style else { continue };
        let on = own.style.as_ref() == Some(&style.id);
        // Off again is a plain paragraph.
        let to = if on { String::new() } else { style.id.clone() };
        all.push(toggle(key, words, on, change(Some(to), None, None, false)));
    }
    for (key, words, kind) in LISTS {
        let on = own.list.is_some_and(|list| list.kind == kind);
        let level = own.list.map_or(0, |list| list.level);
        let list = (!on).then_some(ListItem { kind, level });
        all.push(toggle(key, words, on, change(None, None, list, on)));
    }
    for (key, words, side) in SIDES {
        let on = own.align.unwrap_or(Align::Left) == side;
        if !on {
            all.push(toggle(
                key,
                words,
                on,
                change(None, Some(side), None, false),
            ));
        }
    }
    all
}

/// How a line of a document or of a slide looks, and what can be changed about it. Bold and the
/// like are for `part`, which counts letters, and everything else is for the whole line.
pub fn at_line(content: &Content, spot: Spot, part: Option<&Range<usize>>) -> Vec<Toggle> {
    let letters = Letters::find(content, spot, part);
    let mut all: Vec<Toggle> = letters
        .map(|own| own.toggles())
        .into_iter()
        .flatten()
        .collect();
    all.extend(match (content, spot) {
        (Content::Word(word), Spot::Paragraph(paragraph)) => word_line(word, paragraph),
        (Content::Deck(deck), Spot::Slide { .. }) => slide_line(deck, spot),
        _ => vec![],
    });
    all
}

fn slide_line(deck: &Deck, spot: Spot) -> Vec<Toggle> {
    let (
        Some(own),
        Spot::Slide {
            slide,
            text,
            paragraph,
        },
    ) = (deck_line(deck, spot), spot)
    else {
        return vec![];
    };
    let change = |align, list, no_list| {
        Edits::Deck(vec![SlideEdit::FormatParagraph {
            slide,
            text,
            paragraph,
            seen: own.text.clone(),
            align,
            level: None,
            list,
            no_list,
        }])
    };
    let mut all = vec![];
    for (key, words, kind) in LISTS {
        let on = own.list == Some(kind);
        all.push(toggle(
            key,
            words,
            on,
            change(None, (!on).then_some(kind), on),
        ));
    }
    // The layout says on which side it is if the paragraph doesn't.
    for (key, words, side) in SIDES {
        if own.align != Some(side) {
            all.push(toggle(key, words, false, change(Some(side), None, false)));
        }
    }
    all
}

/// The same for some cells of a workbook, counted from zero. The one at `at` says how it is now.
/// A CSV file has no formats.
pub fn at_cells(
    content: &Content,
    table: &Table,
    (row, column): (usize, usize),
    area: &Area,
) -> Vec<Toggle> {
    if !matches!(content, Content::Workbook(_)) {
        return vec![];
    }
    let own = table.get(row, column);
    let own = own.as_deref();
    let marks = own.map(|cell| cell.marks).unwrap_or_default();
    let now = own.and_then(|cell| cell.format.as_ref()?.align);
    let change = |format| {
        let range = area.name();
        let sheet = table.name.clone();
        let edit = SheetEdit::FormatCells {
            sheet,
            range,
            format,
        };
        Edits::Workbook(vec![edit])
    };
    let marked = each(marks).map(|(key, words, on, format)| {
        let format = CellFormat {
            bold: format.bold,
            italic: format.italic,
            underline: format.underline,
            strike: format.strike,
            ..CellFormat::default()
        };
        toggle(key, words, on, change(format))
    });
    let sides = [Horizontal::Left, Horizontal::Center, Horizontal::Right];
    let sides = SIDES.into_iter().zip(sides).map(|((key, words, _), side)| {
        let format = CellFormat {
            align: Some(side),
            ..CellFormat::default()
        };
        toggle(key, words, now == Some(side), change(format))
    });
    marked.into_iter().chain(sides).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Block, Paragraph};

    fn run(start: usize, end: usize, bold: Option<bool>) -> Run {
        Run {
            start,
            end,
            format: TextFormat {
                bold,
                ..TextFormat::default()
            },
        }
    }

    fn style(id: &str, on: Option<&str>, heading: Option<u8>, bold: Option<bool>) -> Style {
        Style {
            id: id.into(),
            name: id.into(),
            kind: "paragraph".into(),
            based_on: on.map(str::to_owned),
            heading,
            format: TextFormat {
                bold,
                ..TextFormat::default()
            },
        }
    }

    #[test]
    fn a_line_is_bold_only_if_all_of_it_is() {
        let plain = TextFormat::default();
        let is = |runs: &[Run], given| marks(runs, given, &(0..4)).bold;
        assert!(is(&[run(0, 2, Some(true)), run(2, 4, Some(true))], &plain));
        assert!(!is(&[run(0, 2, Some(true)), run(2, 4, None)], &plain));
        assert!(!is(&[], &plain));
        // The style says it of the parts that say nothing.
        let styles = [
            style("Title", Some("Base"), None, None),
            style("Base", Some("Title"), None, Some(true)),
        ];
        let bold = given(&styles, Some(&"Title".to_owned()));
        assert!(is(&[run(0, 2, None)], &bold));
        assert!(!is(&[run(0, 2, Some(false))], &bold));
    }

    fn word(own: Paragraph) -> Content {
        Content::Word(Word {
            styles: vec![
                style("H1", None, Some(1), Some(true)),
                style("Plain", None, None, None),
            ],
            blocks: vec![Block::Paragraph(own)],
        })
    }

    fn of(content: &Content, key: &str) -> Toggle {
        let all = at_line(content, Spot::Paragraph(0), None);
        let found = all.into_iter().find(|toggle| toggle.offer.key == key);
        found.unwrap_or_else(|| panic!("no {key}"))
    }

    #[test]
    fn what_is_on_can_be_taken_away_again() {
        let mut own = Paragraph {
            index: 0,
            text: "Öl".into(),
            locked: vec![],
            runs: vec![run(0, 2, None)],
            links: vec![],
            style: Some("H1".into()),
            align: None,
            list: Some(ListItem {
                kind: ListKind::Bullet,
                level: 2,
            }),
        };
        let content = word(own.clone());
        // A heading is bold by its style, so the button makes it thin.
        let bold = of(&content, "bold");
        assert!(bold.on);
        let Edits::Word(edits) = bold.offer.edits else {
            unreachable!()
        };
        let WordEdit::FormatText { end, format, .. } = &edits[0] else {
            unreachable!()
        };
        assert_eq!((*end, format.bold), (2, Some(false)));
        let heading = of(&content, "heading.1");
        let wanted = WordEdit::FormatParagraph {
            paragraph: 0,
            seen: "Öl".into(),
            style: Some(String::new()),
            align: None,
            list: None,
            no_list: false,
        };
        assert!(heading.on && heading.offer.edits == Edits::Word(vec![wanted]));
        let all = at_line(&content, Spot::Paragraph(0), None);
        // The document has no second level, and the server would refuse one.
        assert!(all.iter().all(|one| one.offer.key != "heading.2"));
        // Another kind of list keeps how far in it is.
        let Edits::Word(edits) = of(&content, "list.number").offer.edits else {
            unreachable!()
        };
        let WordEdit::FormatParagraph { list, no_list, .. } = &edits[0] else {
            unreachable!()
        };
        assert_eq!((list.unwrap().level, *no_list), (2, false));
        // Nothing in an empty line can be bold.
        (own.text, own.runs) = (String::new(), vec![]);
        let all = at_line(&word(own), Spot::Paragraph(0), None);
        assert!(all.iter().all(|one| one.offer.key != "bold"));
    }

    #[test]
    fn a_part_of_a_line_gets_its_own_look() {
        let mut red = run(2, 6, Some(true));
        (red.format.color, red.format.size) = (Some("D93025".into()), Some(28));
        let own = Paragraph {
            index: 0,
            text: "Öl für alle".into(),
            locked: vec![],
            runs: vec![run(0, 2, Some(true)), red, run(6, 11, None)],
            links: vec![],
            style: None,
            align: None,
            list: None,
        };
        let content = word(own);
        let spot = Spot::Paragraph(0);
        let bold = |part: Option<Range<usize>>| {
            let all = at_line(&content, spot, part.as_ref());
            let found = all.into_iter().find(|toggle| toggle.offer.key == "bold");
            let Toggle { offer, on } = found.unwrap();
            let Edits::Word(edits) = offer.edits else {
                unreachable!()
            };
            let WordEdit::FormatText { start, end, .. } = edits[0] else {
                unreachable!()
            };
            (on, start, end)
        };
        assert_eq!(bold(Some(0..5)), (true, 0, 5));
        assert_eq!(bold(Some(3..7)), (false, 3, 7));
        // Without a selection, or with one that is only a caret, it is the whole line.
        assert_eq!(
            (bold(None), bold(Some(3..3))),
            ((false, 0, 11), (false, 0, 11))
        );
        // One that is longer than the line ends with it.
        assert_eq!(bold(Some(7..99)), (false, 7, 11));
        let on = |looks: Vec<Look>| {
            let mut on = looks.into_iter().filter(|look| look.on);
            on.next().map(|look| look.key)
        };
        let ink = |part: Range<usize>| on(inks(&content, spot, Some(&part)));
        assert_eq!(ink(2..6).as_deref(), Some("ink.red"));
        assert_eq!(ink(1..6), None);
        let size = on(sizes(&content, spot, Some(&(3..5))));
        assert_eq!(size.as_deref(), Some("size.14"));
    }

    #[test]
    fn letters_lead_to_a_page_or_to_a_person() {
        let own = Paragraph {
            index: 0,
            text: "one two three".into(),
            locked: vec![],
            runs: vec![run(0, 13, None)],
            links: vec![Link {
                start: 4,
                end: 7,
                target: "https://example.org".into(),
            }],
            style: None,
            align: None,
            list: None,
        };
        let content = word(own);
        let spot = Spot::Paragraph(0);
        let to = |part: Range<usize>, typed: &str| {
            let edits = lead(&content, spot, Some(&part), typed)?;
            let Some(Edits::Word(steps)) = edits else {
                return Ok(None);
            };
            let WordEdit::Link { target, .. } = &steps[0] else {
                unreachable!()
            };
            Ok::<_, &str>(Some(target.clone()))
        };
        assert_eq!(
            to(0..3, " example.org/a "),
            Ok(Some("https://example.org/a".into()))
        );
        assert_eq!(
            to(0..3, "mira@example.org"),
            Ok(Some("mailto:mira@example.org".into()))
        );
        assert_eq!(
            to(5..6, "http://example.org"),
            Ok(Some("http://example.org".into()))
        );
        // It leads there already, or nowhere.
        assert_eq!(to(5..6, "example.org"), Ok(None));
        assert_eq!(to(0..3, ""), Ok(None));
        assert_eq!(to(0..13, ""), Ok(Some(String::new())));
        assert!(to(0..5, "example.org").is_err());
        assert!(to(0..3, "javascript://alert").is_err());
        assert!(to(0..3, "not an address").is_err());
        let there = |part: Range<usize>| leads(&content, spot, Some(&part)).unwrap();
        assert_eq!(there(6..9), ["https://example.org"]);
        assert!(there(8..9).is_empty());
    }
}
