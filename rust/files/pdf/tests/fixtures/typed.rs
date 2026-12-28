//! Pages whose text is written in each way a writer has: fonts of each kind,
//! every text operator, turned and scaled, in forms and in several streams.
#![allow(dead_code)]

use crate::fixtures::{File, Form, deflate};

/// A page's content streams, and what its resources hold beyond the fonts.
struct Leaf {
    content: Vec<(&'static str, Vec<u8>)>,
    more: &'static str,
}

fn plain(content: &str) -> Leaf {
    Leaf {
        content: vec![("", content.as_bytes().to_vec())],
        more: "",
    }
}

fn base85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(4) {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        let mut value = u32::from_be_bytes(word);
        let mut digits = [0u8; 5];
        for digit in digits.iter_mut().rev() {
            *digit = b'!' + (value % 85) as u8;
            value /= 85;
        }
        out.extend_from_slice(&digits[..=chunk.len()]);
    }
    out.extend_from_slice(b"~>");
    out
}

/// What each page reads, blanks left out.
pub const READS: [&str; 6] = [
    "RidgelineplanSitesCostsAwayNextlineLast",
    "Café“quoted”naïve—end",
    "UpwardsWideSpreadoutRaised",
    "ΔxABCD日本",
    "InsideaformDeeper",
    "Splitacrossstreams",
];

fn leaves() -> Vec<Leaf> {
    let text = "BT /F1 14 Tf 20 700 Td (Ridgeline plan) Tj 0 -20 Td \
         [(Si) -20 (tes) -900 (Co) 15 (sts)] TJ 200 0 Td (Away) Tj ET \
         BT /F1 12 Tf 15 TL 20 600 Td (Next) Tj T* (line) ' 1 2 (Last) \" ET";
    let mut words = b"BT /F2 16 Tf 20 700 Td (Caf\\351 \\223quoted\\224) Tj ET ".to_vec();
    words.extend(b"BT /F3 16 Tf 20 650 Td (naAve) Tj 60 0 Td (B) Tj (end) Tj ET");
    let turned = "q BT /F1 12 Tf 0 1 -1 0 100 300 Tm (Upwards) Tj ET Q \
         q 2 0 0 2 0 0 cm BT /F1 10 Tf 150 Tz 20 100 Td (Wide) Tj ET Q \
         BT /F1 12 Tf 3 Tc 10 Tw 20 500 Td (Spread out) Tj 0 Tc 0 Tw 5 Ts 120 0 Td (Raised) Tj ET";
    let wide =
        "BT /F4 18 Tf 20 700 Td <00010002> Tj <0010001100120013> Tj 100 0 Td <00200021> Tj ET";
    let formed = Leaf {
        content: vec![("", b"q 1 0 0 1 50 50 cm /X1 Do Q".to_vec())],
        more: "/XObject << /X1 30 0 R >>",
    };
    let halves = [
        &b"BT /F1 14 Tf 20 700 Td (Split) Tj 60 0 Td (across)"[..],
        b"Tj 0 -30 Td (streams) Tj ET",
    ];
    let split = Leaf {
        content: vec![
            ("/Filter /ASCII85Decode", base85(halves[0])),
            (
                "/Filter [/ASCII85Decode /FlateDecode]",
                base85(&deflate(halves[1])),
            ),
        ],
        more: "",
    };
    let words = Leaf {
        content: vec![("", words)],
        more: "",
    };
    vec![
        plain(text),
        words,
        plain(turned),
        plain(wide),
        formed,
        split,
    ]
}

const MAP: &str = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
    1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
    2 beginbfchar <0001> <0394> <0002> <0078> endbfchar\n\
    2 beginbfrange <0010> <0013> <0041> <0020> <0021> [<65E5> <672C>] endbfrange\n\
    endcmap CMapName currentdict /CMap defineresource pop end end";

fn fonts(file: &mut File) {
    file.set(20, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    file.set(
        21,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>",
    );
    // Codes of its own: `A` is an i with two dots and `B` a dash.
    let widths = "500 ".repeat(224);
    file.set(
        22,
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Synthetic /FirstChar 32 \
             /LastChar 255 /Widths [{widths}] /FontDescriptor 23 0 R /Encoding << \
             /BaseEncoding /WinAnsiEncoding /Differences [65 /idieresis /emdash] >> >>"
        ),
    );
    file.set(
        23,
        "<< /Type /FontDescriptor /FontName /ABCDEF+Synthetic /Flags 32 /Ascent 750 \
         /Descent -250 /CapHeight 700 /ItalicAngle 0 /StemV 80 /FontBBox [0 -250 1000 750] >>",
    );
    file.set(
        24,
        "<< /Type /Font /Subtype /Type0 /BaseFont /SyntheticWide /Encoding /Identity-H \
         /DescendantFonts [25 0 R] /ToUnicode 27 0 R >>",
    );
    file.set(
        25,
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SyntheticWide /DW 1000 \
         /W [1 [700 500] 16 19 600] /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) \
         /Supplement 0 >> /FontDescriptor 26 0 R >>",
    );
    file.set(
        26,
        "<< /Type /FontDescriptor /FontName /SyntheticWide /Flags 4 /Ascent 800 /Descent -200 \
         /CapHeight 700 /ItalicAngle 0 /StemV 80 /FontBBox [0 -200 1000 800] >>",
    );
    file.stream(27, "", MAP.as_bytes());
}

pub fn file() -> File {
    let mut file = File::new();
    let leaves = leaves();
    fonts(&mut file);
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 600 600]";
    // The first uses the page's fonts, having no resources of its own.
    file.stream(
        30,
        &format!("{form} /Matrix [1 0 0 1 10 0] /Resources << /Font << /F1 20 0 R >> /XObject << /X2 31 0 R >> >>"),
        b"BT /F1 14 Tf 20 500 Td (Inside a form) Tj ET q 0.5 0 0 0.5 0 0 cm /X2 Do Q",
    );
    file.stream(
        31,
        &format!("{form} /Resources << /Font << /Own 20 0 R >> >>"),
        b"BT /Own 28 Tf 40 700 Td (Deeper) Tj ET",
    );
    let kids: String = (0..leaves.len())
        .map(|i| format!("{} 0 R ", 40 + i))
        .collect();
    file.set(1, "<< /Type /Catalog /Pages 2 0 R >>");
    file.set(
        2,
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} /MediaBox [0 0 612 792] >>",
            leaves.len()
        ),
    );
    let mut next = 60;
    for (i, leaf) in leaves.iter().enumerate() {
        let mut contents = String::new();
        for (entries, data) in &leaf.content {
            file.stream(next, entries, data);
            contents += &format!("{next} 0 R ");
            next += 1;
        }
        file.set(
            40 + i as u32,
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents [{contents}] /Resources << /Font << \
                 /F1 20 0 R /F2 21 0 R /F3 22 0 R /F4 24 0 R >> {} >> >>",
                leaf.more
            ),
        );
    }
    file
}

pub fn build(form: Form) -> Vec<u8> {
    file().build(form)
}
