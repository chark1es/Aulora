//! Word: where new text goes, and every reason an edit is refused.

mod common;
mod fixtures;

use aulora_documents::{Edit, Format};
use common::*;
use fixtures::{memo, part, unzip, zip};

const DOCUMENT: &str = "word/document.xml";

/// A document whose body is one paragraph of these runs.
fn one(inner: &str) -> Vec<u8> {
    memo::with(&memo::paragraph(inner), "")
}

/// The reason a change of `start..end` to `new` in that paragraph is refused.
fn refused(bytes: &[u8], start: usize, end: usize, new: &str) -> &'static str {
    let seen = paragraphs(bytes)[0].text.clone();
    let change = change(&seen, start, end, new);
    let edit = Edit::Word {
        paragraph: 0,
        change,
    };
    apply(Format::Docx, bytes, &[edit]).unwrap_err().0
}

fn edited(bytes: &[u8], start: usize, end: usize, new: &str) -> String {
    let seen = paragraphs(bytes)[0].text.clone();
    let change = change(&seen, start, end, new);
    let edit = Edit::Word {
        paragraph: 0,
        change,
    };
    let done = apply(Format::Docx, bytes, &[edit]).unwrap();
    part(&done.bytes, DOCUMENT)
}

fn runs(list: &[&str]) -> String {
    list.iter().map(|t| memo::run(t)).collect()
}

#[test]
fn new_text_takes_the_run_where_the_range_starts() {
    let before = one(&runs(&["alpha ", "beta ", "gamma"]));
    let after = edited(&before, 3, 13, "X");
    let expected = part(&before, DOCUMENT)
        .replace(">alpha <", ">alpX<")
        .replace(">beta <", "><")
        .replace(">gamma<", ">mma<");
    assert_eq!(after, expected);
    // Typing at a boundary continues the run before it.
    let after = edited(&before, 6, 6, "new ");
    assert_eq!(
        after,
        part(&before, DOCUMENT).replace(">alpha <", ">alpha new <")
    );
    let after = edited(&before, 0, 0, "> ");
    assert_eq!(
        after,
        part(&before, DOCUMENT).replace(">alpha <", ">&gt; alpha <")
    );
}

#[test]
fn blanks_are_kept_by_saying_so() {
    let bare = one("<w:r><w:t>plain</w:t></w:r><w:r><w:t/></w:r>");
    let after = edited(&bare, 5, 5, " end ");
    assert!(
        after.contains("<w:t xml:space=\"preserve\">plain end </w:t>"),
        "{after}"
    );
    let given = one("<w:r><w:t xml:space=\"default\">plain </w:t></w:r>");
    assert_eq!(paragraphs(&given)[0].text, "plain");
    let after = edited(&given, 0, 5, " x");
    assert!(
        after.contains("<w:t xml:space=\"preserve\"> x</w:t>"),
        "{after}"
    );
    let empty = one("<w:r><w:t/></w:r>");
    let after = edited(&empty, 0, 0, "a & b");
    assert!(after.contains("<w:t>a &amp; b</w:t>"), "{after}");
}

#[test]
fn prefixes_the_declaration_and_a_byte_order_mark_are_left_alone() {
    let strict = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let document = format!(
        "\u{feff}<?xml version='1.0' encoding='utf-8'?>\n<doc:document xmlns:doc='{strict}'>\n \
         <doc:body> <doc:p> <doc:r><doc:t>A&#x20;day</doc:t></doc:r> </doc:p> </doc:body>\n</doc:document>\n"
    );
    let before = replace_part(&memo::memo(), DOCUMENT, &document);
    assert_eq!(paragraphs(&before)[0].text, "A day");
    let after = edited(&before, 2, 5, "week");
    assert_eq!(after, document.replace("A&#x20;day", "A week"));
}

