//! Structural edits of Word documents: what each changes, what it leaves and
//! what it refuses. Every edit made here has also been read back and compared
//! with the model by the editor itself.

mod common;
mod fixtures;

use aulora_documents::{
    Align, Block, Edit, Format, ListItem, ListKind, ParagraphModel, TableModel, TextFormat,
    WordEdit, WordModel,
};
use common::*;
use fixtures::memo::{self, paragraph, run};
use fixtures::{differing, part};

const MAIN: &str = "word/document.xml";

fn document(body: &str) -> Vec<u8> {
    memo::with(body, "")
}

fn model(bytes: &[u8]) -> WordModel {
    open(Format::Docx, bytes).word().unwrap()
}

fn listed(blocks: &[Block]) -> Vec<ParagraphModel> {
    let mut found = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(p) => found.push(p.clone()),
            Block::Table(t) => {
                let cells = t.rows.iter().flat_map(|r| &r.cells);
                found.extend(cells.flat_map(|c| listed(&c.blocks)));
            }
            Block::Other => {}
        }
    }
    found
}

fn texts(bytes: &[u8]) -> Vec<String> {
    let found = listed(&model(bytes).blocks).into_iter();
    found.map(|p| p.text).collect()
}

fn table(bytes: &[u8]) -> TableModel {
    let found = model(bytes).blocks.into_iter().find_map(|b| match b {
        Block::Table(t) => Some(t),
        _ => None,
    });
    found.expect("a table")
}

fn done(bytes: &[u8], edit: WordEdit) -> Result<Vec<u8>, &'static str> {
    let found = apply(Format::Docx, bytes, &[Edit::WordStructure(edit)]);
    found.map(|d| d.bytes).map_err(|why| why.0)
}

/// The document's XML between its body tags, after an edit.
fn body(bytes: &[u8]) -> String {
    let xml = part(bytes, MAIN);
    let from = xml.find("<w:body>").unwrap() + 8;
    xml[from..xml.find("<w:sectPr/></w:body>").unwrap()].to_owned()
}

fn bold() -> TextFormat {
    TextFormat {
        bold: Some(true),
        ..TextFormat::default()
    }
}

fn format(seen: &str, start: usize, end: usize, format: TextFormat) -> WordEdit {
    WordEdit::FormatText {
        paragraph: 0,
        seen: seen.into(),
        start,
        end,
        format,
        clear: false,
    }
}

fn split(paragraph: usize, seen: &str, at: usize) -> WordEdit {
    WordEdit::SplitParagraph {
        paragraph,
        seen: seen.into(),
        at,
    }
}

fn join(paragraph: usize, seen: &str) -> WordEdit {
    WordEdit::JoinParagraphs {
        paragraph,
        seen: seen.into(),
    }
}

fn remove(paragraph: usize, seen: &str) -> WordEdit {
    WordEdit::RemoveParagraph {
        paragraph,
        seen: seen.into(),
    }
}

#[test]
fn the_memo_reads_as_blocks() {
    let found = model(&memo::memo());
    let Block::Paragraph(title) = &found.blocks[0] else {
        panic!("not a paragraph");
    };
    assert_eq!(title.style.as_deref(), Some("Title"));
    let Block::Paragraph(plan) = &found.blocks[1] else {
        panic!("not a paragraph");
    };
    assert_eq!(plan.index, memo::PLAN);
    let strong: Vec<_> = plan
        .runs
        .iter()
        .filter(|r| r.format.bold == Some(true))
        .collect();
    assert_eq!(strong.len(), 1);
    assert_eq!((strong[0].start, strong[0].end), (13, 23));
    let Block::Table(outer) = &found.blocks[2] else {
        panic!("not a table");
    };
    let Block::Table(inner) = &outer.rows[0].cells[0].blocks[1] else {
        panic!("not a table");
    };
    assert_eq!((outer.index, inner.index), (0, 1));
    let sent = serde_json::to_value(&found).unwrap();
    assert_eq!(sent["blocks"][0]["block"], "paragraph");
}

#[test]
fn text_from_another_file_is_said_to_be_there() {
    let chunk = "<w:altChunk r:id=\"rId4\"/>";
    let (one, two) = (paragraph(&run("one")), paragraph(&run("two")));
    let before = document(&format!("{one}{chunk}{two}"));
    assert!(matches!(
        model(&before).blocks[..],
        [Block::Paragraph(_), Block::Other, Block::Paragraph(_)]
    ));
    let after = done(&before, format("one", 0, 3, bold())).unwrap();
    assert!(body(&after).contains(chunk));
}

