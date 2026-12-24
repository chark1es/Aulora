//! A presentation with a master, a layout, notes, a picture and a transition.
//! The slide shown first is `slide1.xml`, listed second in the relationships.

use super::*;

pub const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";

fn root(name: &str, inner: &str) -> String {
    format!(
        "{DECLARATION}<p:{name} xmlns:a=\"{A}\" xmlns:p=\"{P}\" xmlns:r=\"{LINK}\">{inner}</p:{name}>"
    )
}

pub fn run(text: &str) -> String {
    format!("<a:r><a:rPr lang=\"en-US\"/><a:t>{text}</a:t></a:r>")
}

pub fn shape(id: u32, name: &str, kind: &str, paragraphs: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/>\
         <p:nvPr><p:ph type=\"{kind}\"/></p:nvPr></p:nvSpPr><p:spPr/>\
         <p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"
    )
}

pub fn slide(shapes: &str) -> String {
    root(
        "sld",
        &format!(
            "<p:cSld><p:spTree>{shapes}</p:spTree></p:cSld><p:transition><p:fade/></p:transition>"
        ),
    )
}

pub fn first_slide() -> String {
    let title = format!("<a:p>{}</a:p>", run("Ridgeline review"));
    let body = format!(
        "<a:p>{}<a:br/>{}</a:p><a:p><a:fld id=\"{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}\" \
         type=\"slidenum\"><a:t>1</a:t></a:fld><a:endParaRPr/></a:p>",
        run("Sites"),
        run("Costs")
    );
    let cell = format!(
        "<a:tc><a:txBody><a:bodyPr/><a:p>{}</a:p></a:txBody></a:tc>",
        run("North")
    );
    let table = format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"4\" name=\"Table\"/></p:nvGraphicFramePr>\
         <a:graphic><a:graphicData uri=\"{A}/table\"><a:tbl><a:tr>{cell}</a:tr></a:tbl>\
         </a:graphicData></a:graphic></p:graphicFrame>"
    );
    slide(&format!(
        "{}{}{table}",
        shape(2, "Title 1", "title", &title),
        shape(3, "Body 2", "body", &body)
    ))
}

pub fn with(first: &str, presentation: &str) -> Vec<u8> {
    let kind = |part: &str| format!("{MAIN}.presentationml.{part}+xml");
    let types = [
        ("ppt/slides/slide1.xml", kind("slide")),
        ("ppt/slides/slide2.xml", kind("slide")),
        ("ppt/slideMasters/slideMaster1.xml", kind("slideMaster")),
        ("ppt/slideLayouts/slideLayout1.xml", kind("slideLayout")),
        ("ppt/notesSlides/notesSlide1.xml", kind("notesSlide")),
    ];
    let types: Vec<(&str, &str)> = types.iter().map(|(n, k)| (*n, k.as_str())).collect();
    let links = relationships(&[
        ("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
        ("rId2", "slide", "slides/slide2.xml"),
        ("rId3", "slide", "slides/slide1.xml"),
    ]);
    let list = format!(
        "<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
         <p:sldIdLst><p:sldId id=\"256\" r:id=\"rId3\"/><p:sldId id=\"257\" r:id=\"rId2\"/></p:sldIdLst>\
         <p:sldSz cx=\"9144000\" cy=\"6858000\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/>{presentation}"
    );
    let tree = "<p:cSld><p:spTree/></p:cSld>";
    let second = format!("<a:p>{}</a:p>", run("Next steps"));
    package(
        "ppt/presentation.xml",
        "presentationml.presentation",
        &types,
        &[
            ("ppt/_rels/presentation.xml.rels", links),
            ("ppt/presentation.xml", root("presentation", &list)),
            ("ppt/slides/slide1.xml", first.to_owned()),
            (
                "ppt/slides/slide2.xml",
                slide(&shape(2, "Title 1", "title", &second)),
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                relationships(&[
                    ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
                    ("rId2", "notesSlide", "../notesSlides/notesSlide1.xml"),
                    ("rId3", "image", "../media/image1.png"),
                ]),
            ),
            ("ppt/slideMasters/slideMaster1.xml", root("sldMaster", tree)),
            ("ppt/slideLayouts/slideLayout1.xml", root("sldLayout", tree)),
            ("ppt/notesSlides/notesSlide1.xml", root("notes", tree)),
            ("ppt/media/image1.png", picture()),
        ],
    )
}

pub fn deck() -> Vec<u8> {
    with(&first_slide(), "")
}
