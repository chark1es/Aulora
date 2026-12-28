//! What the tests with the real PDFium share.
use aulora_pdf_pages::{Area, Limits, Setup, Size};

#[path = "../../src/synthetic.rs"]
pub mod synthetic;

pub fn setup() -> Option<Setup> {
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
        letters: None,
        limits: Limits::default(),
    })
}

pub fn all(size: Size, scale: f32) -> Area {
    Area {
        x: 0,
        y: 0,
        width: (size.width * scale) as u32,
        height: (size.height * scale) as u32,
    }
}

/// A page of 100 by 100 points with these entries, this content, and more objects from 5 on.
pub fn page_with(catalog: &str, entries: &str, content: &str, more: &[String]) -> Vec<u8> {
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