#[test]
fn formatting_part_of_a_run_cuts_it() {
    let seen = "one two three";
    let before = document(&paragraph(&format!(
        "<w:r w:rsidR=\"00AB\"><w:rPr><w:rStyle w:val=\"Em\"/><w:lang w:val=\"en\"/></w:rPr>\
         <w:t>{seen}</w:t></w:r>"
    )));
    let format = TextFormat {
        bold: Some(true),
        size: Some(28),
        color: Some("a0b1c2".into()),
        font: Some("Serif & Co".into()),
        ..TextFormat::default()
    };
    let after = done(&before, self::format(seen, 4, 7, format.clone())).unwrap();
    assert_eq!(differing(&before, &after), [MAIN]);
    let same = "<w:rPr><w:rStyle w:val=\"Em\"/><w:lang w:val=\"en\"/></w:rPr>";
    let wanted = format!(
        "<w:p><w:r w:rsidR=\"00AB\">{same}<w:t xml:space=\"preserve\">one </w:t></w:r>\
         <w:r w:rsidR=\"00AB\"><w:rPr><w:rStyle w:val=\"Em\"/><w:rFonts w:ascii=\"Serif &amp; Co\" \
         w:hAnsi=\"Serif &amp; Co\" w:cs=\"Serif &amp; Co\"/><w:b/><w:bCs/><w:color w:val=\"A0B1C2\"/>\
         <w:sz w:val=\"28\"/><w:szCs w:val=\"28\"/><w:lang w:val=\"en\"/></w:rPr>\
         <w:t xml:space=\"preserve\">two</w:t></w:r>\
         <w:r w:rsidR=\"00AB\">{same}<w:t xml:space=\"preserve\"> three</w:t></w:r></w:p>"
    );
    assert_eq!(body(&after), wanted);
    let runs = listed(&model(&after).blocks).remove(0).runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[1].format.color.as_deref(), Some("A0B1C2"));
    // Doing it again changes nothing.
    assert_eq!(
        done(&after, self::format(seen, 4, 7, format)).unwrap(),
        after
    );
}

/// Hebrew and Arabic have a weight, a slant and a size of their own.
#[test]
fn text_from_right_to_left_becomes_bold_too() {
    let seen = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    let own = "<w:b/><w:sz w:val=\"20\"/><w:szCs w:val=\"40\"/><w:rtl/>";
    let before = document(&paragraph(&format!(
        "<w:r><w:rPr>{own}</w:rPr><w:t>{seen}</w:t></w:r>"
    )));
    let look = |bytes: &[u8]| {
        let runs = listed(&model(bytes).blocks).remove(0).runs;
        let format = &runs[0].format;
        (format.bold, format.italic, format.size)
    };
    // The bold there is only for other letters.
    assert_eq!(look(&before), (None, None, Some(40)));
    let set = TextFormat {
        bold: Some(true),
        italic: Some(true),
        ..TextFormat::default()
    };
    let after = done(&before, format(seen, 0, 4, set)).unwrap();
    assert_eq!(look(&after), (Some(true), Some(true), Some(40)));
    let all = "<w:b/><w:bCs/><w:i/><w:iCs/>";
    assert!(body(&after).contains(all), "{}", body(&after));
}

#[test]
fn formatting_runs_across_and_can_be_cleared() {
    let before = document(&paragraph(&format!(
        "{}<w:r><w:rPr><w:b/><w:u w:val=\"single\"/></w:rPr><w:tab/><w:t>two</w:t></w:r>",
        run("one")
    )));
    let seen = "one\ttwo";
    let off = TextFormat {
        bold: Some(false),
        underline: Some(false),
        italic: Some(true),
        ..TextFormat::default()
    };
    let after = done(&before, format(seen, 0, 7, off)).unwrap();
    let runs = listed(&model(&after).blocks).remove(0).runs;
    // Both runs now say the same.
    assert_eq!((runs.len(), runs[0].end), (1, 7));
    assert!(body(&after).contains("<w:u w:val=\"none\"/>"));
    let clear = WordEdit::FormatText {
        paragraph: 0,
        seen: seen.into(),
        start: 0,
        end: 7,
        format: TextFormat::default(),
        clear: true,
    };
    let after = done(&after, clear).unwrap();
    assert!(body(&after).contains("<w:r><w:rPr></w:rPr><w:tab/><w:t>two</w:t></w:r>"));
}

#[test]
fn text_formatting_is_refused_where_it_would_do_harm() {
    let field = "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:t>x</w:t></w:r>\
                 <w:r><w:fldChar w:fldCharType=\"end\"/></w:r>";
    let before = document(&paragraph(field));
    let seen = "\u{fffc}x\u{fffc}";
    let crossed = "the range crosses a field";
    assert_eq!(done(&before, format(seen, 1, 2, bold())), Err(crossed));
    let before = document(&paragraph(&run("text")));
    let bad = |format: TextFormat| done(&before, self::format("text", 0, 1, format)).unwrap_err();
    let color = Some("red".into());
    assert_eq!(
        bad(TextFormat { color, ..bold() }),
        "the colour isn't six hexadecimal digits"
    );
    let size = Some(1);
    assert_eq!(
        bad(TextFormat { size, ..bold() }),
        "the font size isn't valid"
    );
    let font = Some("a\u{1}".into());
    assert_eq!(
        bad(TextFormat { font, ..bold() }),
        "the font's name isn't valid"
    );
    let far = done(&before, format("text", 2, 9, bold()));
    assert_eq!(far, Err("the range isn't in the paragraph"));
    let moved = done(&before, format("other", 0, 1, bold()));
    assert_eq!(moved, Err("the paragraph changed since it was read"));
    let tracked = memo::with(&paragraph(&run("text")), "<w:trackRevisions/>");
    let found = done(&tracked, format("text", 0, 1, bold()));
    assert_eq!(found, Err("tracked changes are switched on"));
    let two = [
        Edit::WordStructure(format("text", 0, 1, bold())),
        word(&before, 0, "text", "next"),
    ];
    let found = apply(Format::Docx, &before, &two).unwrap_err();
    assert_eq!(
        found.0,
        "a change to the structure has to be made by itself"
    );
}

