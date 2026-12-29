//! Structural edits of presentations: what each changes, what it leaves and
//! what it refuses. Every edit made here has also been read back and compared
//! with the model by the editor itself.

mod common;
mod fixtures;

use aulora_documents::{
    Align, DeckModel, Edit, Format, Geometry, Line, ListKind, Paint, ShapeKind, SlideEdit,
    SlideModel, TextFormat,
};
use common::*;
use fixtures::show::{BODY, BODY_PLACE, FIRST, MAIN_PART, TITLE_PLACE, show};
use fixtures::{differing, part, unzip};

fn model(bytes: &[u8]) -> DeckModel {
    open(Format::Pptx, bytes).deck().unwrap()
}

fn done(bytes: &[u8], edit: SlideEdit) -> Result<Vec<u8>, &'static str> {
    let found = apply(Format::Pptx, bytes, &[Edit::SlideStructure(edit)]);
    found.map(|d| d.bytes).map_err(|why| why.0)
}

fn title(slide: &SlideModel) -> &str {
    let text = slide.shapes.iter().find_map(|s| s.paragraphs.first());
    text.map_or("", |p| p.text.as_str())
}

fn titles(bytes: &[u8]) -> Vec<String> {
    let slides = model(bytes).slides;
    slides.iter().map(|s| title(s).to_owned()).collect()
}

fn place([x, y, width, height]: [i64; 4]) -> Geometry {
    Geometry {
        x,
        y,
        width,
        height,
        ..Geometry::default()
    }
}

const BOX: [i64; 4] = [500_000, 3_000_000, 2_000_000, 1_000_000];

const FLAT: &str = "<a:srgbClr val=\"3366CC\"/>";

#[test]
fn a_slide_says_what_is_behind_it() {
    let behind = |bytes: &[u8]| model(bytes).slides[0].background.clone();
    let color = |bytes: &[u8]| behind(bytes).and_then(|own| own.color);
    let ground = |own: &str| format!("<p:cSld><p:bg>{own}</p:bg>");
    // By the name that the master gives to a colour of the theme, a little darker.
    let named = ground(
        "<p:bgRef idx=\"1001\"><a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr></p:bgRef>",
    );
    let bytes = with(FIRST, "<p:cSld>", &named);
    let dark = color(&bytes).unwrap();
    assert_ne!(dark, "2563EB");
    assert!(dark.ends_with(|last: char| last.is_ascii_hexdigit()) && dark.len() == 6);
    // A picture, of which a part is cut off.
    let picture = ground(
        "<p:bgPr><a:blipFill><a:blip r:embed=\"rId3\"/><a:srcRect l=\"10000\" b=\"-5\"/></a:blipFill></p:bgPr>",
    );
    let bytes = with(FIRST, "<p:cSld>", &picture);
    let image = behind(&bytes).unwrap().image.unwrap();
    assert_eq!(image.crop, Some([10_000, 0, 0, -5]));
    // Whatever makes no sense is left out, and the file can still be read.
    for odd in [
        "<p:bgPr><a:solidFill><a:schemeClr val=\"nobody\"/></a:solidFill></p:bgPr>",
        "<p:bgPr><a:blipFill><a:blip r:embed=\"rId99\"/></a:blipFill></p:bgPr>",
        "<p:bgRef idx=\"x\"/>",
    ] {
        let found = behind(&with(FIRST, "<p:cSld>", &ground(odd))).unwrap();
        assert_eq!((found.color, found.image), (None, None), "{odd}");
    }
}

#[test]
fn a_shape_is_shaded_as_its_design_says() {
    let named = "<a:schemeClr val=\"accent2\"/>";
    let bytes = with(FIRST, FLAT, named);
    let shape = |bytes: &[u8]| {
        let shapes = model(bytes).slides[0].shapes.clone();
        shapes.into_iter().find(|own| own.id == 10).unwrap()
    };
    let own = shape(&bytes);
    assert_eq!((own.fill, own.shade.as_deref()), (None, Some("DC2626")));
    // One that is written out needs nothing else, and an edit writes it out.
    assert_eq!(shape(&show()).shade, None);
    let green = Paint::Solid {
        color: "00AA00".into(),
    };
    let style = SlideEdit::StyleShape {
        slide: 0,
        shape: 10,
        fill: Some(green.clone()),
        line: None,
    };
    let own = shape(&done(&bytes, style).unwrap());
    assert_eq!((own.fill, own.shade), (Some(green), None));
}

