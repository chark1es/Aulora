//! PDFs made here, for the tests and the trial: harmless ones and hostile ones.
#![allow(dead_code)]
use std::fmt::Write as _;

/// A PDF of these objects, numbered from 1. The first is the catalog.
pub fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut starts = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        starts.push(bytes.len());
        bytes.extend(format!("{} 0 obj\n", index + 1).into_bytes());
        bytes.extend(object);
        bytes.extend(b"\nendobj\n");
    }
    let table = bytes.len();
    let count = objects.len() + 1;
    let mut end = format!("xref\n0 {count}\n0000000000 65535 f \n");
    for start in starts {
        let _ = writeln!(end, "{start:010} 00000 n ");
    }
    let _ = write!(
        end,
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"
    );
    bytes.extend(end.into_bytes());
    bytes
}

fn object(text: impl Into<String>) -> Vec<u8> {
    text.into().into_bytes()
}

fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    let mut bytes = format!("<< {entries} /Length {} >>\nstream\n", data.len()).into_bytes();
    bytes.extend(data);
    bytes.extend(b"\nendstream");
    bytes
}

const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

/// One page with these entries and this content. More objects follow from number 5 on, and
/// `/X1` is number 5.
fn page(entries: &str, content: &[u8], more: Vec<Vec<u8>>) -> Vec<u8> {
    let forms = if more.is_empty() {
        ""
    } else {
        "/XObject << /X1 5 0 R >>"
    };
    let mut objects = vec![
        object("<< /Type /Catalog /Pages 2 0 R >>"),
        object("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        object(format!(
            "<< /Type /Page /Parent 2 0 R {entries} /Contents 4 0 R
                /Resources << /Font << /F1 {FONT} >> {forms} >> >>"
        )),
        stream("", content),
    ];
    objects.extend(more);
    pdf(&objects)
}

/// 200 by 100 points: a red square in the top left corner, and `Hi you` on the baseline 20
/// points above the bottom.
pub fn simple(entries: &str) -> Vec<u8> {
    let content = b"1 0 0 rg 0 50 50 50 re f 0 g BT /F1 20 Tf 100 20 Td (Hi you) Tj ET";
    page(
        &format!("/MediaBox [0 0 200 100] {entries}"),
        content,
        vec![],
    )
}

/// A report: text on every page, some lines, and a picture on every tenth page.
pub fn report(pages: usize) -> Vec<u8> {
    let kids: String = (0..pages).map(|n| format!("{} 0 R ", 5 + 2 * n)).collect();
    let picture: Vec<u8> = (0..256 * 256).map(|n| (n % 251) as u8).collect();
    let mut objects = vec![
        object("<< /Type /Catalog /Pages 2 0 R >>"),
        object(format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>")),
        object(FONT),
        stream(
            "/Type /XObject /Subtype /Image /Width 256 /Height 256 /ColorSpace /DeviceGray
             /BitsPerComponent 8",
            &picture,
        ),
    ];
    for number in 0..pages {
        objects.push(object(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R
                /Resources << /Font << /F1 3 0 R >> /XObject << /X1 4 0 R >> >> >>",
            6 + 2 * number
        )));
        let mut content = String::from("BT /F1 11 Tf 14 TL 50 790 Td\n");
        for line in 0..48 {
            let _ = writeln!(
                content,
                "(Page {number}, line {line}: the northern loop was open all summer.) Tj T*"
            );
        }
        content.push_str("ET 0.5 w\n");
        for line in 0..20 {
            let _ = writeln!(content, "50 {0} m 545 {0} l S", 60 + 2 * line);
        }
        if number % 10 == 0 {
            content.push_str("q 200 0 0 200 300 100 cm /X1 Do Q\n");
        }
        objects.push(stream("", content.as_bytes()));
    }
    pdf(&objects)
}

/// One sheet of paper for each page, all with the same picture in JPEG.
pub fn scans(pages: usize, (width, height): (u32, u32), jpeg: &[u8]) -> Vec<u8> {
    let kids: String = (0..pages).map(|n| format!("{} 0 R ", 3 + 3 * n)).collect();
    let mut objects = vec![
        object("<< /Type /Catalog /Pages 2 0 R >>"),
        object(format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>")),
    ];
    for number in 0..pages {
        let (content, picture) = (4 + 3 * number, 5 + 3 * number);
        objects.push(object(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {content} 0 R
                /Resources << /XObject << /X1 {picture} 0 R >> >> >>"
        )));
        objects.push(stream("", b"595 0 0 842 0 0 cm /X1 Do"));
        let entries = format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height {height}
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
        );
        objects.push(stream(&entries, jpeg));
    }
    pdf(&objects)
}

/// A map or a plan: so many short lines on one page.
pub fn drawing(lines: usize) -> Vec<u8> {
    let mut dice = Dice(0x0d2a);
    let mut content = String::from("0.3 w\n");
    for _ in 0..lines {
        let (x, y) = (20 + dice.below(540), 20 + dice.below(790));
        let (to_x, to_y) = (x + dice.below(16), y + dice.below(16));
        let _ = writeln!(content, "{x} {y} m {to_x} {to_y} l S");
    }
    page("/MediaBox [0 0 595 842]", content.as_bytes(), vec![])
}

