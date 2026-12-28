//! A whole presentation, as an office program would open it: a theme, a master
//! with two layouts, and three slides with notes, a picture, a group, a
//! connector, a table, sections and a transition.
#![allow(dead_code)]

use super::deck::{A, P, run};
use super::*;

pub const FIRST: &str = "ppt/slides/slide1.xml";
pub const MAIN_PART: &str = "ppt/presentation.xml";

fn root(name: &str, inner: &str) -> String {
    format!(
        "{DECLARATION}<p:{name} xmlns:a=\"{A}\" xmlns:p=\"{P}\" xmlns:r=\"{LINK}\">{inner}</p:{name}>"
    )
}

fn xfrm([x, y, cx, cy]: [i64; 4]) -> String {
    format!("<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>")
}

fn tree(shapes: &str) -> String {
    format!(
        "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
         <p:grpSpPr/>{shapes}</p:spTree>"
    )
}

/// A placeholder with a place of its own, or with none.
pub fn holder(id: u32, name: &str, ph: &str, place: Option<[i64; 4]>, text: &str) -> String {
    let place = place.map(xfrm).unwrap_or_default();
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr><p:ph {ph}/>\
         </p:nvPr></p:nvSpPr><p:spPr>{place}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{text}\
         </p:txBody></p:sp>"
    )
}

/// A rectangle of its own colour.
pub fn rectangle(id: u32, name: &str, place: [i64; 4], text: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>\
         <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill>\
         <a:srgbClr val=\"3366CC\"/></a:solidFill></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/>{text}</p:txBody></p:sp>",
        xfrm(place)
    )
}

fn group() -> String {
    format!(
        "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"20\" name=\"Group\"/><p:cNvGrpSpPr/><p:nvPr/>\
         </p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"6000000\" y=\"3000000\"/>\
         <a:ext cx=\"2000000\" cy=\"1000000\"/><a:chOff x=\"0\" y=\"0\"/>\
         <a:chExt cx=\"2000000\" cy=\"1000000\"/></a:xfrm></p:grpSpPr>{}</p:grpSp>",
        rectangle(21, "Inside", [0, 0, 1_000_000, 1_000_000], "<a:p/>")
    )
}

fn table() -> String {
    let cell = |text: &str| {
        format!(
            "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p>{}</a:p></a:txBody><a:tcPr/></a:tc>",
            run(text)
        )
    };
    format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"30\" name=\"Table\"/><p:cNvGraphicFramePr/>\
         <p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"500000\" y=\"4500000\"/>\
         <a:ext cx=\"4000000\" cy=\"370840\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\">\
         <a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"2000000\"/><a:gridCol w=\"2000000\"/></a:tblGrid>\
         <a:tr h=\"370840\">{}{}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>",
        cell("North"),
        cell("South")
    )
}

const PICTURE: &str = "<p:pic><p:nvPicPr><p:cNvPr id=\"40\" name=\"Picture\"/><p:cNvPicPr>\
    <a:picLocks noResize=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId3\"/>\
    <a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"6000000\" y=\"500000\"/>\
    <a:ext cx=\"1000000\" cy=\"1000000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
    </p:spPr></p:pic>";

fn slide(shapes: &str) -> String {
    root(
        "sld",
        &format!(
            "<p:cSld>{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\
             <p:transition><p:fade/></p:transition>",
            tree(shapes)
        ),
    )
}

pub const BODY: &str = "Sites and costs";

fn first() -> String {
    let body = format!(
        "<a:p><a:pPr lvl=\"1\"/>{}<a:br/>{}<a:endParaRPr lang=\"en-US\" sz=\"2400\"/></a:p>",
        run(BODY),
        run("next year")
    );
    let title = format!("<a:p>{}</a:p>", run("Ridgeline review"));
    let boxed = format!("<a:p>{}</a:p>", run("Box"));
    slide(&format!(
        "{}{}{}{}{}{PICTURE}",
        holder(2, "Title 1", "type=\"title\"", None, &title),
        holder(3, "Body 2", "idx=\"1\"", None, &body),
        rectangle(
            10,
            "Box",
            [500_000, 3_000_000, 2_000_000, 1_000_000],
            &boxed
        ),
        group(),
        table()
    ))
}