#[test]
fn only_pictures_of_the_file_are_given_out() {
    let bytes = show();
    let found = model(&bytes);
    let mut shapes = found.slides[0].shapes.iter();
    let picture = shapes.find(|own| own.kind == ShapeKind::Picture).unwrap();
    let part = &picture.image.as_ref().unwrap().part;
    let with_picture = |picture: &[u8]| {
        let mut parts = unzip(&bytes);
        let (_, own) = parts.iter_mut().find(|own| own.0 == *part).unwrap();
        *own = picture.to_vec();
        let parts: Vec<(&str, &[u8])> = parts
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        fixtures::zip(&parts)
    };
    let missing = "there is no such picture in the file";
    // These say that they are a PNG only by the name of their part.
    let fakes: [&[u8]; 4] = [
        b"",
        b"<html><script>alert(1)</script>",
        b"\x89PNG without the rest",
        b"RIFF\x04\0\0\0WAVE",
    ];
    for fake in fakes {
        let file = with_picture(fake);
        let refused = open(Format::Pptx, &file).image(part).unwrap_err();
        assert_eq!(refused.0, missing, "{fake:?}");
    }
    let document = open(Format::Pptx, &bytes);
    let own = unzip(&bytes).into_iter().find(|own| own.0 == *part);
    assert_eq!(document.image(part).unwrap(), own.unwrap().1);
    // It isn't decoded here. That is for whoever gives it out.
    let half = b"\x89PNG\r\n\x1a\nand so on";
    let file = with_picture(half);
    assert_eq!(open(Format::Pptx, &file).image(part).unwrap(), half);
    // Neither another part of the file nor anything outside of it.
    for other in [FIRST, "ppt/media/image9.png", "../../etc/passwd", ""] {
        assert_eq!(document.image(other).unwrap_err().0, missing, "{other}");
    }
}

#[test]
fn a_presentation_reads_as_shapes() {
    let found = model(&show());
    assert_eq!((found.width, found.height), (9_144_000, 6_858_000));
    let layouts: Vec<&str> = found.layouts.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(layouts, ["Title only", "Title and content"]);
    let first = &found.slides[0];
    assert_eq!(
        (first.layout, first.notes, first.hidden),
        (Some(1), true, false)
    );
    let shapes: Vec<(u32, ShapeKind)> = first.shapes.iter().map(|s| (s.id, s.kind)).collect();
    assert_eq!(
        shapes,
        [
            (2, ShapeKind::Shape),
            (3, ShapeKind::Shape),
            (10, ShapeKind::Shape),
            (20, ShapeKind::Group),
            (21, ShapeKind::Shape),
            (30, ShapeKind::Table),
            (40, ShapeKind::Picture),
        ]
    );
    // Neither slide nor layout says where these are, but the master does.
    assert_eq!(first.shapes[0].geometry, Some(place(TITLE_PLACE)));
    assert_eq!(first.shapes[1].geometry, Some(place(BODY_PLACE)));
    assert!(first.shapes[0].inherited && !first.shapes[2].inherited);
    assert!(first.shapes[4].grouped);
    let blue = Paint::Solid {
        color: "3366CC".into(),
    };
    assert_eq!(first.shapes[2].fill, Some(blue));
    // Text addresses are those of the outline.
    assert_eq!(first.shapes[5].text, Some(4));
    assert_eq!(first.shapes[5].paragraphs[1].text, "South");
    assert_eq!(first.shapes[1].paragraphs[0].level, 1);
}

#[test]
fn slides_are_reordered_with_their_sections() {
    let before = show();
    let shift = |from, to| SlideEdit::MoveSlide { seen: 3, from, to };
    for (from, to, order, ids) in [
        (
            0,
            2,
            ["Second", "Third", "Ridgeline review"],
            [257, 258, 256],
        ),
        (
            2,
            0,
            ["Third", "Ridgeline review", "Second"],
            [258, 256, 257],
        ),
        (
            1,
            0,
            ["Second", "Ridgeline review", "Third"],
            [257, 256, 258],
        ),
    ] {
        let after = done(&before, shift(from, to)).unwrap();
        assert_eq!(titles(&after), order);
        assert_eq!(differing(&before, &after), [MAIN_PART]);
        // The sections list the slides in the same order.
        let xml = part(&after, MAIN_PART);
        let at = ids.map(|id| xml.find(&format!("<p14:sldId id=\"{id}\"/>")).unwrap());
        assert!(at.is_sorted(), "{from} to {to}");
    }
    assert_eq!(done(&before, shift(1, 1)).unwrap(), before);
    assert_eq!(done(&before, shift(0, 3)), Err("no such slide"));
    let stale = SlideEdit::MoveSlide {
        seen: 4,
        from: 0,
        to: 1,
    };
    assert_eq!(
        done(&before, stale),
        Err("the slides changed since they were read")
    );
}