fn link(seen: &str, start: usize, end: usize, target: &str) -> WordEdit {
    WordEdit::Link {
        paragraph: 0,
        seen: seen.into(),
        start,
        end,
        target: target.into(),
    }
}

/// The links of the first paragraph.
fn links(bytes: &[u8]) -> Vec<(usize, usize, String)> {
    let found = listed(&model(bytes).blocks).remove(0).links.into_iter();
    found.map(|l| (l.start, l.end, l.target)).collect()
}

const RELATIONSHIPS: &str = "word/_rels/document.xml.rels";

#[test]
fn a_link_is_made_changed_and_taken_away() {
    let text = "one two three";
    let before = document(&paragraph(&(run("one t") + &run("wo three"))));
    let address = "https://example.org/?a=1&b=\"2\"";
    let after = done(&before, link(text, 4, 7, address)).unwrap();
    assert_eq!(links(&after), [(4, 7, address.to_owned())]);
    let made = body(&after);
    // The document explains the name `r` already.
    let open = "<w:hyperlink r:id=\"rId6\"><w:r>";
    assert!(made.contains(open), "{made}");
    let known = part(&after, RELATIONSHIPS);
    let new = "Target=\"https://example.org/?a=1&amp;b=&quot;2&quot;\" TargetMode=\"External\"";
    assert!(known.contains(new), "{known}");
    let look = &listed(&model(&after).blocks)[0].runs[1];
    assert_eq!((look.start, look.end), (4, 7));
    assert_eq!(look.format.color.as_deref(), Some("0563C1"));

    // A letter of it is enough to change all of it, and the old address is gone.
    let other = "mailto:mira@example.org";
    let changed = done(&after, link(text, 5, 6, other)).unwrap();
    assert_eq!(links(&changed), [(4, 7, other.to_owned())]);
    assert!(!part(&changed, RELATIONSHIPS).contains("example.org/?a"));
    let already = "a part of that text is a link already";
    assert_eq!(done(&changed, link(text, 0, 5, address)), Err(already));

    let gone = done(&changed, link(text, 0, 13, "")).unwrap();
    assert!(links(&gone).is_empty());
    let kept = body(&gone);
    assert!(
        !kept.contains("hyperlink") && !kept.contains("0563C1"),
        "{kept}"
    );
    assert!(!part(&gone, RELATIONSHIPS).contains("example.org"));
    assert_eq!(texts(&gone)[0], text);
    assert_eq!(done(&gone, link(text, 0, 13, "")), Err("no link is there"));
}

/// Word explains the name `r` in every document, but another program may not.
#[test]
fn a_link_explains_the_name_of_its_address_where_nothing_else_does() {
    let text = "Colour: blue";
    let uri = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let explained = format!(" xmlns:r=\"{uri}\"");
    let mut parts = fixtures::unzip(&document(&paragraph(&run(text))));
    let (_, main) = parts.iter_mut().find(|own| own.0 == MAIN).unwrap();
    let source = String::from_utf8(main.clone()).unwrap();
    assert!(source.contains(&explained));
    *main = source.replace(&explained, "").into_bytes();
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let before = fixtures::zip(&parts);
    let after = done(&before, link(text, 0, 7, "https://example.org")).unwrap();
    let made = body(&after);
    let open = format!("<w:hyperlink{explained} r:id=\"rId6\"><w:r>");
    assert!(made.contains(&open), "{made}");
    // "Colour:" ends like such a name, and is only text.
    let gone = done(&after, link(text, 0, 7, "")).unwrap();
    assert!(links(&gone).is_empty());
    assert!(!body(&gone).contains("hyperlink"));
    assert_eq!(texts(&gone)[0], text);
}

/// One look for each word, as a file has it after years of comments. Whatever goes through all
/// of it for each run takes minutes here, and nobody waits for that.
#[test]
fn a_paragraph_of_very_many_runs_is_changed_in_one_pass() {
    const RUNS: usize = 20_000;
    let started = std::time::Instant::now();
    let word = |at: usize| {
        let look = if at.is_multiple_of(2) {
            "<w:rPr><w:i/></w:rPr>"
        } else {
            ""
        };
        format!("<w:r>{look}<w:t>ab</w:t></w:r>")
    };
    let words: String = (0..RUNS).map(word).collect();
    let (before, seen) = (document(&paragraph(&words)), "ab".repeat(RUNS));
    let end = seen.len() - 1;
    let after = done(&before, format(&seen, 1, end, bold())).unwrap();
    let found = listed(&model(&after).blocks).remove(0).runs;
    assert_eq!(found.len(), RUNS + 2);
    assert_eq!((found[1].start, found[1].format.bold), (1, Some(true)));
    let after = done(&before, link(&seen, 1, end, "https://example.org/")).unwrap();
    assert_eq!(links(&after), [(1, end, "https://example.org/".to_owned())]);
    let after = done(&before, split(0, &seen, end)).unwrap();
    assert_eq!(texts(&after)[1], "b");

    // And as many links, all of which go.
    let words: String = (0..RUNS / 2)
        .map(|at| {
            let (link, between) = (word(at), run("-"));
            format!("<w:hyperlink w:anchor=\"a\">{link}</w:hyperlink>{between}")
        })
        .collect();
    let (before, seen) = (document(&paragraph(&words)), "ab-".repeat(RUNS / 2));
    assert_eq!(links(&before).len(), RUNS / 2);
    let after = done(&before, link(&seen, 0, seen.len(), "")).unwrap();
    assert!(links(&after).is_empty());
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(60), "{took:?}");
}