fn small(title: &str) -> String {
    let text = format!("<a:p>{}</a:p>", run(title));
    slide(&holder(2, "Title 1", "type=\"title\"", None, &text))
}

fn theme() -> String {
    let color =
        |name: &str, value: &str| format!("<a:{name}><a:srgbClr val=\"{value}\"/></a:{name}>");
    let colors: String = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F2937"),
        ("lt2", "E5E7EB"),
        ("accent1", "2563EB"),
        ("accent2", "DC2626"),
        ("accent3", "16A34A"),
        ("accent4", "CA8A04"),
        ("accent5", "9333EA"),
        ("accent6", "0891B2"),
        ("hlink", "2563EB"),
        ("folHlink", "9333EA"),
    ]
    .iter()
    .map(|(n, v)| color(n, v))
    .collect();
    let font = "<a:latin typeface=\"Liberation Sans\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>".repeat(3);
    let line =
        "<a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>".repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        "{DECLARATION}<a:theme xmlns:a=\"{A}\" name=\"Synthetic\"><a:themeElements>\
         <a:clrScheme name=\"Synthetic\">{colors}</a:clrScheme><a:fontScheme name=\"Synthetic\">\
         <a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme>\
         <a:fmtScheme name=\"Synthetic\"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}\
         </a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}\
         </a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"
    )
}

pub const TITLE_PLACE: [i64; 4] = [457_200, 274_638, 8_229_600, 1_143_000];
pub const BODY_PLACE: [i64; 4] = [457_200, 1_600_200, 8_229_600, 1_200_000];

fn master() -> String {
    let shapes = format!(
        "{}{}",
        holder(2, "Title", "type=\"title\"", Some(TITLE_PLACE), "<a:p/>"),
        holder(
            3,
            "Body",
            "type=\"body\" idx=\"1\"",
            Some(BODY_PLACE),
            "<a:p/>"
        )
    );
    let map = "bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" \
               accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" \
               hlink=\"hlink\" folHlink=\"folHlink\"";
    root(
        "sldMaster",
        &format!(
            "<p:cSld>{}</p:cSld><p:clrMap {map}/><p:sldLayoutIdLst>\
             <p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/><p:sldLayoutId id=\"2147483650\" r:id=\"rId2\"/>\
             </p:sldLayoutIdLst>",
            tree(&shapes)
        ),
    )
}

fn layout(name: &str, shapes: &str) -> String {
    let inner = tree(shapes).replacen(
        "<p:spTree>",
        &format!("<p:cSld name=\"{name}\"><p:spTree>"),
        1,
    );
    root(
        "sldLayout",
        &format!("{inner}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>"),
    )
}

fn notes() -> String {
    let text = format!("<a:p>{}</a:p>", run("Say this."));
    root(
        "notes",
        &format!(
            "<p:cSld>{}</p:cSld>",
            tree(&holder(2, "Notes", "type=\"body\" idx=\"1\"", None, &text))
        ),
    )
}

