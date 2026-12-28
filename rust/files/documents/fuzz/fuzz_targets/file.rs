//! Any bytes open as a package of each format or are refused.
#![no_main]

use aulora_documents::{Document, Format, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        part: 1 << 20,
        total: 4 << 20,
        nodes: 50_000,
        ..Limits::default()
    };
    for format in [Format::Docx, Format::Xlsx, Format::Pptx] {
        if let Ok(document) = Document::open(format, data, limits) {
            let _ = document.outline();
            let _ = document.word();
            let _ = document.deck();
            let _ = document.workbook();
        }
    }
});