#[test]
fn a_link_leads_only_to_a_page_or_a_person() {
    let before = document(&paragraph(&run("text")));
    let wrong = "a link leads to https://, http:// or mailto:";
    for target in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://",
        "https://a b",
        "example.org",
        "https://a\n",
    ] {
        assert_eq!(
            done(&before, link("text", 0, 4, target)),
            Err(wrong),
            "{target}"
        );
    }
    let long = format!("https://example.org/{}", "a".repeat(2048));
    let refused = done(&before, link("text", 0, 4, &long));
    assert_eq!(refused, Err("the address is too long"));
    let nowhere = "the range isn't in the paragraph";
    let address = "https://example.org";
    assert_eq!(done(&before, link("text", 2, 2, address)), Err(nowhere));
    let control = format!(
        "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>{}",
        run("in"),
        run("out")
    );
    let through = "a link can't begin, end or go through a control or a change";
    let refused = done(
        &document(&paragraph(&control)),
        link("inout", 1, 4, address),
    );
    assert_eq!(refused, Err(through));
}

#[test]
fn links_go_along_when_a_paragraph_is_split_and_joined() {
    let inside = format!(
        "<w:hyperlink w:anchor=\"there\">{}</w:hyperlink>",
        run("link")
    );
    let before = document(&(paragraph(&(run("a ") + &inside)) + &paragraph(&run("b"))));
    assert_eq!(links(&before), [(2, 6, "#there".to_owned())]);
    let apart = done(&before, split(0, "a link", 2)).unwrap();
    assert!(links(&apart).is_empty());
    let second = listed(&model(&apart).blocks).remove(1);
    assert_eq!((second.links[0].start, second.links[0].end), (0, 4));
    let again = done(&apart, join(0, "a ")).unwrap();
    assert_eq!(links(&again), [(2, 6, "#there".to_owned())]);
    // A place in the document is no address, and the new one stands in its stead.
    let address = "https://example.org";
    let after = done(&again, link("a link", 2, 6, address)).unwrap();
    assert_eq!(links(&after), [(2, 6, address.to_owned())]);
    assert!(!body(&after).contains("anchor"));
}

#[test]
fn a_paragraph_is_split_and_joined_again() {
    let props = "<w:pPr><w:pStyle w:val=\"Quote\"/><w:jc w:val=\"center\"/></w:pPr>";
    let before = document(&format!(
        "<w:p w:rsidR=\"01\">{props}<w:bookmarkStart w:id=\"1\" w:name=\"a\"/><w:r><w:rPr><w:i/></w:rPr>\
         <w:t>one two</w:t></w:r><w:bookmarkEnd w:id=\"1\"/>{}</w:p>",
        run(" three")
    ));
    let seen = "one two three";
    let after = done(&before, split(0, seen, 4)).unwrap();
    assert_eq!(texts(&after), ["one ", "two three"]);
    let xml = body(&after);
    assert!(xml.starts_with(&format!("<w:p w:rsidR=\"01\">{props}<w:bookmarkStart")));
    assert!(xml.contains(&format!(
        "one </w:t></w:r></w:p><w:p>{props}<w:r><w:rPr><w:i/>"
    )));
    let whole = done(&after, join(0, "one ")).unwrap();
    assert_eq!(texts(&whole), [seen]);
    // At a run's end the bookmark closes with what it marks.
    let after = done(&before, split(0, seen, 7)).unwrap();
    assert!(body(&after).contains("<w:bookmarkEnd w:id=\"1\"/></w:p><w:p>"));
    // At the start and the end one of the two is empty.
    let first = done(&before, split(0, seen, 0)).unwrap();
    assert_eq!(texts(&first), ["", seen]);
    let last = done(&before, split(0, seen, 13)).unwrap();
    assert_eq!(texts(&last), [seen, ""]);
    // Text can be typed there, and it looks like the last run.
    let typed = Edit::Word {
        paragraph: 1,
        change: change("", 0, 0, "four"),
    };
    let typed = apply(Format::Docx, &last, &[typed]).unwrap().bytes;
    assert_eq!(texts(&typed), [seen, "four"]);
}

#[test]
fn an_empty_paragraph_takes_text() {
    let mark = "<w:pPr><w:rPr><w:b/></w:rPr></w:pPr>";
    let before = document(&format!("<w:p/><w:p>{mark}</w:p>"));
    for (index, props) in [(0, ""), (1, "<w:rPr><w:b/></w:rPr>")] {
        let edit = Edit::Word {
            paragraph: index,
            change: change("", 0, 0, " a & b"),
        };
        let after = apply(Format::Docx, &before, &[edit]).unwrap().bytes;
        assert_eq!(texts(&after)[index], " a & b");
        let made = format!("<w:r>{props}<w:t xml:space=\"preserve\"> a &amp; b</w:t></w:r></w:p>");
        assert!(body(&after).contains(&made), "{}", body(&after));
    }
    let after = done(&before, split(0, "", 0)).unwrap();
    assert_eq!(texts(&after), ["", "", ""]);
}