fn replace_part(bytes: &[u8], name: &str, content: &str) -> Vec<u8> {
    let mut parts = unzip(bytes);
    parts.iter_mut().find(|p| p.0 == name).unwrap().1 = content.as_bytes().to_vec();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

fn field(kind: &str) -> String {
    format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>")
}

/// A page field showing 12, then a `z`.
fn page_field() -> String {
    format!(
        "{}<w:r><w:instrText>PAGE</w:instrText></w:r>{}{}{}{}",
        field("begin"),
        field("separate"),
        memo::run("12"),
        field("end"),
        memo::run("z")
    )
}

/// The reason replacing all of a paragraph of `a`, `middle` and `c` fails.
fn judge(middle: &str, why: &str) {
    let inner = format!("{}{middle}{}", memo::run("a"), memo::run("c"));
    let bytes = one(&inner);
    let length = paragraphs(&bytes)[0].text.chars().count();
    assert_eq!(refused(&bytes, 0, length, "new"), why, "{middle}");
}

#[test]
fn a_range_may_not_cross_a_field_or_a_tracked_change() {
    let tracked = |name: &str, inner: &str| format!("<w:{name} w:id=\"1\">{inner}</w:{name}>");
    let changed = "the range crosses a tracked change";
    judge(&page_field(), "the range crosses a field");
    let simple = "<w:fldSimple w:instr=\"PAGE\"><w:r><w:t>3</w:t></w:r></w:fldSimple>";
    judge(simple, "the range crosses a field");
    judge(&tracked("ins", &memo::run("new")), changed);
    let deleted = "<w:r><w:delText>old</w:delText></w:r>";
    judge(&tracked("del", deleted), changed);
    let formatted =
        "<w:r><w:rPr><w:rPrChange w:id=\"2\"><w:rPr/></w:rPrChange></w:rPr><w:t>b</w:t></w:r>";
    judge(formatted, changed);
}

#[test]
fn a_range_may_not_cross_anything_but_run_text() {
    let other = "the range crosses something that isn't plain text";
    let note = "the range crosses a footnote or endnote reference";
    for (inner, why) in [
        ("<w:drawing/>", "the range crosses a drawing"),
        ("<w:pict/>", "the range crosses a drawing"),
        ("<w:footnoteReference w:id=\"1\"/>", note),
        (
            "<w:commentReference w:id=\"0\"/>",
            "the range crosses a comment reference",
        ),
        ("<w:tab/>", "the range crosses a tab"),
        ("<w:br/>", "the range crosses a line or page break"),
        ("<w:noBreakHyphen/>", "the range crosses a special hyphen"),
        ("<w:sym w:char=\"F0E0\"/>", other),
    ] {
        judge(&format!("<w:r>{inner}</w:r>"), why);
    }
    judge("<m:oMath xmlns:m=\"urn:math\"/>", other);
}

#[test]
fn a_content_control_can_forbid_an_edit() {
    for (properties, why) in [
        (
            "<w:dataBinding w:xpath=\"/x\"/>",
            "the text is bound to data stored elsewhere",
        ),
        (
            "<w:lock w:val=\"sdtContentLocked\"/>",
            "the content control is locked",
        ),
        (
            "<w:showingPlcHdr/>",
            "the text is a content control's placeholder",
        ),
    ] {
        let control = format!(
            "<w:sdt><w:sdtPr>{properties}</w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>",
            memo::run("b")
        );
        judge(&control, why);
    }
}

#[test]
fn a_field_result_is_not_typed_into_but_what_follows_is() {
    let bytes = one(&page_field());
    assert_eq!(paragraphs(&bytes)[0].text, "\u{fffc}\u{fffc}12\u{fffc}z");
    assert_eq!(refused(&bytes, 3, 3, "x"), "the range crosses a field");
    assert!(edited(&bytes, 6, 6, "!").contains(">z!<"));
}

#[test]
fn a_field_that_spans_paragraphs_locks_the_ones_between() {
    let body = [
        memo::paragraph(&format!("{}{}", field("begin"), field("separate"))),
        memo::paragraph(&memo::run("entry")),
        memo::paragraph(&field("end")),
    ]
    .concat();
    let bytes = memo::with(&body, "");
    assert_eq!(
        paragraphs(&bytes)[1].locked[0].reason,
        "the range crosses a field"
    );
}

#[test]
fn settings_that_forbid_an_untracked_edit_are_refused() {
    let body = memo::paragraph(&memo::run("text"));
    for (settings, why) in [
        (
            "<w:trackRevisions/>",
            Some("tracked changes are switched on"),
        ),
        (
            "<w:trackRevisions w:val=\"true\"/>",
            Some("tracked changes are switched on"),
        ),
        ("<w:trackRevisions w:val=\"0\"/>", None),
        (
            "<w:documentProtection w:edit=\"readOnly\" w:enforcement=\"1\"/>",
            Some("the document is protected"),
        ),
        (
            "<w:documentProtection w:edit=\"readOnly\" w:enforcement=\"0\"/>",
            None,
        ),
        (
            "<w:writeProtection w:hash=\"c3ludGhldGlj\"/>",
            Some("the document is protected"),
        ),
        ("<w:writeProtection w:recommended=\"1\"/>", None),
    ] {
        let bytes = memo::with(&body, settings);
        let edit = word(&bytes, 0, "text", "test");
        let got = apply(Format::Docx, &bytes, &[edit]).err().map(|r| r.0);
        assert_eq!(got, why, "{settings}");
        // Saying what is already there changes nothing and is no breach.
        let same = word(&bytes, 0, "text", "text");
        assert_eq!(apply(Format::Docx, &bytes, &[same]).unwrap().bytes, bytes);
    }
}

#[test]
fn guards_addresses_and_new_text_are_checked() {
    let bytes = one(&memo::run("text"));
    let stale = Edit::Word {
        paragraph: 0,
        change: change("texts", 0, 1, "n"),
    };
    let why = apply(Format::Docx, &bytes, &[stale]).unwrap_err().0;
    assert_eq!(why, "the paragraph changed since it was read");
    assert_eq!(
        refused(&bytes, 3, 9, "x"),
        "the range isn't in the paragraph"
    );
    assert_eq!(
        refused(&bytes, 3, 2, "x"),
        "the range isn't in the paragraph"
    );
    let broken = "new text can't hold a line break or a tab";
    for new in ["a\nb", "a\tb", "a\rb"] {
        assert_eq!(refused(&bytes, 0, 1, new), broken);
    }
    let unwritable = "the new text holds a character the file can't store";
    for new in ["\u{0}", "\u{b}", "\u{fffe}"] {
        assert_eq!(refused(&bytes, 0, 1, new), unwritable);
    }
    let away = Edit::Word {
        paragraph: 7,
        change: change("", 0, 0, "x"),
    };
    assert_eq!(
        apply(Format::Docx, &bytes, &[away]).unwrap_err().0,
        "no such paragraph"
    );
    // An empty paragraph takes text (`structure::an_empty_paragraph_…`), but one
    // that holds something else has no run for it.
    let tab = one("<w:r><w:tab/></w:r>");
    let away = Edit::Word {
        paragraph: 0,
        change: change("\t", 0, 0, "x"),
    };
    assert_eq!(
        apply(Format::Docx, &tab, &[away]).unwrap_err().0,
        "the range crosses a tab"
    );
}

#[test]
fn several_edits_to_one_paragraph_count_from_the_text_as_it_was() {
    let bytes = one(&runs(&["one two three"]));
    let at = |start, end, new: &str| Edit::Word {
        paragraph: 0,
        change: change("one two three", start, end, new),
    };
    let done = apply(Format::Docx, &bytes, &[at(8, 13, "3"), at(0, 3, "first")]).unwrap();
    assert_eq!(paragraphs(&done.bytes)[0].text, "first two 3");
    for edits in [
        [at(0, 4, "a"), at(3, 5, "b")],
        [at(1, 1, "a"), at(1, 3, "b")],
    ] {
        assert_eq!(
            apply(Format::Docx, &bytes, &edits).unwrap_err().0,
            "two edits overlap"
        );
    }
}

#[test]
fn text_holding_a_comment_is_refused() {
    let bytes = one("<w:r><w:t>a<!-- kept -->b</w:t></w:r>");
    let why = "the text there holds markup that an edit would lose";
    assert_eq!(refused(&bytes, 0, 1, "x"), why);
}

#[test]
fn locked_stretches_move_with_the_text_before_them() {
    let inner = format!(
        "{}<w:r><w:tab/></w:r>{}<w:r><w:br/></w:r>",
        memo::run("ab"),
        memo::run("cd")
    );
    let bytes = one(&inner);
    let seen = paragraphs(&bytes)[0].text.clone();
    let at = |start, end, new: &str| Edit::Word {
        paragraph: 0,
        change: change(&seen, start, end, new),
    };
    let done = apply(Format::Docx, &bytes, &[at(0, 1, "long "), at(3, 5, "")]).unwrap();
    let after = &paragraphs(&done.bytes)[0];
    assert_eq!(after.text, "long b\t\n");
    let locked: Vec<_> = after.locked.iter().map(|l| (l.start, l.end)).collect();
    assert_eq!(locked, [(6, 7), (7, 8)]);
}

/// `x:space` in a namespace of the document's own says nothing about blanks.
#[test]
fn only_the_xml_namespace_keeps_blanks() {
    let bytes = one("<w:r><w:t x:space=\"preserve\">a </w:t></w:r>");
    assert_eq!(paragraphs(&bytes)[0].text, "a");
    let after = edited(&bytes, 0, 1, "b ");
    assert!(
        after.contains("<w:t xml:space=\"preserve\" x:space=\"preserve\">b </w:t>"),
        "{after}"
    );
}

#[test]
fn content_controls_that_hold_more_than_free_text_are_locked() {
    let w14 = "xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\"";
    let control = |properties: &str| {
        let sdt = format!(
            "<w:sdt><w:sdtPr>{properties}</w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>",
            memo::run("b")
        );
        one(&format!("{}{sdt}", memo::run("a")))
    };
    let locked = [
        (format!("<w14:checkbox {w14}/>"), "a checkbox"),
        (format!("<w14:entityPicker {w14}/>"), "an entity picker"),
        ("<w:dropDownList/>".into(), "a drop-down list"),
        ("<w:comboBox/>".into(), "a combo box"),
        ("<w:date/>".into(), "a date picker"),
        ("<w:picture/>".into(), "a picture control"),
        ("<w:citation/>".into(), "a citation"),
        ("<w:bibliography/>".into(), "a bibliography"),
        ("<w:equation/>".into(), "an equation"),
        ("<w:group/>".into(), "a grouped region"),
        ("<w:docPartObj/>".into(), "a building block"),
        ("<w:docPartList/>".into(), "a building block"),
    ];
    for (properties, what) in locked {
        let bytes = control(&properties);
        let reason = paragraphs(&bytes)[0].locked.first().map(|l| l.reason);
        let why = format!("the range crosses {what}");
        assert_eq!(reason, Some(why.as_str()), "{properties}");
        assert_eq!(refused(&bytes, 1, 2, "x"), why);
    }
    for free in ["<w:text/>", "<w:richText/>", ""] {
        assert!(paragraphs(&control(free))[0].locked.is_empty(), "{free}");
    }
}
