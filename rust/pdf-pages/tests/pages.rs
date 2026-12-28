//! The process with the real PDFium. `AULORA_PDFIUM` names its library, and `AULORA_FALLBACK`
//! the font for Chinese, Japanese and Korean.
use aulora_pdf_pages::{Area, Fault, Limits, MOST_SIDE, Pages, Refusal, Setup, Size, Tile};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[path = "../src/damage.rs"]
mod damage;
#[path = "../src/synthetic.rs"]
mod synthetic;
use synthetic::{Dice, damaged, hostile, report, simple};

fn setup() -> Option<Setup> {
    let Some(library) = std::env::var_os("AULORA_PDFIUM") else {
        // CI always has it, so nothing passes there without having run.
        assert!(std::env::var_os("CI").is_none(), "AULORA_PDFIUM isn't set");
        eprintln!("skipped: AULORA_PDFIUM isn't set");
        return None;
    };
    Some(Setup {
        worker: env!("CARGO_BIN_EXE_aulora-pdf-worker").into(),
        argument: None,
        library: library.into(),
        fallback: None,
        limits: Limits::default(),
    })
}

fn all(size: Size, scale: f32) -> Area {
    Area {
        x: 0,
        y: 0,
        width: (size.width * scale) as u32,
        height: (size.height * scale) as u32,
    }
}

/// Blue, green and red.
fn pixel(tile: &Tile, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * tile.width + x) * 4) as usize;
    assert_eq!(tile.pixels[at + 3], 255, "transparent");
    [tile.pixels[at], tile.pixels[at + 1], tile.pixels[at + 2]]
}

const RED: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

#[test]
fn a_page_and_its_tiles_show_the_same() {
    let Some(setup) = setup() else { return };
    let mut pages = Pages::open(&setup, &simple(""), None).unwrap();
    let size = Size {
        width: 200.0,
        height: 100.0,
    };
    assert_eq!(pages.sizes(), [size]);
    let whole = pages.tile(0, 2.0, all(size, 2.0)).unwrap();
    assert_eq!(pixel(&whole, 50, 50), RED);
    assert_eq!(pixel(&whole, 150, 50), WHITE);
    assert_eq!(pixel(&whole, 50, 150), WHITE);
    // Put together from tiles it is the same picture, without a seam.
    for (x, y) in [(0, 0), (150, 0), (0, 75), (150, 75)] {
        let area = Area {
            x,
            y,
            width: 150,
            height: 75,
        };
        let tile = pages.tile(0, 2.0, area).unwrap();
        for row in 0..75 {
            let line = |tile: &Tile, x: u32, y: u32| {
                let at = ((y * tile.width + x) * 4) as usize;
                tile.pixels[at..at + 600].to_vec()
            };
            let (left, top) = (x as u32, y as u32 + row);
            assert_eq!(
                line(&tile, 0, row),
                line(&whole, left, top),
                "{x} {y} {row}"
            );
        }
    }
    // Past the page there is white.
    let beyond = Area {
        x: -10,
        y: 390,
        width: 20,
        height: 20,
    };
    let beyond = pages.tile(0, 2.0, beyond).unwrap();
    assert!(beyond.pixels.iter().all(|byte| *byte == 255));
}

#[test]
fn a_letter_is_where_the_page_shows_it() {
    let Some(setup) = setup() else { return };
    // As it is, turned, and cut to its right half.
    for (entries, width, height) in [
        ("", 200.0, 100.0),
        ("/Rotate 90", 100.0, 200.0),
        ("/Rotate 180", 200.0, 100.0),
        ("/CropBox [90 0 200 100]", 110.0, 100.0),
    ] {
        let mut pages = Pages::open(&setup, &simple(entries), None).unwrap();
        let size = pages.sizes()[0];
        assert_eq!((size.width, size.height), (width, height), "{entries}");
        let text = pages.text(0).unwrap();
        assert_eq!(text.text.trim_end(), "Hi you", "{entries}");
        assert!(text.complete);
        let scale = 4.0;
        let whole = pages.tile(0, scale, all(size, scale)).unwrap();
        let [left, top, right, bottom] = text.boxes[0];
        assert!(left < right && top < bottom, "{:?}", text.boxes[0]);
        let dark = |x: u32, y: u32| pixel(&whole, x, y).iter().all(|part| *part < 100);
        let (across, down) = (
            (left * scale) as u32..(right * scale) as u32,
            (top * scale) as u32..(bottom * scale) as u32,
        );
        let ink = across.flat_map(|x| down.clone().map(move |y| (x, y)));
        assert!(ink.filter(|(x, y)| dark(*x, *y)).count() > 50, "{entries}");
    }
}

