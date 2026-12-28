//! Any content stream and character map are read in bounded time.
#![no_main]

use aulora_pdf::{Document, Limits};
use libfuzzer_sys::fuzz_target;

fn file(content: &[u8], map: &[u8]) -> Vec<u8> {
    let stream = |entries: &str, data: &[u8]| {
        let head = format!("<< {entries} /Length {} >>\nstream\n", data.len());
        [head.as_bytes(), data, b"\nendstream"].concat()
    };
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources 5 0 R >>"
            .to_vec(),
        stream("", content),
        b"<< /Font << /F 6 0 R /G 7 0 R >> /XObject << /X 9 0 R >> >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 8 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /ToUnicode 8 0 R \
          /DescendantFonts [<< /W [1 [500 600] 7 90 300] >>] >>"
            .to_vec(),
        stream("", map),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 9 9]", content),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = String::from("xref\n0 10\n0000000000 65535 f \n");
    for (at, body) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", out.len());
        out.extend(format!("{} 0 obj\n", at + 1).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let at = out.len();
    out.extend(table.bytes());
    out.extend(format!("trailer\n<< /Size 10 /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n").bytes());
    out
}

fuzz_target!(|data: &[u8]| {
    let half = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let map = data.get(half + 1..).unwrap_or_default();
    let bytes = file(&data[..half], map);
    let limits = Limits {
        steps: 200_000,
        ..Limits::default()
    };
    let document = Document::open(&bytes, limits).unwrap();
    if let Ok(found) = document.text(0) {
        let quads = found.quads(0..found.text.len());
        assert!(found.glyphs.is_empty() || !quads.is_empty());
    }
});