/// Each form draws the next one three times, so the last is drawn 3^`depth` times.
fn fan(depth: usize) -> Vec<u8> {
    let form = |number: usize| {
        let next = 6 + number;
        let (resources, content) = if number + 1 < depth {
            (
                format!("/Resources << /XObject << /X1 {next} 0 R >> >>"),
                "/X1 Do /X1 Do /X1 Do",
            )
        } else {
            (String::new(), "0 0 9 9 re f")
        };
        let entries = format!("/Type /XObject /Subtype /Form /BBox [0 0 99 99] {resources}");
        stream(&entries, content.as_bytes())
    };
    let forms = (0..depth).map(form).collect();
    page("/MediaBox [0 0 99 99]", b"/X1 Do", forms)
}

/// A picture that is far larger than its file.
fn bomb(side: usize, data: &[u8]) -> Vec<u8> {
    let picture = stream(
        &format!(
            "/Type /XObject /Subtype /Image /Width {side} /Height {side} /BitsPerComponent 8
             /ColorSpace /DeviceGray /Filter /RunLengthDecode"
        ),
        data,
    );
    let content = b"99 0 0 99 0 0 cm /X1 Do";
    page("/MediaBox [0 0 99 99]", content, vec![picture])
}

/// Files that try to break, fill or stall whoever reads them.
pub fn hostile() -> Vec<(&'static str, Vec<u8>)> {
    let good = simple("");
    let itself = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 99 99]
         /Resources << /XObject << /X1 5 0 R >> >>",
        b"/X1 Do /X1 Do",
    );
    let nested = |open: &str, close: &str, times: usize| {
        let inside = format!("{}{}", open.repeat(times), close.repeat(times));
        page(&format!("/MediaBox [0 0 99 99] /A {inside}"), b"", vec![])
    };
    // Run lengths: a zero 128 times, and that often enough for the first picture.
    let zeros = [129u8, 0].repeat(20_000 * 20_000 / 128);
    let mut lost = good.clone();
    // In the number of `startxref`.
    let at = lost.len() - 10;
    lost[at..at + 3].copy_from_slice(b"999");
    vec![
        ("nothing", Vec::new()),
        ("no PDF", b"<html><script>alert(1)</script>".to_vec()),
        ("only a head", b"%PDF-1.7\n".to_vec()),
        ("cut off", good[..good.len() / 2].to_vec()),
        ("a wrong table", lost),
        ("zeros", vec![0; 1 << 20]),
        (
            "a page without a size",
            page("/MediaBox [0 0 0 0]", b"", vec![]),
        ),
        (
            "a page of a million kilometres",
            page("/MediaBox [0 0 1e12 1e12]", b"", vec![]),
        ),
        (
            "a form that draws itself",
            page("/MediaBox [0 0 99 99]", b"/X1 Do", vec![itself]),
        ),
        ("a form drawn 3^28 times", fan(28)),
        ("a picture of 400 MB in 6 MB", bomb(20_000, &zeros)),
        (
            "a picture that says it has 10 GB",
            bomb(100_000, &zeros[..999]),
        ),
        ("lists in lists", nested("[", "]", 200_000)),
        (
            "dictionaries in dictionaries",
            nested("<</A ", ">>", 200_000),
        ),
        (
            "a state kept a million times",
            page(
                "/MediaBox [0 0 99 99]",
                "q ".repeat(1_000_000).as_bytes(),
                vec![],
            ),
        ),
        (
            "a page tree that contains itself",
            pdf(&[
                object("<< /Type /Catalog /Pages 2 0 R >>"),
                object("<< /Type /Pages /Kids [2 0 R 2 0 R] /Count 2 >>"),
            ]),
        ),
        (
            "two billion pages",
            pdf(&[
                object("<< /Type /Catalog /Pages 2 0 R >>"),
                object("<< /Type /Pages /Kids [] /Count 2147483647 >>"),
            ]),
        ),
        (
            "a script and a program to start",
            pdf(&[
                object(
                    "<< /Type /Catalog /Pages 2 0 R /OpenAction
                        << /S /JavaScript /JS (while\\(1\\){}) /Next
                        << /S /Launch /F (/bin/sh) >> >> >>",
                ),
                object("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
                object("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] >>"),
            ]),
        ),
    ]
}

/// The same numbers each time.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most.max(1) as u64) as usize
    }
}

/// A file with some bytes changed, taken away or doubled.
pub fn damaged(file: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut bytes = file.to_vec();
    for _ in 0..=dice.below(8) {
        let at = dice.below(bytes.len());
        match dice.below(4) {
            0 => bytes[at] = dice.below(256) as u8,
            1 => bytes[at] ^= 1 << dice.below(8),
            2 => {
                let end = (at + dice.below(40)).min(bytes.len());
                bytes.drain(at..end);
            }
            _ => {
                let end = (at + dice.below(40)).min(bytes.len());
                let part = bytes[at..end].to_vec();
                bytes.splice(at..at, part);
            }
        }
        if bytes.is_empty() {
            break;
        }
    }
    bytes
}