#[test]
fn what_cannot_be_answered_is_refused_and_the_file_stays_open() {
    let Some(setup) = setup() else { return };
    let mut pages = Pages::open(&setup, &simple(""), None).unwrap();
    let area = |width, height| Area {
        x: 0,
        y: 0,
        width,
        height,
    };
    for (page, scale, area, why) in [
        (1, 1.0, area(9, 9), Refusal::NoSuchPage),
        (u32::MAX, 1.0, area(9, 9), Refusal::NoSuchPage),
        (0, 1.0, area(0, 9), Refusal::TooLarge),
        (0, 1.0, area(9, MOST_SIDE + 1), Refusal::TooLarge),
        (0, 0.0, area(9, 9), Refusal::TooLarge),
        (0, -1.0, area(9, 9), Refusal::TooLarge),
        (0, 1e9, area(9, 9), Refusal::TooLarge),
    ] {
        let found = pages.tile(page, scale, area);
        assert!(
            matches!(found, Err(Fault::No(it)) if it == why),
            "{found:?}"
        );
    }
    assert!(pages.tile(0, 1.0, area(9, 9)).is_ok());
    let open = |bytes: &[u8]| Pages::open(&setup, bytes, None).map(drop);
    for bytes in [&b""[..], b"no PDF", b"%PDF-1.7\n"] {
        assert!(matches!(open(bytes), Err(Fault::No(Refusal::Damaged))));
    }
    let missing = Setup {
        library: setup.library.with_file_name("missing"),
        ..setup.clone()
    };
    let found = Pages::open(&missing, &simple(""), None).map(drop);
    assert!(matches!(found, Err(Fault::Broken(_))), "{found:?}");
}

#[test]
fn the_process_reaches_nothing_outside() {
    let Some(setup) = setup() else { return };
    let guard = Pages::open(&setup, &simple(""), None).unwrap().guard();
    assert!(guard.closed);
    assert_eq!(guard.memory, !cfg!(target_os = "macos"));
    assert_eq!(guard.ends, cfg!(target_os = "linux"));
    let private = Private::new();
    let held = setup.examine(&private.0, &setup.worker).unwrap();
    assert!(held.no_files, "it can read files");
    assert!(held.no_network, "it can connect");
    assert!(held.no_programs, "it can start programs");
}

/// A file as a person has them.
struct Private(PathBuf);

