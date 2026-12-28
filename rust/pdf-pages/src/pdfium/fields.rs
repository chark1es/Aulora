//! What is written in the fields of a form and in text boxes. PDFium keeps it apart from the
//! text of the page, so it is put in here, where somebody would read it.
use super::{Document, Raw, RawBox};
use crate::{
    MOST_LETTERS,
    wire::{Size, Text},
};
use std::{
    ffi::{c_int, c_ulong, c_ushort, c_void},
    ptr::{NonNull, null_mut},
};

/// `FPDF_ANNOT_FREETEXT` and `FPDF_ANNOT_WIDGET`.
const TEXT_BOX: c_int = 3;
const FIELD: c_int = 20;
/// `FPDF_ANNOT_FLAG_INVISIBLE`, `_HIDDEN` and `_NOVIEW`. PDFium draws no field with one of these.
const UNSEEN: c_int = 1 | 2 | 32;
/// `FPDF_FORMFLAG_TEXT_PASSWORD`.
const PASSWORD: c_int = 1 << 13;
/// `FPDF_FORMFIELD_CHECKBOX` and the ones after it.
const CHECK_BOX: c_int = 2;
const RADIO_BUTTON: c_int = 3;
const COMBO_BOX: c_int = 4;
const LIST_BOX: c_int = 5;
const TEXT_FIELD: c_int = 6;
/// Screen readers have words for both.
const TICKED: &str = "\u{2611}";
const NOT_TICKED: &str = "\u{2610}";

/// More notes, links and fields of one page than this aren't looked at.
const MOST_NOTES: c_int = 20_000;
/// More fields of one page than this aren't given.
const MOST_FIELDS: usize = 2_000;
/// More choices of one field than this aren't looked at.
const MOST_CHOICES: c_int = 2_000;

type Place = [f32; 4];
/// Of a space or line end that was added.
const NOWHERE: Place = [0.0; 4];

pub(super) struct Filled {
    text: String,
    place: Place,
}

impl Document<'_> {
    /// What is filled in on a page, in the order of the file, and whether that is all.
    pub(super) fn filled(&self, page: NonNull<c_void>, size: Size) -> (Vec<Filled>, bool) {
        // SAFETY: the page is open.
        let count = unsafe { (self.api.FPDFPage_GetAnnotCount)(page.as_ptr()) };
        let mut complete = count <= MOST_NOTES;
        let mut found = Vec::new();
        let mut letters = 0;
        for index in 0..count.min(MOST_NOTES) {
            // SAFETY: the page is open, and PDFium refuses a number that is no note.
            let note = unsafe { (self.api.FPDFPage_GetAnnot)(page.as_ptr(), index) };
            let Some(note) = NonNull::new(note) else {
                continue;
            };
            let text = self.written(note.as_ptr()).unwrap_or_default();
            let mut area = RawBox::default();
            // SAFETY: the note is open until here, `area` is a place for the answer, and
            // nothing uses the note afterwards.
            let known = unsafe {
                let known = (self.api.FPDFAnnot_GetRect)(note.as_ptr(), &mut area);
                (self.api.FPDFPage_CloseAnnot)(note.as_ptr());
                known
            };
            let place = match known {
                0 => NOWHERE,
                _ => self.shown(page, &area, size),
            };
            if text.is_empty() || !on_page(place, size) {
                continue;
            }
            if found.len() == MOST_FIELDS || letters > MOST_LETTERS {
                complete = false;
                break;
            }
            letters += text.chars().count();
            found.push(Filled { text, place });
        }
        (found, complete)
    }

    /// Nothing for what isn't a field or a text box, or isn't shown.
    fn written(&self, note: Raw) -> Option<String> {
        let api = self.api;
        // SAFETY: the note is open.
        let (kind, flags) = unsafe {
            (
                (api.FPDFAnnot_GetSubtype)(note),
                (api.FPDFAnnot_GetFlags)(note),
            )
        };
        if flags & UNSEEN != 0 {
            return None;
        }
        if kind == TEXT_BOX {
            let key = c"Contents".as_ptr();
            // SAFETY: the note is open, and `string` gives a place and its size.
            return Some(string(|to, size| unsafe {
                (api.FPDFAnnot_GetStringValue)(note, key, to, size)
            }));
        }
        let form = self.form.filter(|_| kind == FIELD)?.as_ptr();
        // SAFETY: the form and the note are open.
        let kind = unsafe { (api.FPDFAnnot_GetFormFieldType)(form, note) };
        match kind {
            CHECK_BOX | RADIO_BUTTON => {
                // SAFETY: as above.
                let ticked = unsafe { (api.FPDFAnnot_IsChecked)(form, note) } != 0;
                let sign = if ticked { TICKED } else { NOT_TICKED };
                Some(sign.to_owned())
            }
            COMBO_BOX | LIST_BOX => {
                let chosen = self.chosen(form, note);
                if chosen.is_empty() {
                    // In some, people can also write something that isn't in the list.
                    return Some(self.value(form, note));
                }
                Some(chosen)
            }
            TEXT_FIELD => {
                // SAFETY: as above.
                let flags = unsafe { (api.FPDFAnnot_GetFormFieldFlags)(form, note) };
                (flags & PASSWORD == 0).then(|| self.value(form, note))
            }
            _ => None,
        }
    }

    fn value(&self, form: Raw, note: Raw) -> String {
        // SAFETY: both are open, and `string` gives a place and its size.
        string(|to, size| unsafe { (self.api.FPDFAnnot_GetFormFieldValue)(form, note, to, size) })
    }

    /// The choices as they are shown. The value can be another one, such as `DE` for Germany.
    fn chosen(&self, form: Raw, note: Raw) -> String {
        // SAFETY: both are open.
        let count = unsafe { (self.api.FPDFAnnot_GetOptionCount)(form, note) };
        let chosen: Vec<String> = (0..count.min(MOST_CHOICES))
            // SAFETY: as above, and there is a choice with this number.
            .filter(|index| unsafe {
                (self.api.FPDFAnnot_IsOptionSelected)(form, note, *index) != 0
            })
            .map(|index| {
                // SAFETY: as above, and `string` gives a place and its size.
                string(|to, size| unsafe {
                    (self.api.FPDFAnnot_GetOptionLabel)(form, note, index, to, size)
                })
            })
            .filter(|label| !label.is_empty())
            .collect();
        chosen.join("\n")
    }
}