#[test]
fn a_new_slide_has_its_layouts_placeholders() {
    let before = show();
    let add = |at, layout| SlideEdit::AddSlide {
        seen: 3,
        at,
        layout,
    };
    let edit = Edit::SlideStructure(add(1, 1));
    let made = apply(Format::Pptx, &before, &[edit]).unwrap();
    assert_eq!(
        made.added,
        ["ppt/slides/slide4.xml", "ppt/slides/_rels/slide4.xml.rels"]
    );
    assert_eq!(
        made.changed,
        [
            "[Content_Types].xml",
            "ppt/_rels/presentation.xml.rels",
            MAIN_PART
        ]
    );
    let slide = &model(&made.bytes).slides[1];
    let names: Vec<&str> = slide.shapes.iter().map(|s| s.name.as_str()).collect();
    // The slide number isn't shown until it is put there.
    assert_eq!(names, ["Title", "Content"]);
    assert_eq!(slide.shapes[1].geometry, Some(place(BODY_PLACE)));
    let xml = part(&made.bytes, MAIN_PART);
    let number = &open(Format::Pptx, &made.bytes).ids().unwrap()[1].number;
    let listed = format!("<p14:sldId id=\"256\"/><p14:sldId id=\"{number}\"/>");
    assert!(xml.contains(&listed));
    // Text goes straight in.
    let typed = Edit::Slide {
        slide: 1,
        shape: 0,
        paragraph: 0,
        change: change("", 0, 0, "New & old"),
    };
    let typed = apply(Format::Pptx, &made.bytes, &[typed]).unwrap().bytes;
    assert_eq!(titles(&typed)[1], "New & old");
    for at in [0, 3] {
        let after = done(&before, add(at, 0)).unwrap();
        assert_eq!(titles(&after)[at], "");
    }
    assert_eq!(done(&before, add(4, 0)), Err("no such slide"));
    assert_eq!(done(&before, add(0, 2)), Err("no such layout"));
}

#[test]
fn a_copy_has_notes_of_its_own_and_shares_its_picture() {
    let before = show();
    let copy = |slide| SlideEdit::DuplicateSlide { seen: 3, slide };
    let after = done(&before, copy(0)).unwrap();
    assert_eq!(
        titles(&after),
        ["Ridgeline review", "Ridgeline review", "Second", "Third"]
    );
    assert_eq!(part(&after, "ppt/slides/slide4.xml"), part(&before, FIRST));
    let links = part(&after, "ppt/slides/_rels/slide4.xml.rels");
    assert!(links.contains("Target=\"/ppt/notesSlides/notesSlide2.xml\""));
    assert!(links.contains("Target=\"../media/image1.png\""));
    let back = part(&after, "ppt/notesSlides/_rels/notesSlide2.xml.rels");
    assert!(back.contains("Target=\"/ppt/slides/slide4.xml\""));
    // A change to one leaves the other alone.
    let edit = Edit::Slide {
        slide: 1,
        shape: 0,
        paragraph: 0,
        change: change("Ridgeline review", 0, 9, "Valley"),
    };
    let edited = apply(Format::Pptx, &after, &[edit]).unwrap().bytes;
    assert_eq!(titles(&edited)[..2], ["Ridgeline review", "Valley review"]);
}

#[test]
fn a_slide_goes_with_its_notes_and_nothing_else() {
    let before = show();
    let remove = |seen, slide| SlideEdit::RemoveSlide { seen, slide };
    let edit = Edit::SlideStructure(remove(3, 0));
    let made = apply(Format::Pptx, &before, &[edit]).unwrap();
    assert_eq!(titles(&made.bytes), ["Second", "Third"]);
    let mut removed = made.removed.clone();
    removed.sort_unstable();
    assert_eq!(
        removed,
        [
            "ppt/notesSlides/_rels/notesSlide1.xml.rels",
            "ppt/notesSlides/notesSlide1.xml",
            "ppt/slides/_rels/slide1.xml.rels",
            FIRST,
        ]
    );
    let types = part(&made.bytes, "[Content_Types].xml");
    assert!(!types.contains("slide1.xml\"") && types.contains("slide2.xml"));
    assert!(!part(&made.bytes, MAIN_PART).contains("256"));
    let one = done(&made.bytes, remove(2, 0)).unwrap();
    assert_eq!(
        done(&one, remove(1, 0)),
        Err("the only slide can't be removed")
    );
}

