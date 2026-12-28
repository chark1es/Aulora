//! How a line or a cell looks, and changing that: bold and the like, headings, lists and which
//! side a text is on. It is for the whole line or the whole cell.

use aulora_api::documents::{
    Align, CellFormat, Content, Edits, Horizontal, ListItem, ListKind, Run, SheetEdit, SlideEdit,
    Style, TextFormat, Word, WordEdit,
};

use crate::{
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

fn marks(runs: &[Run], given: &TextFormat) -> Marks {
    let all = |own: fn(&TextFormat) -> Option<bool>| {
        let mut shown = runs.iter().filter(|run| run.end > run.start).peekable();
        let given = own(given).unwrap_or(false);
        if shown.peek().is_none() {
            return given;
        }
        shown.all(|run| own(&run.format).unwrap_or(given))
    };
    Marks {
        bold: all(|it| it.bold),
        italic: all(|it| it.italic),
        underline: all(|it| it.underline),
        strike: all(|it| it.strike),
    }
}

/// What a style says, with the styles that it stands on.
fn given(styles: &[Style], id: Option<&String>) -> TextFormat {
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
        next = own.based_on.as_ref();
    }
    all
}

pub(crate) fn of_paragraph(word: &Word, style: Option<&String>, runs: &[Run]) -> Marks {
    marks(runs, &given(&word.styles, style))
}

pub(crate) fn of_text(runs: &[Run]) -> Marks {
    marks(runs, &TextFormat::default())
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
    // There is nothing in an empty one that could be bold.
    if !own.text.is_empty() {
        let marks = of_paragraph(word, own.style.as_ref(), &own.runs);
        all.extend(each(marks).map(|(key, words, on, format)| {
            let edit = WordEdit::FormatText {
                paragraph,
                seen: seen(),
                start: 0,
                end: own.text.chars().count(),
                format,
                clear: false,
            };
            toggle(key, words, on, Edits::Word(vec![edit]))
        }));
    }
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

/// How a line of a document or of a slide looks, and what can be changed about it.
pub fn at_line(content: &Content, spot: Spot) -> Vec<Toggle> {
    let (deck, (slide, text, paragraph)) = match (content, spot) {
        (Content::Word(word), Spot::Paragraph(paragraph)) => return word_line(word, paragraph),
        (
            Content::Deck(deck),
            Spot::Slide {
                slide,
                text,
                paragraph,
            },
        ) => (deck, (slide, text, paragraph)),
        _ => return vec![],
    };
    let own = deck.slides.get(slide).and_then(|slide| {
        let shape = slide.shapes.iter().find(|shape| shape.text == Some(text))?;
        shape.paragraphs.get(paragraph)
    });
    let Some(own) = own else { return vec![] };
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
    if !own.text.is_empty() {
        all.extend(each(of_text(&own.runs)).map(|(key, words, on, format)| {
            let edit = SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                seen: own.text.clone(),
                start: 0,
                end: own.text.chars().count(),
                format,
                clear: false,
            };
            toggle(key, words, on, Edits::Deck(vec![edit]))
        }));
    }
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
        let is = |runs: &[Run], given| marks(runs, given).bold;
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
        let all = at_line(content, Spot::Paragraph(0));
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
        let all = at_line(&content, Spot::Paragraph(0));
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
        let all = at_line(&word(own), Spot::Paragraph(0));
        assert!(all.iter().all(|one| one.offer.key != "bold"));
    }
}