/// PDFium says how many bytes a text has if it gets no place for it, and writes it if it does.
/// It ends with a zero.
fn string(ask: impl Fn(*mut c_ushort, c_ulong) -> c_ulong) -> String {
    let size = ask(null_mut(), 0);
    let mut units = vec![0; usize::try_from(size).unwrap_or(0).div_ceil(2)];
    if units.len() < 2 || ask(units.as_mut_ptr(), size) != size {
        return String::new();
    }
    units.pop();
    clean(&units)
}

fn clean(units: &[u16]) -> String {
    let letters = char::decode_utf16(units.iter().copied());
    let text: String = letters
        .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text: String = text
        .replace('\t', " ")
        .chars()
        .filter(|letter| *letter == '\n' || !letter.is_control())
        // One more, so that it is seen that there are too many.
        .take(MOST_LETTERS + 1)
        .collect();
    text.trim().to_owned()
}

fn on_page([left, top, right, bottom]: Place, size: Size) -> bool {
    left < right
        && top < bottom
        && right > 0.0
        && bottom > 0.0
        && left < size.width
        && top < size.height
}

/// Puts what is filled in between the letters of the page.
pub(super) fn insert(page: Text, filled: Vec<Filled>) -> Text {
    if filled.is_empty() {
        return page;
    }
    let letters: Vec<(char, Place)> = page.text.chars().zip(page.boxes).collect();
    let mut filled: Vec<(usize, Filled)> = filled
        .into_iter()
        .map(|field| (point(&letters, field.place), field))
        .collect();
    // Those at the same point stay in the order of the file, in which one goes through them.
    filled.sort_by_key(|(at, _)| *at);
    let mut filled = filled.into_iter().peekable();
    let mut all: Vec<(char, Place)> = Vec::with_capacity(letters.len());
    for at in 0..=letters.len() {
        let next = letters.get(at).copied();
        while let Some((_, field)) = filled.next_if(|(point, _)| *point == at) {
            if all
                .last()
                .is_some_and(|(letter, _)| !letter.is_whitespace())
            {
                all.push((' ', NOWHERE));
            }
            spread(&field, &mut all);
            if next.is_some_and(|(letter, _)| !letter.is_whitespace()) {
                all.push((' ', NOWHERE));
            }
        }
        all.extend(next);
    }
    let complete = page.complete && all.len() <= MOST_LETTERS;
    all.truncate(MOST_LETTERS);
    let (text, boxes) = all.into_iter().unzip();
    Text {
        text,
        boxes,
        complete,
        missing: page.missing,
    }
}

