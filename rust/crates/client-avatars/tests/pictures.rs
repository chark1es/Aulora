//! The pictures have to be those of 1.x, down to the last digit.

use aulora_client_avatars::{Part, Step, drawing, person, svg};

/// Seeds and what Blobatar 2.7.0 draws from them: some of every shape, and a few texts that are
/// no ID.
const PICTURES: &str = include_str!("pictures.tsv");

#[test]
fn every_shape_is_drawn_as_in_1x() {
    let mut count = 0;
    for line in PICTURES.lines() {
        let (seed, picture) = line.split_once('\t').unwrap();
        assert_eq!(svg(seed), picture, "{seed:?}");
        count += 1;
    }
    assert_eq!(count, 37);
}

#[test]
fn thousands_of_people_have_the_picture_that_they_had() {
    // FNV-1a over all of them. The number is from Blobatar too.
    let mut sum = 0xcbf2_9ce4_8422_2325_u64;
    for number in 0..5_000 {
        for byte in svg(&person(&number.to_string())).bytes() {
            sum = (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    assert_eq!(sum, 0x094d_a86f_0f94_9a3b);
}

#[test]
fn a_seed_counts_the_same_however_it_is_written() {
    assert_eq!(svg(" Ridgeline "), svg("ridgeline"));
    assert_ne!(svg("ridgeline"), svg("ridgelina"));
    // An e with two dots, as one letter and as two.
    #[cfg(feature = "unicode")]
    assert_eq!(svg("ZOE\u{308}"), svg("zo\u{eb}"));
}

#[test]
fn nothing_of_a_seed_is_in_its_picture() {
    let picture = svg("\"><script>alert(1)</script>");
    assert!(!picture.contains("script") && picture.starts_with("<svg xmlns="));
}

/// Writes a part as the file has it, but with a line for each side of a rectangle.
fn written(part: &Part) -> String {
    let color: String = part
        .color
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut all = format!("<g fill=\"#{color}\">");
    for one in &part.circles {
        all += &format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
            one.x, one.y, one.r
        );
    }
    for path in &part.paths {
        all += "<path d=\"";
        for step in path {
            let (letter, places) = match step {
                Step::Move(to) => ("M", vec![*to]),
                Step::Line(to) => ("L", vec![*to]),
                Step::Quad(to) => ("Q", to.to_vec()),
                Step::Cubic(to) => ("C", to.to_vec()),
                Step::Close => ("Z", vec![]),
            };
            let places: Vec<String> = places.iter().map(|[x, y]| format!("{x} {y}")).collect();
            all += letter;
            all += &places.join(" ");
        }
        all += "\"/>";
    }
    all + "</g>"
}

/// The same for the file: `M1 2H3V4H1Z` is `M1 2L3 2L3 4L1 4Z`.
fn with_lines(picture: &str) -> String {
    let mut parts = picture.split('H');
    let mut all = parts.next().unwrap().to_owned();
    if let (Some(first), Some(rest)) = (parts.next(), parts.next()) {
        let (right, down) = first.split_once('V').unwrap();
        let start = all.rsplit_once('M').unwrap().1.to_owned();
        let (left, top) = start.split_once(' ').unwrap();
        let rest = rest.strip_prefix(left).unwrap();
        all += &format!("L{right} {top}L{right} {down}L{left} {down}{rest}");
    }
    assert_eq!(parts.next(), None);
    all
}

#[test]
fn a_drawing_is_the_same_picture_as_the_file() {
    for line in PICTURES.lines() {
        let (seed, picture) = line.split_once('\t').unwrap();
        let drawing = drawing(seed);
        let inside = written(&drawing.body) + &written(&drawing.eyes);
        let (_, file) = picture.split_once('>').unwrap();
        let file = file.strip_suffix("</svg>").unwrap();
        assert_eq!(inside, with_lines(file), "{seed:?}");
        for path in drawing.body.paths.iter().chain(&drawing.eyes.paths) {
            assert!(matches!(path[0], Step::Move(_)));
            assert_eq!(path.last(), Some(&Step::Close));
        }
    }
}