/// The show with one part's text changed.
fn with(name: &str, from: &str, to: &str) -> Vec<u8> {
    changed(name, |text| {
        assert!(text.contains(from), "{from}");
        text.replacen(from, to, 1)
    })
}

/// The presentation with one part written otherwise.
fn changed(name: &str, change: impl FnOnce(String) -> String) -> Vec<u8> {
    let mut parts = unzip(&show());
    let found = parts.iter_mut().find(|p| p.0 == name).unwrap();
    let text = String::from_utf8(found.1.clone()).unwrap();
    found.1 = change(text).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    fixtures::zip(&parts)
}

#[test]
fn what_other_things_need_of_a_slide_is_kept() {
    let links = "ppt/slides/_rels/slide2.xml.rels";
    let more = format!(
        "<Relationship Id=\"rId9\" Type=\"{}/slide\" Target=\"slide1.xml\"/></Relationships>",
        fixtures::LINK
    );
    let linked = with(links, "</Relationships>", &more);
    let remove = |slide| SlideEdit::RemoveSlide { seen: 3, slide };
    assert_eq!(
        done(&linked, remove(0)),
        Err("another slide links to that one")
    );
    let shown = "<p:custShowLst><p:custShow name=\"a\" id=\"0\"><p:sldLst><p:sld r:id=\"rId3\"/>\
                 </p:sldLst></p:custShow></p:custShowLst><p:extLst>";
    let shown = with(MAIN_PART, "<p:extLst>", shown);
    assert_eq!(
        done(&shown, remove(1)),
        Err("a custom show uses that slide")
    );
    assert!(done(&shown, remove(2)).is_ok());
    let chart = more.replace("/slide\"", "/chart\"");
    let charted = with(links, "</Relationships>", &chart);
    let copy = SlideEdit::DuplicateSlide { seen: 3, slide: 1 };
    let why = "the slide holds a chart, comment or object that can't be copied yet";
    assert_eq!(done(&charted, copy.clone()), Err(why));
    let lock = "<p:modifyVerifier/><p:extLst>";
    let locked = with(MAIN_PART, "<p:extLst>", lock);
    assert_eq!(done(&locked, copy), Err("the presentation is protected"));
}

/// What is left of a slide that went, or names one that never was, isn't about the next.
#[test]
fn a_new_slide_takes_nothing_over() {
    let add = SlideEdit::AddSlide {
        seen: 3,
        at: 3,
        layout: 0,
    };
    let last = |bytes: &[u8]| model(bytes).slides.pop().unwrap();
    // Relationships without their slide, which has another layout and notes.
    let mut parts = unzip(&show());
    let links = parts.iter().find(|p| p.0.ends_with("slide1.xml.rels"));
    let links = links.unwrap().1.clone();
    parts.push(("ppt/slides/_rels/slide4.xml.rels".into(), links));
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    let after = done(&fixtures::zip(&parts), add.clone()).unwrap();
    assert_eq!((last(&after).layout, last(&after).notes), (Some(0), false));
    let ids = open(Format::Pptx, &after).ids().unwrap();
    let number: u32 = ids[3].number.parse().unwrap();
    assert!(number >= 256 && ids.iter().filter(|id| id.is(&ids[3])).count() == 1);
    part(&after, "ppt/slides/slide5.xml");
    // A type without its part.
    let typed = "<Override PartName=\"/ppt/slides/Slide4.xml\" ContentType=\"a/b\"/></Types>";
    let typed = with("[Content_Types].xml", "</Types>", typed);
    part(&done(&typed, add.clone()).unwrap(), "ppt/slides/slide5.xml");
    // A slide in a section and a relationship in a show, both of which are gone.
    let listed = with(
        MAIN_PART,
        "<p14:sldId id=\"258\"/>",
        "<p14:sldId id=\"258\"/><p14:sldId id=\"259\"/>",
    );
    let after = done(&listed, add.clone()).unwrap();
    assert_eq!(part(&after, MAIN_PART).matches("id=\"259\"").count(), 1);
    let shown = "<p:custShowLst><p:custShow name=\"a\" id=\"0\"><p:sldLst><p:sld r:id=\"rId6\"/>\
                 </p:sldLst></p:custShow></p:custShowLst><p:extLst>";
    let after = done(&with(MAIN_PART, "<p:extLst>", shown), add).unwrap();
    let links = part(&after, "ppt/_rels/presentation.xml.rels");
    assert!(links.contains("rId7") && !links.contains("rId6"));
}

