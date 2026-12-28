//! A Word document of three pages as an office program would open it: styles, a
//! header, a table inside a table, a comment, a note, a picture, a field, a
//! bookmark and a part nobody knows.
#![allow(dead_code)]

use super::memo::{W, document, paragraph, run};
use super::*;

pub const FIRST: &str = "The Ridgeline sites opened in spring.";
pub const LAST: &str = "The third page closes the letter.";

/// A quarter turn of colour in eight by eight pixels, as a real PNG.
pub fn picture_file() -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..8u8 {
        raw.push(0);
        for x in 0..8u8 {
            raw.extend([x * 32, y * 32, 128]);
        }
    }
    // A stored deflate block: a decoder needs no more.
    let mut packed = vec![0x78, 0x01, 0x01];
    packed.extend((raw.len() as u16).to_le_bytes());
    packed.extend((!(raw.len() as u16)).to_le_bytes());
    packed.extend(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    packed.extend((b << 16 | a).to_be_bytes());
    let mut made = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = 8u32.to_be_bytes().to_vec();
    header.extend(8u32.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    for (kind, body) in [
        (&b"IHDR"[..], header),
        (b"IDAT", packed),
        (b"IEND", Vec::new()),
    ] {
        made.extend((body.len() as u32).to_be_bytes());
        let chunk = [kind, &body].concat();
        let sum = chunk.iter().fold(u32::MAX, |sum, &byte| {
            (0..8).fold(sum ^ u32::from(byte), |sum, _| {
                (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
            })
        });
        made.extend(chunk);
        made.extend((!sum).to_be_bytes());
    }
    made
}

fn styles() -> String {
    let font = "<w:rFonts w:ascii=\"Liberation Sans\" w:hAnsi=\"Liberation Sans\" w:cs=\"Liberation Sans\"/>";
    format!(
        "{DECLARATION}<w:styles xmlns:w=\"{W}\"><w:docDefaults><w:rPrDefault><w:rPr>{font}\
         <w:sz w:val=\"24\"/></w:rPr></w:rPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/>\
         </w:style><w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/>\
         <w:basedOn w:val=\"Normal\"/><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/>\
         <w:sz w:val=\"36\"/></w:rPr></w:style></w:styles>"
    )
}

const NEXT_PAGE: &str = "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>";

fn drawing() -> String {
    let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
    let pic = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    let wp = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    format!(
        "<w:r><w:drawing><wp:inline xmlns:wp=\"{wp}\"><wp:extent cx=\"914400\" cy=\"914400\"/>\
         <wp:docPr id=\"1\" name=\"Picture 1\"/><a:graphic xmlns:a=\"{a}\"><a:graphicData uri=\"{pic}\">\
         <pic:pic xmlns:pic=\"{pic}\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"image1.png\"/><pic:cNvPicPr/>\
         </pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId4\"/><a:stretch><a:fillRect/></a:stretch>\
         </pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"914400\" cy=\"914400\"/>\
         </a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData>\
         </a:graphic></wp:inline></w:drawing></w:r>"
    )
}

fn table() -> String {
    let lines = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .map(|s| format!("<w:{s} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>"))
        .concat();
    let grid = |width: u32| {
        let columns = format!("<w:gridCol w:w=\"{width}\"/>").repeat(2);
        format!(
            "<w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblBorders>{lines}</w:tblBorders></w:tblPr>\
             <w:tblGrid>{columns}</w:tblGrid>",
            width * 2
        )
    };
    let cell = |width: u32, inner: &str| {
        format!("<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr>{inner}</w:tc>")
    };
    let plain = |width, text: &str| cell(width, &paragraph(&run(text)));
    let inner = format!(
        "<w:tbl>{}<w:tr>{}{}</w:tr></w:tbl>{}",
        grid(1500),
        plain(1500, "Inner one"),
        plain(1500, "Inner two"),
        paragraph("")
    );
    format!(
        "<w:tbl>{}<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
        grid(4000),
        plain(4000, "Region"),
        plain(4000, "Notes"),
        plain(4000, "North"),
        cell(4000, &inner)
    )
}

fn body() -> String {
    let heading = format!(
        "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:bookmarkStart w:id=\"1\" w:name=\"top\"/>{}\
         <w:bookmarkEnd w:id=\"1\"/></w:p>",
        run("Ridgeline letter")
    );
    let noted = paragraph(&format!(
        "<w:commentRangeStart w:id=\"0\"/>{}<w:commentRangeEnd w:id=\"0\"/>\
         <w:r><w:commentReference w:id=\"0\"/></w:r><w:r><w:footnoteReference w:id=\"1\"/></w:r>",
        run("Costs held steady")
    ));
    let field = paragraph(&format!(
        "{}<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>{}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>",
        run("This is page "),
        run("2")
    ));
    format!(
        "{heading}{}{noted}{NEXT_PAGE}{field}{}{}{NEXT_PAGE}{}",
        paragraph(&run(FIRST)),
        table(),
        paragraph(&drawing()),
        paragraph(&run(LAST))
    )
}

pub fn letter() -> Vec<u8> {
    let kind = |part: &str| format!("{MAIN}.wordprocessingml.{part}+xml");
    let types = [
        ("word/styles.xml", kind("styles")),
        ("word/header1.xml", kind("header")),
        ("word/comments.xml", kind("comments")),
        ("word/footnotes.xml", kind("footnotes")),
        ("word/settings.xml", kind("settings")),
    ];
    let types: Vec<(&str, &str)> = types.iter().map(|(n, k)| (*n, k.as_str())).collect();
    let wrap = |root: &str, inner: &str| {
        format!("{DECLARATION}<w:{root} xmlns:w=\"{W}\">{inner}</w:{root}>")
    };
    let note = |id: i32, kind: &str, inner: &str| {
        format!(
            "<w:footnote{kind} w:id=\"{id}\">{}</w:footnote>",
            paragraph(inner)
        )
    };
    let notes = [
        note(-1, " w:type=\"separator\"", "<w:r><w:separator/></w:r>"),
        note(
            0,
            " w:type=\"continuationSeparator\"",
            "<w:r><w:continuationSeparator/></w:r>",
        ),
        note(1, "", &run("Audited in June.")),
    ];
    let text = document(&body()).replace(
        "<w:sectPr/>",
        "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId1\"/><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" \
         w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>",
    );
    let comment = format!(
        "<w:comment w:id=\"0\" w:author=\"Mira\" w:date=\"2026-12-28T10:00:00Z\">{}</w:comment>",
        paragraph(&run("Which costs?"))
    );
    let bytes = package(
        "word/document.xml",
        "wordprocessingml.document",
        &types,
        &[
            (
                "word/_rels/document.xml.rels",
                relationships(&[
                    ("rId1", "header", "header1.xml"),
                    ("rId2", "comments", "comments.xml"),
                    ("rId3", "footnotes", "footnotes.xml"),
                    ("rId4", "image", "media/image1.png"),
                    ("rId5", "settings", "settings.xml"),
                    ("rId6", "styles", "styles.xml"),
                    ("rId7", "customXml", "../customXml/item1.xml"),
                ]),
            ),
            ("word/document.xml", text),
            ("word/styles.xml", styles()),
            (
                "word/header1.xml",
                wrap("hdr", &paragraph(&run("Ridgeline header"))),
            ),
            ("word/comments.xml", wrap("comments", &comment)),
            ("word/footnotes.xml", wrap("footnotes", &notes.concat())),
            (
                "word/settings.xml",
                wrap("settings", "<w:zoom w:percent=\"100\"/>"),
            ),
            (
                "customXml/item1.xml",
                "<kept xmlns=\"urn:synthetic\">as it is</kept>".into(),
            ),
            ("word/media/image1.png", String::new()),
        ],
    );
    // The picture isn't text, so it takes its place afterwards.
    let mut parts = unzip(&bytes);
    parts.iter_mut().find(|p| p.0.ends_with(".png")).unwrap().1 = picture_file();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}