#[test]
fn what_a_split_or_join_would_break_is_refused() {
    let link = format!("<w:hyperlink w:anchor=\"a\">{}</w:hyperlink>", run("link"));
    let before = document(&(paragraph(&link) + "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>"));
    let inside = "a paragraph can't be split inside a link or a control";
    assert_eq!(done(&before, split(0, "link", 2)), Err(inside));
    assert!(done(&before, split(0, "link", 4)).is_ok());
    let next = "no paragraph follows that one directly";
    assert_eq!(done(&before, join(0, "link")), Err(next));
    let section = document(&format!(
        "<w:p><w:pPr><w:sectPr/></w:pPr>{}</w:p>{}",
        run("one"),
        paragraph(&run("two"))
    ));
    let ends = "a section of the document ends there";
    assert_eq!(done(&section, join(0, "one")), Err(ends));
    assert_eq!(done(&section, remove(0, "one")), Err(ends));
    // A section's end goes with the later part.
    let after = body(&done(&section, split(0, "one", 1)).unwrap());
    let (first, _) = after.split_once("</w:p>").unwrap();
    assert!(!first.contains("sectPr") && after.contains("<w:p><w:pPr><w:sectPr/></w:pPr>"));
    let tracked = document(&format!(
        "<w:p><w:pPr><w:rPr><w:del w:id=\"1\"/></w:rPr></w:pPr>{}</w:p>{}",
        run("one"),
        paragraph(&run("two"))
    ));
    let crossed = "the range crosses a tracked change";
    assert_eq!(done(&tracked, join(0, "one")), Err(crossed));
    assert_eq!(done(&tracked, split(0, "one", 1)), Err(crossed));
}

#[test]
fn a_paragraph_is_removed_unless_something_needs_it() {
    let mark = "<w:bookmarkStart w:id=\"1\" w:name=\"a\"/>";
    let end = "<w:bookmarkEnd w:id=\"1\"/>";
    let before = document(&format!(
        "{}{}{}<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>{}",
        paragraph(&format!("{mark}{}{end}", run("whole"))),
        paragraph(&format!("{mark}{}", run("half"))),
        paragraph(end),
        paragraph("")
    ));
    let after = done(&before, remove(0, "whole")).unwrap();
    assert_eq!(texts(&after), ["half", "", "", ""]);
    let marked = "a bookmark, comment or field starts or ends there";
    assert_eq!(done(&before, remove(1, "half")), Err(marked));
    let stays = "a paragraph has to stay there";
    assert_eq!(done(&before, remove(3, "")), Err(stays));
    assert_eq!(done(&before, remove(4, "")), Err(stays));
    let memo = memo::memo();
    let seen = &paragraphs(&memo)[memo::PLAN].text;
    assert_eq!(
        done(&memo, remove(memo::PLAN, seen)),
        Err("a comment is there")
    );
}

fn styled(style: Option<&str>, align: Option<Align>, list: Option<ListItem>) -> WordEdit {
    WordEdit::FormatParagraph {
        paragraph: 0,
        seen: "one".into(),
        style: style.map(str::to_owned),
        align,
        list,
        no_list: false,
    }
}

/// A document with a style of its own and no numbering.
fn with_style() -> Vec<u8> {
    let styles = format!(
        "<w:styles xmlns:w=\"{}\"><w:style w:type=\"paragraph\" w:styleId=\"Heading1\">\
         <w:name w:val=\"heading 1\"/><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr>\
         <w:rPr><w:b/><w:sz w:val=\"32\"/></w:rPr></w:style></w:styles>",
        memo::W
    );
    let links = [
        ("rId1", "styles", "styles.xml"),
        ("rId7", "settings", "settings.xml"),
    ];
    let main = "wordprocessingml.document";
    let kind = format!("{}.wordprocessingml.styles+xml", fixtures::MAIN);
    let text = "<w:p><w:pPr><w:keepNext/><w:ind w:left=\"5\"/><x:kept/></w:pPr>";
    let text = format!("{text}{}</w:p>{}", run("one"), paragraph(&run("two")));
    let settings = format!("<w:settings xmlns:w=\"{}\"/>", memo::W);
    fixtures::package(
        MAIN,
        main,
        &[("word/styles.xml", &kind)],
        &[
            (
                "word/_rels/document.xml.rels",
                fixtures::relationships(&links),
            ),
            (MAIN, memo::document(&text)),
            ("word/styles.xml", styles),
            ("word/settings.xml", settings),
        ],
    )
}