impl Private {
    fn new() -> Self {
        let name = format!("aulora-pdf-private-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, "synthetic").unwrap();
        Self(path)
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn whatever_a_file_does_the_app_goes_on() {
    let Some(mut setup) = setup() else { return };
    setup.limits = Limits {
        memory: 256,
        open: Duration::from_secs(10),
        answer: Duration::from_secs(3),
    };
    let small = Area {
        x: 0,
        y: 0,
        width: 200,
        height: 200,
    };
    for (name, bytes) in hostile() {
        let started = Instant::now();
        let mut memory = 0;
        let outcome = Pages::open(&setup, &bytes, None).and_then(|mut pages| {
            let done = pages.tile(0, 1.0, small).and_then(|_| pages.text(0));
            memory = pages.memory();
            done.map(drop)
        });
        // Two limits to open, two for the answers, and time to end a process.
        assert!(started.elapsed() < Duration::from_secs(30), "{name}");
        // macOS looks at it now and then, so it can be passed for a moment.
        let most = if cfg!(target_os = "macos") { 1024 } else { 384 };
        assert!(memory < most << 20, "{name}: {memory}");
        let odd = matches!(
            outcome,
            Err(Fault::Nonsense | Fault::Forbidden | Fault::Io(_))
        );
        assert!(!odd, "{name}: {outcome:?}");
    }
    assert!(Pages::open(&setup, &simple(""), None).is_ok());
}

#[test]
fn damage_anywhere_is_no_reason_for_a_forbidden_call() {
    let Some(setup) = setup() else { return };
    let (good, mut dice) = (report(2), Dice(0x5eed));
    for round in 0..60 {
        let bytes = damaged(&good, &mut dice);
        let outcome = Pages::open(&setup, &bytes, None).and_then(|mut pages| {
            let size = pages.sizes().first().copied().unwrap_or_default();
            pages.tile(0, 1.0, all(size, 1.0)).map(drop)
        });
        let odd = matches!(
            outcome,
            Err(Fault::Nonsense | Fault::Forbidden | Fault::Io(_))
        );
        assert!(!odd, "{round}: {outcome:?}");
    }
}

#[test]
fn a_process_that_takes_too_long_is_ended() {
    let Some(mut setup) = setup() else { return };
    let started = Instant::now();
    setup.limits.answer = Duration::ZERO;
    let mut pages = Pages::open(&setup, &report(1), None).unwrap();
    // Large enough that nobody draws it in no time.
    let area = Area {
        x: 0,
        y: 0,
        width: MOST_SIDE,
        height: MOST_SIDE,
    };
    assert!(matches!(pages.tile(0, 4.0, area), Err(Fault::TooSlow)));
    // It is gone, and says so at once.
    assert!(matches!(pages.tile(0, 4.0, area), Err(Fault::Ended)));
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[cfg(unix)]
#[test]
fn another_program_in_its_place_is_not_believed() {
    let setup = |worker: &str| Setup {
        worker: worker.into(),
        argument: None,
        library: "/nowhere".into(),
        fallback: None,
        limits: Limits::default(),
    };
    // This one sends every question back.
    let found = Pages::open(&setup("/bin/cat"), b"", None).map(drop);
    assert!(matches!(found, Err(Fault::Nonsense)), "{found:?}");
    let found = Pages::open(&setup("/nowhere"), b"", None).map(drop);
    assert!(matches!(found, Err(Fault::Io(_))), "{found:?}");
}

/// The process starts in another folder than the one that this test runs in.
#[cfg(unix)]
#[test]
fn a_relative_path_leads_to_the_process() {
    let Some(mut setup) = setup() else { return };
    let here = std::env::current_dir().unwrap();
    let mut path: PathBuf = here.components().skip(1).map(|_| "..").collect();
    path.push(setup.worker.strip_prefix("/").unwrap());
    assert!(path.is_relative());
    setup.worker = path;
    let pages = Pages::open(&setup, &simple(""), None).unwrap();
    assert_eq!(pages.sizes().len(), 1);
}

/// Damage reaches what is compressed, in every stream, and never a picture.
#[test]
fn damage_gets_inside_of_every_stream_but_a_picture() {
    use damage::{Kind, damaged as deep, parts};
    use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
    use std::io::{Read, Write};
    let packed = |text: &[u8]| {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(text).unwrap();
        encoder.finish().unwrap()
    };
    let stream = |entries: &str, data: &[u8]| {
        let head = format!("<< {entries} /Length {} >>\nstream\n", data.len());
        [head.as_bytes(), data, b"\nendstream"].concat()
    };
    let picture = [7u8; 500];
    let one = b"BT (one) Tj ET 12 34 l".repeat(20);
    let two = b"q 1 0 0 1 5 5 cm Q".repeat(20);
    let file = synthetic::pdf(&[
        stream("/Filter /FlateDecode", &packed(&one)),
        stream("/Subtype /Image /Filter /DCTDecode", &picture),
        stream("/Filter /FlateDecode", &packed(&two)),
    ]);
    let found = parts(&file);
    let kinds: Vec<Kind> = found.iter().map(|part| part.1).collect();
    let (plain, inside) = (Kind::Plain, Kind::Packed);
    let expected = [plain, inside, plain, Kind::Picture, plain, inside, plain];
    assert_eq!(kinds, expected);
    let whole: Vec<u8> = found
        .iter()
        .flat_map(|it| &file[it.0.clone()])
        .copied()
        .collect();
    assert_eq!(whole, file, "nothing is left out");

    let mut inner = 0;
    for number in 1..200 {
        let bad = deep(&file, &mut Dice(number));
        assert!(
            bad.windows(picture.len()).any(|it| it == picture),
            "the picture is damaged"
        );
        for (range, _) in parts(&bad).iter().filter(|part| part.1 == inside) {
            let mut text = Vec::new();
            let read = ZlibDecoder::new(&bad[range.clone()]).read_to_end(&mut text);
            inner += usize::from(read.is_ok() && text != one && text != two);
        }
    }
    assert!(inner > 50, "{inner}");
}

/// A page of 100 by 100 points with these entries, this content, and more objects from 5 on.
fn page_with(catalog: &str, entries: &str, content: &str, more: &[String]) -> Vec<u8> {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R {entries} >>"
        ),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
    ];
    objects.extend_from_slice(more);
    let objects: Vec<Vec<u8>> = objects.into_iter().map(String::into_bytes).collect();
    synthetic::pdf(&objects)
}

/// Whoever fills in a form wants others to see it.
#[test]
fn a_field_shows_what_was_filled_in() {
    let Some(setup) = setup() else { return };
    let look = "1 0 0 rg 0 0 40 40 re f";
    let field = |flags: u32| {
        let more = [
            format!(
                "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Mira) /F {flags}
                    /Rect [10 10 50 50] /AP << /N 6 0 R >> /P 3 0 R >>"
            ),
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 40 40] /Length {} >>
stream
{look}
endstream",
                look.len()
            ),
        ];
        let form = "/AcroForm << /Fields [5 0 R] >>";
        page_with(form, "/Annots [5 0 R]", "0 0 1 rg 60 60 20 20 re f", &more)
    };
    let mut pages = Pages::open(&setup, &field(4), None).unwrap();
    let tile = pages.tile(0, 1.0, all(pages.sizes()[0], 1.0)).unwrap();
    assert_eq!(pixel(&tile, 30, 70), [0, 0, 255], "the field, in red");
    assert_eq!(
        pixel(&tile, 70, 30),
        [255, 0, 0],
        "the page itself, in blue"
    );
    // The same place in a tile that begins elsewhere and is twice as large.
    let area = Area {
        x: 40,
        y: 120,
        width: 50,
        height: 50,
    };
    let tile = pages.tile(0, 2.0, area).unwrap();
    assert_eq!(pixel(&tile, 20, 20), [0, 0, 255]);
    // One that is hidden stays so.
    let mut pages = Pages::open(&setup, &field(2), None).unwrap();
    let tile = pages.tile(0, 1.0, all(pages.sizes()[0], 1.0)).unwrap();
    assert_eq!(pixel(&tile, 30, 70), [255; 3]);
}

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