/// In front of which letter a field is read: after what is left of it on its line, or before
/// what is right of it, or after what is above it. Otherwise at the end. Never inside of a word.
fn point(letters: &[(char, Place)], [left, top, right, bottom]: Place) -> usize {
    let (across, down) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let mut before: Option<(f32, usize)> = None;
    let mut after: Option<(f32, usize)> = None;
    let mut above: Option<(f32, usize)> = None;
    for (index, (letter, place)) in letters.iter().enumerate() {
        if *place == NOWHERE || letter.is_whitespace() {
            continue;
        }
        let [from, high, to, low] = *place;
        let middle = (high + low) / 2.0;
        if (top..=bottom).contains(&middle) || (high..=low).contains(&down) {
            if (from + to) / 2.0 < across {
                if before.is_none_or(|(best, _)| to >= best) {
                    before = Some((to, index));
                }
            } else if after.is_none_or(|(best, _)| from < best) {
                after = Some((from, index));
            }
        } else if middle < top
            && from < right
            && to > left
            && above.is_none_or(|(best, _)| low >= best)
        {
            above = Some((low, index));
        }
    }
    before
        .map(|(_, index)| end(letters, index, false))
        .or(after.map(|(_, index)| index))
        // A field is often narrower than the words above it.
        .or(above.map(|(_, index)| end(letters, index, true)))
        .unwrap_or(letters.len())
}

/// Behind the word that this letter is in, or behind all words that follow on its line without
/// a gap as wide as the line is high.
fn end(letters: &[(char, Place)], index: usize, words: bool) -> usize {
    let mut last = index;
    for (at, (letter, place)) in letters.iter().enumerate().skip(index + 1) {
        let [from, high, to, low] = letters[last].1;
        if letter.is_whitespace() || *place == NOWHERE {
            if words && !matches!(letter, '\r' | '\n') {
                continue;
            }
            break;
        }
        let middle = (place[1] + place[3]) / 2.0;
        // Hebrew and Arabic go on to the left.
        let gap = (place[0] - to).max(from - place[2]);
        if !(high..=low).contains(&middle) || gap >= low - high {
            break;
        }
        last = at;
    }
    last + 1
}