#[test]
fn a_style_and_alignment_go_where_the_schema_has_them() {
    let before = with_style();
    let style = &model(&before).styles[0];
    assert_eq!((style.id.as_str(), style.heading), ("Heading1", Some(1)));
    assert_eq!(style.format.size, Some(32));
    let after = done(
        &before,
        styled(Some("Heading1"), Some(Align::Justify), None),
    )
    .unwrap();
    let wanted = "<w:pPr><w:pStyle w:val=\"Heading1\"/><w:keepNext/><w:ind w:left=\"5\"/>\
                  <w:jc w:val=\"both\"/><x:kept/></w:pPr>";
    assert!(body(&after).contains(wanted), "{}", body(&after));
    let back = done(&after, styled(Some(""), Some(Align::Left), None)).unwrap();
    assert!(!body(&back).contains("pStyle"));
    let none = done(&before, styled(Some("Heading9"), None, None));
    assert_eq!(none, Err("the document has no such style"));
}

#[test]
fn a_list_is_started_joined_and_left() {
    let before = with_style();
    let item = |kind, level| Some(ListItem { kind, level });
    let first = styled(None, None, item(ListKind::Number, 0));
    let found = apply(Format::Docx, &before, &[Edit::WordStructure(first)]).unwrap();
    assert_eq!(found.added, ["word/numbering.xml"]);
    let changed = ["[Content_Types].xml", "word/_rels/document.xml.rels", MAIN];
    assert_eq!(found.changed, changed);
    let one = found.bytes;
    assert_eq!(
        listed(&model(&one).blocks)[0].list,
        item(ListKind::Number, 0)
    );
    let next = |kind, level| WordEdit::FormatParagraph {
        paragraph: 1,
        seen: "two".into(),
        style: None,
        align: None,
        list: item(kind, level),
        no_list: false,
    };
    // The same kind goes on with the list above; another starts its own.
    let same = done(&one, next(ListKind::Number, 1)).unwrap();
    assert_eq!(differing(&one, &same), [MAIN]);
    let other = done(&one, next(ListKind::Bullet, 0)).unwrap();
    let numbering = part(&other, "word/numbering.xml");
    assert_eq!(numbering.matches("<w:num ").count(), 2);
    // Definitions all stand before the lists.
    assert!(numbering.rfind("<w:abstractNum ").unwrap() < numbering.find("<w:num ").unwrap());
    let left = WordEdit::FormatParagraph {
        paragraph: 0,
        seen: "one".into(),
        style: None,
        align: None,
        list: None,
        no_list: true,
    };
    let left = done(&other, left).unwrap();
    assert_eq!(listed(&model(&left).blocks)[0].list, None);
    let deep = done(&before, styled(None, None, item(ListKind::Bullet, 9)));
    assert_eq!(deep, Err("a list has nine levels"));
}

/// Word shows such a paragraph without a list. A new list must not take it in.
#[test]
fn a_list_that_is_not_there_does_not_come_to_life() {
    let named = |number: u32| {
        format!(
            "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{number}\"/></w:numPr>\
             </w:pPr>{}</w:p>",
            run("two")
        )
    };
    let start = |kind| {
        let item = ListItem { kind, level: 0 };
        styled(None, None, Some(item))
    };
    let numbered = |bytes: &[u8]| -> Vec<Option<ListKind>> {
        let found = listed(&model(bytes).blocks).into_iter();
        found.map(|p| p.list.map(|l| l.kind)).collect()
    };
    let before = with_style();
    let other = named(1);
    let before = rewritten(&before, MAIN, &paragraph(&run("two")), &other);
    // A style can name one as well.
    let style = "<w:pPr><w:numPr><w:numId w:val=\"2\"/></w:numPr>";
    let before = rewritten(&before, "word/styles.xml", "<w:pPr>", style);
    let after = done(&before, start(ListKind::Number)).unwrap();
    assert_eq!(numbered(&after), [Some(ListKind::Number), None]);
    let numbering = part(&after, "word/numbering.xml");
    assert!(numbering.contains("<w:num w:numId=\"3\">"), "{numbering}");
    // A list whose definition is missing doesn't get the next one.
    let gone = "<w:num w:numId=\"4\"><w:abstractNumId w:val=\"2\"/></w:num></w:numbering>";
    let before = rewritten(&after, "word/numbering.xml", "</w:numbering>", gone);
    let before = rewritten(&before, MAIN, &other, &named(4));
    let after = done(&before, start(ListKind::Bullet)).unwrap();
    assert_eq!(numbered(&after), [Some(ListKind::Bullet), None]);
}

/// A document with one part's text changed.
fn rewritten(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut parts = fixtures::unzip(bytes);
    let found = parts.iter_mut().find(|p| p.0 == name).unwrap();
    let text = String::from_utf8(found.1.clone()).unwrap();
    assert!(text.contains(from), "{from} in {text}");
    found.1 = text.replacen(from, to, 1).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    fixtures::zip(&parts)
}

/// Two rows of two cells.
fn grid(cell: &str) -> Vec<u8> {
    let row = |a: &str, b: &str| {
        let cell = |text: &str| format!("<w:tc>{cell}{}</w:tc>", paragraph(&run(text)));
        format!("<w:tr w:rsidR=\"02\">{}{}</w:tr>", cell(a), cell(b))
    };
    let columns = "<w:gridCol w:w=\"100\"/><w:gridCol w:w=\"200\"/>";
    let table = format!(
        "<w:tbl><w:tblPr/><w:tblGrid>{columns}</w:tblGrid>{}{}</w:tbl>",
        row("a", "b"),
        row("c", "d")
    );
    document(&format!(
        "{}{table}{}",
        paragraph(&run("above")),
        paragraph("")
    ))
}