/// What other programs show although the file doesn't say how it looks.
#[test]
fn fields_and_notes_without_a_look_of_their_own_are_drawn() {
    let Some(setup) = setup() else { return };
    let form = "/AcroForm << /Fields [5 0 R] /DR << /Font << /Helv << /Type /Font /Subtype /Type1
        /BaseFont /Helvetica >> >> >> /DA (/Helv 0 Tf 0 g) >>";
    let field = "/FT /Tx /T (name) /V (Mira) /DA (/Helv 20 Tf 0 g)";
    for (what, catalog, entries) in [
        ("a field", form, field),
        (
            "a highlight",
            "",
            "/C [1 0 0] /QuadPoints [10 50 90 50 10 10 90 10]",
        ),
        ("a circle", "", "/C [1 0 0] /BS << /W 4 >>"),
        ("a note", "", "/Contents (Look here) /Name /Comment"),
    ] {
        let kind = match what {
            "a field" => "Widget",
            "a highlight" => "Highlight",
            "a circle" => "Circle",
            _ => "Text",
        };
        let more = [format!(
            "<< /Type /Annot /Subtype /{kind} /F 4 /Rect [10 10 90 50] /P 3 0 R {entries} >>"
        )];
        let file = page_with(catalog, "/Annots [5 0 R]", "", &more);
        let mut pages = Pages::open(&setup, &file, None).unwrap();
        let tile = pages.tile(0, 1.0, all(pages.sizes()[0], 1.0)).unwrap();
        let (pixels, _) = tile.pixels.as_chunks::<4>();
        let marked = pixels.iter().filter(|it| **it != [255; 4]).count();
        assert!(marked > 20, "{what}: {marked}");
    }
}

