//! Letters whose font isn't in the file. `AULORA_FALLBACK` names the font for Chinese, Japanese
//! and Korean, and `AULORA_LETTERS` the one for other letters.
use aulora_pdf_pages::{Fault, Pages, Setup};

mod common;
use common::{all, page_with, setup, synthetic::report};

/// Japanese whose font isn't in the file.
#[test]
fn missing_letters_of_the_far_east_come_from_one_font() {
    let Some(setup) = setup() else { return };
    let Some(font) = std::env::var_os("AULORA_FALLBACK") else {
        assert!(
            std::env::var_os("CI").is_none(),
            "AULORA_FALLBACK isn't set"
        );
        return;
    };
    let info = "<< /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >>";
    let more = [
        "<< /Type /Font /Subtype /Type0 /BaseFont /MS-Gothic /Encoding /Identity-H
            /DescendantFonts [6 0 R] >>"
            .to_owned(),
        format!(
            "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /MS-Gothic /CIDSystemInfo {info}
                /FontDescriptor 7 0 R /DW 1000 >>"
        ),
        "<< /Type /FontDescriptor /FontName /MS-Gothic /Flags 4 /FontBBox [0 -200 1000 900]
            /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 >>"
            .to_owned(),
    ];
    // Two letters of the hiragana, which have the numbers 843 and 845 there. PDFium leaves a
    // letter without a shape out of the text if it is all that a piece of text has.
    let file = page_with(
        "",
        "/Resources << /Font << /F1 5 0 R >> >>",
        "BT /F1 40 Tf 10 20 Td <034B034D> Tj ET",
        &more,
    );
    let dark = |setup: &Setup| {
        let mut pages = Pages::open(setup, &file, None).unwrap();
        let tile = pages.tile(0, 1.0, all(pages.sizes()[0], 1.0)).unwrap();
        let text = pages.text(0).unwrap();
        assert_eq!(text.text.trim(), "\u{3042}\u{3044}");
        let (pixels, _) = tile.pixels.as_chunks::<4>();
        let dark = pixels.iter().filter(|it| it[0] < 128).count();
        assert_eq!(text.missing, dark == 0, "it is said if there is a hole");
        dark
    };
    assert_eq!(dark(&setup), 0, "without it there is a hole");
    let with = Setup {
        fallback: Some(font.into()),
        ..setup.clone()
    };
    assert!(dark(&with) > 200, "{}", dark(&with));
    // One that is named and isn't there is a mistake that shows.
    let missing = Setup {
        fallback: Some("/nowhere/font.ttf".into()),
        ..setup
    };
    let found = Pages::open(&missing, &file, None).map(drop);
    assert!(matches!(found, Err(Fault::Broken(_))), "{found:?}");
}

/// Two letters whose font isn't in the file: as Windows programs write them today.
fn two_letters(letters: &str) -> Vec<u8> {
    let codes: String = letters
        .encode_utf16()
        .zip(1..)
        .map(|(unit, code)| format!("<{code:04X}> <{unit:04X}>\n"))
        .collect();
    let names = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap
/CMapName /Letters def /CMapType 2 def
1 begincodespacerange <0000> <FFFF> endcodespacerange
2 beginbfchar\n{codes}endbfchar
endcmap end end"
    );
    let info = "<< /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>";
    let more = [
        "<< /Type /Font /Subtype /Type0 /BaseFont /Arial /Encoding /Identity-H
            /DescendantFonts [6 0 R] /ToUnicode 8 0 R >>"
            .to_owned(),
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Arial /CIDSystemInfo {info}
                /FontDescriptor 7 0 R /DW 600 >>"
        ),
        "<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [-600 -300 2000 1000]
            /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 >>"
            .to_owned(),
        format!("<< /Length {} >>\nstream\n{names}\nendstream", names.len()),
    ];
    page_with(
        "",
        "/Resources << /Font << /F1 5 0 R >> >>",
        "BT /F1 40 Tf 10 20 Td <00010002> Tj ET",
        &more,
    )
}

