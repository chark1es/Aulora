//! Whole documents: pages of text or of a scanned image, in the shapes the
//! plan names.

use super::{File, Form, deflate};

pub const CATALOG: u32 = 1;
pub const PAGES: u32 = 2;
pub const FONT: u32 = 3;

#[derive(Clone)]
pub struct Sheet {
    pub media: [f64; 4],
    pub crop: Option<[f64; 4]>,
    pub rotate: i64,
    pub unit: Option<f64>,
    /// An image and no text, as a scanner writes.
    pub scanned: bool,
    /// Further entries of the page's dictionary.
    pub extra: String,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            media: [0.0, 0.0, 612.0, 792.0],
            crop: None,
            rotate: 0,
            unit: None,
            scanned: false,
            extra: String::new(),
        }
    }
}

impl Sheet {
    /// The box shown: left, bottom, right, top.
    pub fn shown(&self) -> [f64; 4] {
        let [a, b, c, d] = self.crop.unwrap_or(self.media);
        [a.min(c), b.min(d), a.max(c), b.max(d)]
    }

    /// Where the page's line of text is drawn, or the image's dark band.
    pub fn line(&self) -> [f64; 4] {
        let [left, _, _, top] = self.shown();
        [left + 20.0, top - 64.0, left + 220.0, top - 46.0]
    }
}

pub fn page_number(index: usize) -> u32 {
    4 + 2 * index as u32
}

fn boxed(corners: [f64; 4]) -> String {
    let [a, b, c, d] = corners;
    format!("[{a} {b} {c} {d}]")
}

fn content(file: &mut File, number: u32, sheet: &Sheet, index: usize) -> String {
    let [left, bottom, right, top] = sheet.line();
    if sheet.scanned {
        let image = number + 40;
        // Light and mid grey in bands, as a scanned line of print might be.
        let pixels: Vec<u8> = (0..64 * 16)
            .map(|i| if i % 8 < 3 { 40 } else { 235 })
            .collect();
        let entries = "/Type /XObject /Subtype /Image /Width 64 /Height 16 \
             /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode";
        file.stream(image, entries, &deflate(&pixels));
        let draw = format!(
            "q {} 0 0 {} {left} {bottom} cm /I Do Q",
            right - left,
            top - bottom
        );
        file.stream(number, "", draw.as_bytes());
        return format!("<< /XObject << /I {image} 0 R >> >>");
    }
    let text = format!(
        "BT /F 14 Tf {left} {} Td (Ridgeline page {} of the plan) Tj ET",
        bottom + 4.0,
        index + 1
    );
    file.stream(number, "", text.as_bytes());
    format!("<< /Font << /F {FONT} 0 R >> >>")
}

pub fn file(sheets: &[Sheet]) -> File {
    let mut file = File::new();
    file.set(CATALOG, format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"));
    file.set(
        FONT,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    );
    let kids: String = (0..sheets.len())
        .map(|i| format!("{} 0 R ", page_number(i)))
        .collect();
    file.set(
        PAGES,
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", sheets.len()),
    );
    for (index, sheet) in sheets.iter().enumerate() {
        let number = page_number(index);
        let resources = content(&mut file, number + 1, sheet, index);
        let mut page = format!(
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox {} /Resources {resources} /Contents {} 0 R",
            boxed(sheet.media),
            number + 1
        );
        if let Some(crop) = sheet.crop {
            page += &format!(" /CropBox {}", boxed(crop));
        }
        if sheet.rotate != 0 {
            page += &format!(" /Rotate {}", sheet.rotate);
        }
        if let Some(unit) = sheet.unit {
            page += &format!(" /UserUnit {unit}");
        }
        page += &format!(" {} >>", sheet.extra);
        file.set(number, page);
    }
    file
}

/// Rotated, scanned and mixed-size pages, a crop box off the origin, a user
/// unit, and negative and swapped corners.
pub fn mixed() -> Vec<Sheet> {
    let plain = Sheet::default();
    let turned = |rotate| Sheet {
        rotate,
        ..plain.clone()
    };
    vec![
        plain.clone(),
        turned(90),
        turned(180),
        turned(270),
        turned(-90),
        Sheet {
            media: [0.0, 0.0, 842.0, 595.0],
            crop: Some([100.0, 50.0, 700.0, 500.0]),
            rotate: 90,
            ..plain.clone()
        },
        Sheet {
            media: [-300.0, -500.0, 300.0, 300.0],
            unit: Some(2.0),
            ..plain.clone()
        },
        Sheet {
            media: [612.0, 792.0, 0.0, 0.0],
            crop: Some([500.0, 700.0, 20.0, 30.0]),
            ..plain.clone()
        },
        Sheet {
            scanned: true,
            ..plain.clone()
        },
        Sheet {
            scanned: true,
            rotate: 270,
            media: [0.0, 0.0, 1224.0, 1584.0],
            ..plain.clone()
        },
    ]
}

pub fn simple(form: Form) -> Vec<u8> {
    file(&[Sheet::default()]).build(form)
}