/// Whoever searches, copies or listens gets what the fields say, where they stand.
#[test]
fn the_text_of_a_page_has_what_its_fields_say() {
    let Some(setup) = setup() else { return };
    let widget = |entries: &str| {
        format!("<< /Type /Annot /Subtype /Widget /P 3 0 R /DA (/F1 10 Tf 0 g) {entries} >>")
    };
    let tick = |name: &str, state: &str, place: &str| {
        widget(&format!(
            "/FT /Btn /T ({name}) /V /{state} /AS /{state} /F 4 /Rect [{place}]
                /AP << /N << /On 11 0 R /Off 11 0 R >> >>"
        ))
    };
    let more = [
        widget("/FT /Tx /T (name) /V (Mira) /F 4 /Rect [40 76 95 92]"),
        tick("yes", "On", "5 48 17 60"),
        tick("no", "Off", "60 48 72 60"),
        // A list to choose from, whose value isn't what it shows.
        widget(
            "/FT /Ch /Ff 131072 /T (land) /V (DE) /F 4 /Rect [5 20 60 35]
                /Opt [[(FR) (France)] [(DE) (Germany)]]",
        ),
        widget("/FT /Tx /T (hidden) /V (unseen) /F 2 /Rect [5 62 95 74]"),
        widget("/FT /Tx /Ff 8192 /T (code) /V (dots) /F 4 /Rect [5 62 95 74]"),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 12 12] /Length 0 >>
stream

endstream"
            .into(),
        // Typed on the page without a form.
        "<< /Type /Annot /Subtype /FreeText /P 3 0 R /F 4 /Rect [5 2 60 15] /Contents (Paid)
            /DA (/F1 10 Tf 0 g) >>"
            .into(),
    ];
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let file = page_with(
        "/AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R] >>",
        &format!(
            "/Resources << /Font << /F1 {font} >> >>
                /Annots [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 12 0 R]"
        ),
        "BT /F1 10 Tf 5 80 Td (Name) Tj 20 -30 Td (Yes) Tj ET",
        &more,
    );
    let mut pages = Pages::open(&setup, &file, None).unwrap();
    let text = pages.text(0).unwrap();
    let words: Vec<&str> = text.text.split_whitespace().collect();
    assert_eq!(
        words.join(" "),
        "Name Mira \u{2611} Yes \u{2610} Germany Paid"
    );
    assert!(text.complete);
    let first = text.text.chars().position(|letter| letter == 'M').unwrap();
    // From the top, and a quarter of the field.
    for (is, should) in text.boxes[first].iter().zip([40.0, 8.0, 53.75, 24.0]) {
        assert!((is - should).abs() < 0.1, "{:?}", text.boxes[first]);
    }
}

#[test]
fn a_usual_page_has_no_holes() {
    let Some(setup) = setup() else { return };
    let mut pages = Pages::open(&setup, &report(1), None).unwrap();
    assert!(!pages.text(0).unwrap().missing);
}