/// Taking one away would take the other as well.
#[test]
fn two_relationships_with_one_id_are_refused() {
    let again = format!(
        "<Relationship Id=\"rId5\" Type=\"{}/theme\" Target=\"theme/theme1.xml\"/></Relationships>",
        fixtures::LINK
    );
    let links = "ppt/_rels/presentation.xml.rels";
    let twice = with(links, "</Relationships>", &again);
    let remove = SlideEdit::RemoveSlide { seen: 3, slide: 0 };
    let why = "two relationships in the file have the same ID";
    assert_eq!(done(&twice, remove), Err(why));
}

fn put(shape: u32, seen: Option<Geometry>, geometry: Geometry) -> SlideEdit {
    SlideEdit::PlaceShape {
        slide: 0,
        shape,
        seen,
        geometry,
    }
}

#[test]
fn shapes_are_moved_resized_and_turned() {
    let before = show();
    let turned = Geometry {
        rotation: 5_400_000,
        flip_horizontal: true,
        ..place([1, 2, 3, 4])
    };
    let after = done(&before, put(10, Some(place(BOX)), turned)).unwrap();
    assert_eq!(differing(&before, &after), [FIRST]);
    let made = "<a:xfrm rot=\"5400000\" flipH=\"1\"><a:off x=\"1\" y=\"2\"/><a:ext cx=\"3\" cy=\"4\"/>\
                </a:xfrm><a:prstGeom";
    assert!(part(&after, FIRST).contains(made));
    // A placeholder gets a place of its own.
    let seen = Some(place(TITLE_PLACE));
    let after = done(&before, put(2, seen, place([5, 6, 7, 8]))).unwrap();
    assert!(!model(&after).slides[0].shapes[0].inherited);
    // A group keeps the space its shapes are measured in.
    let seen = Some(place([6_000_000, 3_000_000, 2_000_000, 1_000_000]));
    let after = done(&before, put(20, seen, place([1, 1, 4_000_000, 2_000_000]))).unwrap();
    assert!(part(&after, FIRST).contains("<a:chExt cx=\"2000000\" cy=\"1000000\"/></a:xfrm>"));
    let seen = Some(place([500_000, 4_500_000, 4_000_000, 370_840]));
    let table = done(&before, put(30, seen, place([9, 9, 4_000_000, 370_840]))).unwrap();
    assert!(part(&table, FIRST).contains("<p:xfrm><a:off x=\"9\" y=\"9\"/>"));
}

#[test]
fn a_shape_that_cannot_go_there_is_refused() {
    let before = show();
    let seen = Some(place(BOX));
    let refused = |edit| done(&before, edit).unwrap_err();
    assert_eq!(
        refused(put(10, None, place([1, 1, 1, 1]))),
        "the shape moved since it was read"
    );
    assert_eq!(refused(put(99, seen, place(BOX))), "no such shape");
    let far = "the shape would be too large or too far away";
    assert_eq!(refused(put(10, seen, place([0, 0, -1, 1]))), far);
    assert_eq!(refused(put(10, seen, place([i64::MAX, 0, 1, 1]))), far);
    let inside = Some(place([0, 0, 1_000_000, 1_000_000]));
    assert_eq!(
        refused(put(21, inside, place(BOX))),
        "the shape is part of a group"
    );
    let table = Some(place([500_000, 4_500_000, 4_000_000, 370_840]));
    assert_eq!(
        refused(put(30, table, place(BOX))),
        "a table is as large as its rows and columns"
    );
    // The picture may be moved, not resized.
    let picture = place([6_000_000, 500_000, 1_000_000, 1_000_000]);
    let larger = Geometry {
        width: 5,
        ..picture
    };
    assert_eq!(
        refused(put(40, Some(picture), larger)),
        "the shape is locked"
    );
    let moved = Geometry { x: 5, ..picture };
    assert!(done(&before, put(40, Some(picture), moved)).is_ok());
    let twice = with(FIRST, "<p:cNvPr id=\"3\"", "<p:cNvPr id=\"10\"");
    let found = done(&twice, put(10, seen, place(BOX)));
    assert_eq!(found, Err("two shapes share that ID"));
}