fn cells(bytes: &[u8]) -> Vec<Vec<String>> {
    let rows = table(bytes).rows.into_iter();
    let text = |blocks: &[Block]| listed(blocks).into_iter().map(|p| p.text).collect();
    rows.map(|r| r.cells.iter().map(|c| text(&c.blocks)).collect())
        .collect()
}

#[test]
fn rows_and_columns_come_and_go() {
    let before = grid("<w:tcPr><w:shd w:val=\"clear\" w:fill=\"EEEEEE\"/></w:tcPr>");
    let row = |row| WordEdit::InsertRow {
        table: 0,
        seen: 2,
        row,
    };
    let column = |column| WordEdit::InsertColumn {
        table: 0,
        seen: 2,
        column,
    };
    let made = |edit| cells(&done(&before, edit).unwrap());
    assert_eq!(made(row(0)), [["", ""], ["a", "b"], ["c", "d"]]);
    assert_eq!(made(row(1)), [["a", "b"], ["", ""], ["c", "d"]]);
    assert_eq!(made(row(2)), [["a", "b"], ["c", "d"], ["", ""]]);
    assert_eq!(made(column(0)), [["", "a", "b"], ["", "c", "d"]]);
    assert_eq!(made(column(2)), [["a", "b", ""], ["c", "d", ""]]);
    let gone = WordEdit::RemoveRow {
        table: 0,
        seen: 2,
        row: 0,
    };
    assert_eq!(made(gone), [["c", "d"]]);
    let gone = WordEdit::RemoveColumn {
        table: 0,
        seen: 2,
        column: 1,
    };
    assert_eq!(made(gone.clone()), [["a"], ["c"]]);
    // The new cells look like their neighbours, and the grid keeps up.
    let xml = body(&done(&before, column(2)).unwrap());
    assert_eq!(xml.matches("EEEEEE").count(), 6);
    assert_eq!(xml.matches("<w:gridCol w:w=\"200\"/>").count(), 2);
    let one = done(&before, gone.clone()).unwrap();
    assert_eq!(done(&one, gone), Err("the table changed since it was read"));
    assert_eq!(done(&before, row(3)), Err("no such row"));
    assert_eq!(done(&before, column(3)), Err("no such column"));
}

#[test]
fn merged_cells_keep_rows_and_columns_from_moving() {
    let merged = "merged cells reach into that row or column";
    let row = WordEdit::RemoveRow {
        table: 0,
        seen: 2,
        row: 0,
    };
    let column = WordEdit::InsertColumn {
        table: 0,
        seen: 2,
        column: 0,
    };
    let down = grid("<w:tcPr><w:vMerge/></w:tcPr>");
    assert_eq!(done(&down, row), Err(merged));
    assert_eq!(done(&down, column.clone()), Err(merged));
    let across = grid("<w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>");
    assert_eq!(done(&across, column), Err(merged));
    assert!(table(&down).rows[0].cells[0].continues);
    assert_eq!(table(&across).rows[0].cells[0].span, 2);
}

#[test]
fn a_new_table_is_followed_by_a_paragraph() {
    let insert = |paragraph, seen: &str, rows, columns| WordEdit::InsertTable {
        paragraph,
        seen: seen.into(),
        rows,
        columns,
    };
    let before = document(&paragraph(&run("above")));
    let after = done(&before, insert(0, "above", 3, 2)).unwrap();
    assert_eq!(cells(&after), vec![vec![String::new(); 2]; 3]);
    let blocks = model(&after).blocks;
    assert!(matches!(
        blocks[..],
        [Block::Paragraph(_), Block::Table(_), Block::Paragraph(_)]
    ));
    // Text goes into a new cell.
    let typed = Edit::Word {
        paragraph: 2,
        change: change("", 0, 0, "x"),
    };
    let typed = apply(Format::Docx, &after, &[typed]).unwrap().bytes;
    assert_eq!(cells(&typed)[0], ["", "x"]);
    // Where one follows already, none is added.
    let after = done(&after, insert(0, "above", 1, 1)).unwrap();
    assert_eq!(model(&after).blocks.len(), 5);
    let many = "a table can't have that many rows or columns";
    for (rows, columns) in [(0, 1), (1, 0), (1, 64), (usize::MAX, 2)] {
        assert_eq!(done(&before, insert(0, "above", rows, columns)), Err(many));
    }
}

#[test]
fn a_document_without_prefixes_is_left_alone() {
    let xml = part(&document(&paragraph(&run("text"))), MAIN);
    let plain = xml.replace("w:", "").replace("xmlns:w=", "xmlns=");
    let plain = plain.replace("xmlns:w", "xmlns");
    let parts = fixtures::unzip(&document("<w:p/>")).into_iter();
    let parts: Vec<(String, Vec<u8>)> = parts
        .map(|(n, b)| {
            if n == MAIN {
                (n, plain.clone().into_bytes())
            } else {
                (n, b)
            }
        })
        .collect();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    let bytes = fixtures::zip(&parts);
    let why = "the document's markup is written in a way this editor can't add to";
    assert_eq!(done(&bytes, split(0, "text", 1)), Err(why));
}

