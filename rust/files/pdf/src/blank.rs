//! A new PDF: one empty page.

/// One blank A4 page. The same bytes every time.
pub fn blank() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << >> >>",
    ];
    let mut made = String::from("%PDF-1.7\n");
    let mut entries = String::from("0000000000 65535 f \n");
    for (number, object) in (1..).zip(objects) {
        entries += &format!("{:010} 00000 n \n", made.len());
        made += &format!("{number} 0 obj\n{object}\nendobj\n");
    }
    let start = made.len();
    made += &format!(
        "xref\n0 4\n{entries}trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
    );
    made.into_bytes()
}