#[test]
fn a_shape_is_filled_and_outlined() {
    let before = show();
    let style = |shape, fill, line| SlideEdit::StyleShape {
        slide: 0,
        shape,
        fill,
        line,
    };
    let red = || Paint::Solid {
        color: "cc0000".into(),
    };
    let line = |paint, width| Some(Line { paint, width });
    let after = done(
        &before,
        style(10, Some(red()), line(Some(red()), Some(25_400))),
    )
    .unwrap();
    let wanted = "</a:prstGeom><a:solidFill><a:srgbClr val=\"CC0000\"/></a:solidFill>\
                  <a:ln w=\"25400\"><a:solidFill><a:srgbClr val=\"CC0000\"/></a:solidFill></a:ln></p:spPr>";
    assert!(part(&after, FIRST).contains(wanted));
    // What isn't stated stays.
    let after = done(
        &after,
        style(10, Some(Paint::None), line(None, Some(12_700))),
    )
    .unwrap();
    let shape = &model(&after).slides[0].shapes[2];
    assert_eq!(shape.fill, Some(Paint::None));
    assert_eq!(shape.line.width, Some(12_700));
    assert!(shape.line.paint.is_some());
    let kind = "that kind of shape can't be painted so";
    assert_eq!(done(&before, style(40, Some(red()), None)), Err(kind));
    assert!(done(&before, style(40, None, line(None, Some(1)))).is_ok());
    let bad = Paint::Solid { color: "0".into() };
    let why = "the colour isn't six hexadecimal digits";
    assert_eq!(done(&before, style(10, Some(bad), None)), Err(why));
}

fn body_text() -> String {
    format!("{BODY}\nnext year")
}

#[test]
fn text_is_formatted_across_a_line_break() {
    let before = show();
    let format = TextFormat {
        bold: Some(true),
        underline: Some(false),
        size: Some(48),
        color: Some("00aa00".into()),
        font: Some("Serif".into()),
        ..TextFormat::default()
    };
    let edit = |clear, format| SlideEdit::FormatText {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: body_text(),
        start: 10,
        end: 20,
        format,
        clear,
    };
    let after = done(&before, edit(false, format)).unwrap();
    let xml = part(&after, FIRST);
    let wanted = "<a:r><a:rPr lang=\"en-US\" b=\"1\" u=\"none\" sz=\"2400\"><a:solidFill>\
                  <a:srgbClr val=\"00AA00\"/></a:solidFill><a:latin typeface=\"Serif\"/></a:rPr>\
                  <a:t>costs</a:t></a:r><a:br/>";
    assert!(xml.contains(wanted), "{xml}");
    let runs = model(&after).slides[0].shapes[1].paragraphs[0].runs.clone();
    let strong: Vec<(usize, usize)> = runs
        .iter()
        .filter(|r| r.format.bold == Some(true))
        .map(|r| (r.start, r.end))
        .collect();
    assert_eq!(strong, [(10, 15), (16, 20)]);
    let after = done(&after, edit(true, TextFormat::default())).unwrap();
    let runs = &model(&after).slides[0].shapes[1].paragraphs[0].runs;
    assert_eq!(runs.len(), 1);
}

#[test]
fn a_paragraph_is_aligned_indented_and_listed() {
    let before = show();
    let look = |align, level, list, no_list| SlideEdit::FormatParagraph {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: body_text(),
        align,
        level,
        list,
        no_list,
    };
    let edit = look(Some(Align::Right), Some(2), Some(ListKind::Number), false);
    let after = done(&before, edit).unwrap();
    let wanted = "<a:pPr algn=\"r\" lvl=\"2\" marL=\"342900\" indent=\"-342900\">\
                  <a:buAutoNum type=\"arabicPeriod\"/></a:pPr>";
    assert!(part(&after, FIRST).contains(wanted));
    let after = done(&after, look(None, None, None, true)).unwrap();
    assert!(part(&after, FIRST).contains("<a:buNone/>"));
    assert_eq!(model(&after).slides[0].shapes[1].paragraphs[0].list, None);
    let deep = done(&before, look(None, Some(9), None, false));
    assert_eq!(deep, Err("text can be indented eight levels"));
}

