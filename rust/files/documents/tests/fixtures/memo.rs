//! A Word document with a header, a table inside a table, a comment, a note
//! and a picture.

use super::*;

pub const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn kind(part: &str) -> String {
    format!("{MAIN}.wordprocessingml.{part}+xml")
}

pub fn run(text: &str) -> String {
    format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>")
}

pub fn paragraph(inner: &str) -> String {
    format!("<w:p>{inner}</w:p>")
}

pub fn document(body: &str) -> String {
    format!(
        "{DECLARATION}<w:document xmlns:w=\"{W}\" xmlns:r=\"{LINK}\" \
         xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
         xmlns:x=\"urn:synthetic\" mc:Ignorable=\"x\"><w:body>{body}<w:sectPr/></w:body></w:document>"
    )
}

/// The paragraphs of the standard memo, by their addresses.
pub const TITLE: usize = 0;
pub const PLAN: usize = 1;
pub const NESTED: usize = 4;

pub fn body() -> String {
    let title = paragraph(&format!(
        "<w:pPr><w:pStyle w:val=\"Title\"/></w:pPr>{}",
        run("Ridgeline quarterly plan")
    ));
    let plan = paragraph(&format!(
        "{}<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">three new </w:t></w:r>\
         <x:unknown kept=\"yes\"/>{}<w:r><w:commentReference w:id=\"0\"/></w:r>\
         <w:r><w:footnoteReference w:id=\"1\"/></w:r>",
        run("We will open "),
        run("sites this year.")
    ));
    let inner = format!(
        "<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>",
        paragraph(&run("North site"))
    );
    let table = format!(
        "<w:tbl><w:tr><w:tc>{}{inner}{}</w:tc></w:tr></w:tbl>",
        paragraph(&run("Sites")),
        paragraph("")
    );
    let drawing = paragraph("<w:r><w:drawing><x:picture r:id=\"rId4\"/></w:drawing></w:r>");
    format!("{title}{plan}{table}{drawing}")
}

pub fn with(body: &str, settings: &str) -> Vec<u8> {
    let links = relationships(&[
        ("rId1", "header", "header1.xml"),
        ("rId2", "comments", "comments.xml"),
        ("rId3", "footnotes", "footnotes.xml"),
        ("rId4", "image", "media/image1.png"),
        ("rId5", "settings", "settings.xml"),
    ]);
    let wrap = |root: &str, inner: &str| {
        format!("{DECLARATION}<w:{root} xmlns:w=\"{W}\">{inner}</w:{root}>")
    };
    let types = [
        ("word/header1.xml", kind("header")),
        ("word/comments.xml", kind("comments")),
        ("word/footnotes.xml", kind("footnotes")),
        ("word/settings.xml", kind("settings")),
    ];
    let types: Vec<(&str, &str)> = types.iter().map(|(n, k)| (*n, k.as_str())).collect();
    let note = paragraph(&run("A synthetic note."));
    package(
        "word/document.xml",
        "wordprocessingml.document",
        &types,
        &[
            ("word/_rels/document.xml.rels", links),
            ("word/document.xml", document(body)),
            (
                "word/header1.xml",
                wrap("hdr", &paragraph(&run("Ridgeline header"))),
            ),
            (
                "word/comments.xml",
                wrap(
                    "comments",
                    &format!("<w:comment w:id=\"0\">{note}</w:comment>"),
                ),
            ),
            (
                "word/footnotes.xml",
                wrap(
                    "footnotes",
                    &format!("<w:footnote w:id=\"1\">{note}</w:footnote>"),
                ),
            ),
            ("word/settings.xml", wrap("settings", settings)),
            ("word/media/image1.png", picture()),
        ],
    )
}

pub fn memo() -> Vec<u8> {
    with(&body(), "<w:zoom w:percent=\"100\"/>")
}