/// What the fuzzer found: an element this editor doesn't know counts as one
/// character, so a cut has to leave it on the side it is shown on.
#[test]
fn a_cut_beside_an_unknown_element_leaves_it_where_it_is_shown() {
    let math = "<m:oMath xmlns:m=\"urn:math\"><m:r/></m:oMath>";
    let end = "<w:customXmlInsRangeEnd w:id=\"1\"/>";
    for unknown in [end, math] {
        let before = document(&paragraph(&(run("a") + unknown)));
        let after = done(&before, split(0, "a\u{fffc}", 1)).unwrap();
        assert_eq!(texts(&after), ["a", "\u{fffc}"], "{unknown}");
        let after = done(&before, split(0, "a\u{fffc}", 2)).unwrap();
        assert_eq!(texts(&after), ["a\u{fffc}", ""], "{unknown}");
    }
    // Two equations side by side.
    let before = document(&paragraph(&format!("{math}{math}{}", run("b"))));
    let seen = "\u{fffc}\u{fffc}b";
    let after = done(&before, split(0, seen, 1)).unwrap();
    assert_eq!(texts(&after), ["\u{fffc}", "\u{fffc}b"]);
    let after = done(&before, split(0, seen, 2)).unwrap();
    assert_eq!(texts(&after), ["\u{fffc}\u{fffc}", "b"]);
    let tabs = document(&paragraph("<w:r><w:tab/><w:tab/></w:r>"));
    let after = done(&tabs, split(0, "\t\t", 1)).unwrap();
    assert_eq!(texts(&after), ["\t", "\t"]);
}

#[test]
fn a_field_is_not_cut_between_its_marks() {
    let mark = |kind| format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>");
    let field = format!("{}{}{}", mark("begin"), mark("separate"), mark("end"));
    let before = document(&paragraph(&field));
    let why = "the range crosses a field";
    assert_eq!(
        done(&before, split(0, "\u{fffc}\u{fffc}\u{fffc}", 1)),
        Err(why)
    );
}

#[test]
fn markup_out_of_order_is_refused_for_that() {
    let late = document(&format!("<w:p>{}<w:pPr/></w:p>", run("one")));
    let why = "the paragraph's markup is out of order";
    assert_eq!(done(&late, split(0, "one", 1)), Err(why));
    let astray = document("<w:tbl><w:p/><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>");
    let why = "part of the document stands where this editor can't show it";
    assert_eq!(done(&astray, split(2, "", 0)), Err(why));
}

#[test]
fn a_new_cell_looks_like_a_paragraph_in_a_control() {
    let held = format!(
        "<w:p><w:pPr><w:pStyle w:val=\"Quote\"/></w:pPr>{}</w:p>",
        run("a")
    );
    let before = document(&format!(
        "<w:tbl><w:tr><w:tc><w:sdt><w:sdtContent>{held}</w:sdtContent></w:sdt><w:p/></w:tc></w:tr>\
         </w:tbl><w:p/>"
    ));
    let edit = WordEdit::InsertRow {
        table: 0,
        seen: 1,
        row: 1,
    };
    let after = done(&before, edit).unwrap();
    let Block::Paragraph(first) = &table(&after).rows[1].cells[0].blocks[0] else {
        panic!("not a paragraph");
    };
    assert_eq!(first.style.as_deref(), Some("Quote"));
}

/// Some programs declare a prefix on each element that uses it.
#[test]
fn a_prefix_declared_on_a_paragraph_goes_along() {
    let own = |text: &str| {
        let w = memo::W;
        format!("<q:p xmlns:q=\"{w}\"><q:r><q:t>{text}</q:t></q:r></q:p>")
    };
    let before = document(&(own("ab") + &own("c")));
    let after = done(&before, split(0, "ab", 1)).unwrap();
    assert_eq!(texts(&after), ["a", "b", "c"]);
    let after = done(&after, join(1, "b")).unwrap();
    assert_eq!(texts(&after), ["a", "bc"]);
    let edit = WordEdit::InsertTable {
        paragraph: 1,
        seen: "c".into(),
        rows: 1,
        columns: 1,
    };
    assert_eq!(texts(&done(&before, edit).unwrap()), ["ab", "c", "", ""]);
    // One that the other paragraph doesn't know can't go into it.
    let mixed = document(&(paragraph(&run("a")) + &own("b")));
    let why = "the document's markup is written in a way this editor can't add to";
    assert_eq!(done(&mixed, join(0, "a")), Err(why));
}

/// A table of contents is a field over many paragraphs, empty ones among them.
#[test]
fn an_empty_paragraph_in_a_field_takes_no_text() {
    let mark = |kind| paragraph(&format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>"));
    let before = document(&format!(
        "{}{}<w:p/>{}<w:p/>",
        mark("begin"),
        mark("separate"),
        mark("end")
    ));
    let typed = |paragraph| {
        let change = change("", 0, 0, "text");
        let edit = Edit::Word { paragraph, change };
        let found = apply(Format::Docx, &before, &[edit]);
        found.map(|_| ()).map_err(|why| why.0)
    };
    assert_eq!(typed(2), Err("the range crosses a field"));
    assert_eq!(typed(4), Ok(()));
}