/// Cyrillic by the names of its letters, as older programs write it.
fn named_letters() -> Vec<u8> {
    let more = [
        "<< /Type /Font /Subtype /TrueType /BaseFont /Arial /FirstChar 192 /LastChar 193
            /Widths [700 600] /FontDescriptor 6 0 R /Encoding << /Type /Encoding
            /BaseEncoding /WinAnsiEncoding /Differences [192 /afii10017 /afii10018] >> >>"
            .to_owned(),
        "<< /Type /FontDescriptor /FontName /Arial /Flags 32 /FontBBox [-600 -300 2000 1000]
            /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 >>"
            .to_owned(),
    ];
    page_with(
        "",
        "/Resources << /Font << /F1 5 0 R >> >>",
        "BT /F1 40 Tf 10 20 Td <C0C1> Tj ET",
        &more,
    )
}

#[test]
fn letters_that_a_font_lacks_come_from_another() {
    let Some(setup) = setup() else { return };
    let Some(font) = std::env::var_os("AULORA_LETTERS") else {
        assert!(std::env::var_os("CI").is_none(), "AULORA_LETTERS isn't set");
        return;
    };
    let with = Setup {
        letters: Some(font.into()),
        ..setup.clone()
    };
    let sorted = |text: &str| {
        let mut letters: Vec<char> = text.trim().chars().collect();
        // Hebrew and Arabic are read from the other side.
        letters.sort_unstable();
        letters
    };
    let dark = |setup: &Setup, script: &str, letters: &str, file: &[u8]| {
        let mut pages = Pages::open(setup, file, None).unwrap();
        // The text first or the picture first: neither may depend on the other.
        let tile = pages.tile(0, 1.0, all(pages.sizes()[0], 1.0)).unwrap();
        let text = pages.text(0).unwrap();
        assert_eq!(sorted(&text.text), sorted(letters), "{script}");
        let (pixels, _) = tile.pixels.as_chunks::<4>();
        let dark = pixels.iter().filter(|it| it[0] < 128).count();
        assert_eq!(
            text.missing,
            dark == 0,
            "{script}: it is said if there is a hole"
        );
        let mut pages = Pages::open(setup, file, None).unwrap();
        assert_eq!(pages.text(0).unwrap(), text, "{script}");
        dark
    };
    for (script, letters, file) in [
        ("Greek", "\u{3bb}\u{3c8}", two_letters("\u{3bb}\u{3c8}")),
        ("Cyrillic", "\u{416}\u{44f}", two_letters("\u{416}\u{44f}")),
        ("Hebrew", "\u{5e9}\u{5dc}", two_letters("\u{5e9}\u{5dc}")),
        ("Cyrillic by name", "\u{410}\u{411}", named_letters()),
    ] {
        assert_eq!(dark(&setup, script, letters, &file), 0, "{script}");
        let shown = dark(&with, script, letters, &file);
        assert!(shown > 100, "{script}: {shown}");
    }
    // PDFium doesn't join letters, and Arabic ones that stand alone are wrong. So there is no
    // font for them, and it is said.
    let letters = "\u{628}\u{64a}";
    assert_eq!(dark(&with, "Arabic", letters, &two_letters(letters)), 0);
}

#[test]
fn a_page_without_holes_looks_the_same_with_more_fonts() {
    let Some(setup) = setup() else { return };
    let Some(font) = std::env::var_os("AULORA_LETTERS") else {
        assert!(std::env::var_os("CI").is_none(), "AULORA_LETTERS isn't set");
        return;
    };
    let with = Setup {
        letters: Some(font.into()),
        ..setup.clone()
    };
    let [without, with] = [&setup, &with].map(|setup| {
        let mut pages = Pages::open(setup, &report(1), None).unwrap();
        pages
            .tile(0, 1.0, all(pages.sizes()[0], 1.0))
            .unwrap()
            .pixels
    });
    assert!(without == with, "Latin text has changed");
}

#[test]
fn a_usual_page_has_no_holes() {
    let Some(setup) = setup() else { return };
    let mut pages = Pages::open(&setup, &report(1), None).unwrap();
    assert!(!pages.text(0).unwrap().missing);
}