/// One pixel, as a real PNG.
fn pixel() -> Vec<u8> {
    let mut made = b"\x89PNG\r\n\x1a\n".to_vec();
    let packed = b"\x78\x9c\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00";
    for (kind, body) in [
        (&b"IHDR"[..], &b"\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0"[..]),
        (b"IDAT", packed),
        (b"IEND", b""),
    ] {
        made.extend((body.len() as u32).to_be_bytes());
        let chunk = [kind, body].concat();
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

pub fn show() -> Vec<u8> {
    let kind = |part: &str| format!("{MAIN}.presentationml.{part}+xml");
    let types = [
        ("ppt/slides/slide1.xml", kind("slide")),
        ("ppt/slides/slide2.xml", kind("slide")),
        ("ppt/slides/slide3.xml", kind("slide")),
        ("ppt/slideMasters/slideMaster1.xml", kind("slideMaster")),
        ("ppt/slideLayouts/slideLayout1.xml", kind("slideLayout")),
        ("ppt/slideLayouts/slideLayout2.xml", kind("slideLayout")),
        ("ppt/notesSlides/notesSlide1.xml", kind("notesSlide")),
        ("ppt/theme/theme1.xml", format!("{MAIN}.theme+xml")),
    ];
    let types: Vec<(&str, &str)> = types.iter().map(|(n, k)| (*n, k.as_str())).collect();
    let sections = "<p:extLst><p:ext uri=\"{521415D9-36F7-43E2-AB2F-B90AF26B5E84}\">\
        <p14:sectionLst xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">\
        <p14:section name=\"One\" id=\"{0B1E4F5C-0000-4000-8000-000000000001}\"><p14:sldIdLst>\
        <p14:sldId id=\"256\"/><p14:sldId id=\"257\"/></p14:sldIdLst></p14:section>\
        <p14:section name=\"Two\" id=\"{0B1E4F5C-0000-4000-8000-000000000002}\"><p14:sldIdLst>\
        <p14:sldId id=\"258\"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst>";
    let presentation = format!(
        "<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId2\"/><p:sldId id=\"257\" r:id=\"rId3\"/>\
         <p:sldId id=\"258\" r:id=\"rId4\"/></p:sldIdLst><p:sldSz cx=\"9144000\" cy=\"6858000\"/>\
         <p:notesSz cx=\"6858000\" cy=\"9144000\"/>{sections}"
    );
    let titled = |name: &str| layout(name, &holder(2, "Title", "type=\"title\"", None, "<a:p/>"));
    let both = format!(
        "{}{}{}",
        holder(2, "Title", "type=\"title\"", None, "<a:p/>"),
        holder(3, "Content", "idx=\"1\"", None, "<a:p/>"),
        holder(4, "Number", "type=\"sldNum\" idx=\"12\"", None, "<a:p/>")
    );
    let layouts = |n: u32| {
        (
            "rId1",
            "slideLayout",
            format!("../slideLayouts/slideLayout{n}.xml"),
        )
    };
    let one = layouts(1);
    let two = layouts(2);
    let bytes = package(
        MAIN_PART,
        "presentationml.presentation",
        &types,
        &[
            (
                "ppt/_rels/presentation.xml.rels",
                relationships(&[
                    ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
                    ("rId2", "slide", "slides/slide1.xml"),
                    ("rId3", "slide", "slides/slide2.xml"),
                    ("rId4", "slide", "slides/slide3.xml"),
                    ("rId5", "theme", "theme/theme1.xml"),
                ]),
            ),
            (MAIN_PART, root("presentation", &presentation)),
            (FIRST, first()),
            ("ppt/slides/slide2.xml", small("Second")),
            ("ppt/slides/slide3.xml", small("Third")),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                relationships(&[
                    (two.0, two.1, &two.2),
                    ("rId2", "notesSlide", "../notesSlides/notesSlide1.xml"),
                    ("rId3", "image", "../media/image1.png"),
                ]),
            ),
            (
                "ppt/slides/_rels/slide2.xml.rels",
                relationships(&[(one.0, one.1, &one.2)]),
            ),
            (
                "ppt/slides/_rels/slide3.xml.rels",
                relationships(&[(one.0, one.1, &one.2)]),
            ),
            ("ppt/slideMasters/slideMaster1.xml", master()),
            (
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                relationships(&[
                    ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                    ("rId2", "slideLayout", "../slideLayouts/slideLayout2.xml"),
                    ("rId3", "theme", "../theme/theme1.xml"),
                ]),
            ),
            ("ppt/slideLayouts/slideLayout1.xml", titled("Title only")),
            (
                "ppt/slideLayouts/slideLayout2.xml",
                layout("Title and content", &both),
            ),
            (
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                relationships(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
            ),
            (
                "ppt/slideLayouts/_rels/slideLayout2.xml.rels",
                relationships(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
            ),
            ("ppt/notesSlides/notesSlide1.xml", notes()),
            (
                "ppt/notesSlides/_rels/notesSlide1.xml.rels",
                relationships(&[("rId1", "slide", "../slides/slide1.xml")]),
            ),
            ("ppt/theme/theme1.xml", theme()),
            ("ppt/media/image1.png", String::new()),
        ],
    );
    // The picture isn't text, so it takes its place afterwards.
    let mut parts = unzip(&bytes);
    parts.iter_mut().find(|p| p.0.ends_with(".png")).unwrap().1 = pixel();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}