#[test]
fn paragraphs_are_split_and_joined() {
    let before = show();
    let split = |seen: &str, at| SlideEdit::SplitParagraph {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: seen.into(),
        at,
    };
    let join = |paragraph, seen: &str| SlideEdit::JoinParagraphs {
        slide: 0,
        text: 1,
        paragraph,
        seen: seen.into(),
    };
    let texts = |bytes: &[u8]| -> Vec<String> {
        let found = model(bytes).slides.remove(0).shapes.remove(1);
        found.paragraphs.into_iter().map(|p| p.text).collect()
    };
    let whole = body_text();
    for (at, first, second) in [
        (5, "Sites", " and costs\nnext year"),
        (0, "", whole.as_str()),
        (15, BODY, "\nnext year"),
        (16, "Sites and costs\n", "next year"),
        (25, whole.as_str(), ""),
    ] {
        let after = done(&before, split(&whole, at)).unwrap();
        assert_eq!(texts(&after), [first, second], "{at}");
        let joined = done(&after, join(0, first)).unwrap();
        assert_eq!(texts(&joined), [whole.as_str()], "{at}");
        // Where nothing was cut, joining gives the very text back.
        if at != 5 {
            assert_eq!(part(&joined, FIRST), part(&before, FIRST), "{at}");
        }
    }
    let alone = "no paragraph follows that one directly";
    assert_eq!(done(&before, join(0, &whole)), Err(alone));
    // Two cells of a table stay apart.
    let cells = SlideEdit::JoinParagraphs {
        slide: 0,
        text: 4,
        paragraph: 0,
        seen: "North".into(),
    };
    assert_eq!(done(&before, cells), Err(alone));
}

/// As the Open XML SDK writes a part made from nothing: each element declares
/// the prefix it uses, and the root none.
#[test]
fn prefixes_declared_where_they_are_used_are_enough() {
    let a = format!(" xmlns:a=\"{}\"", fixtures::deck::A);
    let before = changed(FIRST, |text| {
        let text = text.replacen(&a, "", 1);
        let mut pieces = text.split("<a:");
        let mut made = pieces.next().unwrap().to_owned();
        for piece in pieces {
            let end = piece.find([' ', '/', '>']).unwrap();
            made += &format!("<a:{}{a}{}", &piece[..end], &piece[end..]);
        }
        made
    });
    let red = Paint::Solid {
        color: "CC0000".into(),
    };
    let split = SlideEdit::SplitParagraph {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: body_text(),
        at: 5,
    };
    let after = done(&before, split).unwrap();
    let join = SlideEdit::JoinParagraphs {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: "Sites".into(),
    };
    done(&after, join).unwrap();
    let style = SlideEdit::StyleShape {
        slide: 0,
        shape: 10,
        fill: Some(red.clone()),
        line: Some(Line {
            paint: Some(red.clone()),
            width: Some(12_700),
        }),
    };
    let after = done(&before, style).unwrap();
    assert_eq!(model(&after).slides[0].shapes[2].fill, Some(red));
    done(&before, put(10, Some(place(BOX)), place([1, 2, 3, 4]))).unwrap();
    // This one had no place of its own to put the new one in.
    let seen = Some(place(TITLE_PLACE));
    done(&before, put(2, seen, place([5, 6, 7, 8]))).unwrap();

    let r = format!(" xmlns:r=\"{}\"", fixtures::LINK);
    let before = changed(MAIN_PART, |text| {
        let text = text.replacen(&r, "", 1);
        text.replace(" r:id=", &format!("{r} r:id="))
    });
    let copy = SlideEdit::DuplicateSlide { seen: 3, slide: 0 };
    assert_eq!(model(&done(&before, copy).unwrap()).slides.len(), 4);
}

#[test]
fn a_paragraph_out_of_order_is_refused_for_that() {
    let end = "<a:endParaRPr lang=\"en-US\" sz=\"2400\"/>";
    let late = with(FIRST, end, &format!("{end}<a:r><a:t>x</a:t></a:r>"));
    let split = SlideEdit::SplitParagraph {
        slide: 0,
        text: 1,
        paragraph: 0,
        seen: body_text() + "x",
        at: 5,
    };
    let why = "the paragraph's markup is out of order";
    assert_eq!(done(&late, split), Err(why));
}