/// PDFium doesn't say where the letters of a field are. Each line gets the same part of the
/// height, and each letter of it the same part of the width.
fn spread(field: &Filled, to: &mut Vec<(char, Place)>) {
    let [left, top, right, bottom] = field.place;
    let height = (bottom - top) / field.text.split('\n').count() as f32;
    for (row, line) in field.text.split('\n').enumerate() {
        if row > 0 {
            to.push(('\n', NOWHERE));
        }
        let width = (right - left) / line.chars().count().max(1) as f32;
        let (high, row) = (top + height * row as f32, height);
        for (column, letter) in line.chars().enumerate() {
            let from = left + width * column as f32;
            to.push((letter, [from, high, from + width, high + row]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters 10 wide and 10 high from this corner on.
    fn line(text: &str, x: f32, y: f32) -> Vec<(char, Place)> {
        let place = |column: usize| {
            let from = x + 10.0 * column as f32;
            [from, y, from + 10.0, y + 10.0]
        };
        let letters = text.chars().enumerate();
        letters
            .map(|(column, letter)| (letter, place(column)))
            .collect()
    }

    fn page(lines: &[Vec<(char, Place)>]) -> Text {
        let mut all = Vec::new();
        for line in lines {
            if !all.is_empty() {
                all.push(('\n', NOWHERE));
            }
            all.extend_from_slice(line);
        }
        let (text, boxes) = all.into_iter().unzip();
        Text {
            text,
            boxes,
            complete: true,
            missing: false,
        }
    }

    fn field(text: &str, place: Place) -> Filled {
        Filled {
            text: text.into(),
            place,
        }
    }

    #[test]
    fn a_field_is_read_where_it_stands() {
        // On the first line two names with a field each, then a box before its words, then
        // words above their field, and at last a field without any.
        let page = page(&[
            [line("Name", 0.0, 0.0), line("Date", 100.0, 0.0)].concat(),
            line("Agreed", 20.0, 20.0),
            line("Remarks", 0.0, 40.0),
        ]);
        let found = insert(
            page,
            vec![
                field("1 May", [145.0, 0.0, 200.0, 12.0]),
                field("Mira", [45.0, -2.0, 95.0, 12.0]),
                field(TICKED, [5.0, 20.0, 15.0, 30.0]),
                field("two\nlines", [0.0, 52.0, 100.0, 72.0]),
                field("alone", [500.0, 80.0, 550.0, 90.0]),
            ],
        );
        assert_eq!(
            found.text,
            "Name Mira Date 1 May\n\u{2611} Agreed\nRemarks two\nlines alone"
        );
        assert_eq!(found.boxes.len(), found.text.chars().count());
        assert!(found.complete);
        // Together the letters of a field cover it.
        let at = found.text.find("Mira").unwrap();
        assert_eq!(found.boxes[at - 1], NOWHERE);
        assert_eq!(found.boxes[at], [45.0, -2.0, 57.5, 12.0]);
        assert_eq!(found.boxes[at + 3], [82.5, -2.0, 95.0, 12.0]);
        let place = |letter: char| {
            let at = found.text.chars().position(|it| it == letter);
            found.boxes[at.unwrap()]
        };
        assert_eq!(place('w'), [100.0 / 3.0, 52.0, 200.0 / 3.0, 62.0]);
        assert_eq!(place('l'), [0.0, 62.0, 20.0, 72.0]);
    }

    #[test]
    fn fields_under_the_same_words_keep_their_order() {
        let found = insert(
            page(&[line("Address", 0.0, 0.0)]),
            vec![
                field("Hill 3", [0.0, 20.0, 50.0, 30.0]),
                field("Lake", [0.0, 35.0, 50.0, 45.0]),
            ],
        );
        assert_eq!(found.text, "Address Hill 3 Lake");
        // A page can also have nothing else.
        let found = insert(page(&[]), vec![field("Hill", [0.0, 0.0, 9.0, 9.0])]);
        assert_eq!(found.text, "Hill");
    }

    /// Every letter of the page is still there, in its order and with its own place.
    fn keeps(before: &Text, after: &Text) -> bool {
        assert_eq!(after.boxes.len(), after.text.chars().count());
        let mut all = after.text.chars().zip(&after.boxes);
        let mut old = before.text.chars().zip(&before.boxes);
        old.all(|letter| all.any(|other| other == letter))
    }

    #[test]
    fn a_field_never_stands_inside_of_a_word() {
        let page = page(&[
            [line("First name", 0.0, 0.0), line("Birthday", 200.0, 0.0)].concat(),
            line("Signature", 0.0, 50.0),
        ]);
        let filled = vec![
            // Under the first letters of its words, and under the middle of one.
            field("Mira", [0.0, 15.0, 30.0, 25.0]),
            field("May", [220.0, 15.0, 240.0, 25.0]),
            // On the word itself.
            field("M", [40.0, 48.0, 50.0, 62.0]),
        ];
        let found = insert(page.clone(), filled);
        assert_eq!(found.text, "First name Mira Birthday May\nSignature M");
        assert!(keeps(&page, &found));
    }

    #[test]
    fn letters_of_any_length_keep_their_places() {
        // One, two, three and four bytes, and the last ones have two units in UTF-16.
        let page = page(&[
            [
                line("Gr\u{f6}\u{df}e", 0.0, 0.0),
                line("\u{4f4f}\u{6240}", 100.0, 0.0),
            ]
            .concat(),
            line("\u{1f600}\u{1d49c}x", 0.0, 50.0),
        ]);
        let filled = vec![
            field("\u{fc}\u{1f600}", [55.0, 0.0, 95.0, 10.0]),
            field("\u{5c71}", [125.0, 0.0, 165.0, 10.0]),
            field("\u{e9}1", [0.0, 65.0, 10.0, 75.0]),
            field("end", [0.0, 80.0, 10.0, 90.0]),
        ];
        let found = insert(page.clone(), filled);
        let should = "Gr\u{f6}\u{df}e \u{fc}\u{1f600} \u{4f4f}\u{6240} \u{5c71}\n\u{1f600}\u{1d49c}x \u{e9}1 end";
        assert_eq!(found.text, should);
        assert!(keeps(&page, &found));
        // A search counts in letters, and finds the field and not what is beside it.
        let at = found.text.chars().position(|letter| letter == '\u{5c71}');
        assert_eq!(found.boxes[at.unwrap()], [125.0, 0.0, 165.0, 10.0]);
        let at = found.text.chars().position(|letter| letter == '1');
        assert_eq!(found.boxes[at.unwrap()], [5.0, 65.0, 10.0, 75.0]);
    }

    #[test]
    fn there_are_never_more_letters_than_agreed() {
        let long = "a".repeat(MOST_LETTERS);
        let found = insert(
            page(&[line("Name", 0.0, 0.0)]),
            vec![field(&long, [50.0, 0.0, 90.0, 10.0])],
        );
        assert_eq!(found.text.chars().count(), MOST_LETTERS);
        assert_eq!(found.boxes.len(), MOST_LETTERS);
        assert!(!found.complete);
    }

    #[test]
    fn a_value_is_only_text() {
        let units: Vec<u16> = " one\r\ntwo\rthree\tfour\u{7}\0 \u{1f600}"
            .encode_utf16()
            .collect();
        assert_eq!(clean(&units), "one\ntwo\nthree four \u{1f600}");
        assert_eq!(clean(&[0x61, 0xd800, 0x62]), "a\u{fffd}b");
    }

    #[test]
    fn what_lies_beside_the_page_is_left_out() {
        let size = Size {
            width: 100.0,
            height: 100.0,
        };
        assert!(on_page([-5.0, 10.0, 5.0, 20.0], size));
        for place in [
            NOWHERE,
            [-20.0, 10.0, -10.0, 20.0],
            [10.0, 101.0, 20.0, 110.0],
            [10.0, 10.0, 10.0, 20.0],
        ] {
            assert!(!on_page(place, size), "{place:?}");
        }
    }
}
