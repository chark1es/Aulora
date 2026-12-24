//! Cell and range addresses. Rows and columns count from one.

pub(crate) const MAX_ROW: u32 = 1_048_576;
pub(crate) const MAX_COL: u32 = 16_384;

/// An inclusive rectangle of cells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Rect {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl Rect {
    pub fn cell(row: u32, col: u32) -> Self {
        Self {
            top: row,
            left: col,
            bottom: row,
            right: col,
        }
    }

    pub fn holds(&self, row: u32, col: u32) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }

    /// Reads `B2` or `A1:C3`, with or without `$`.
    pub fn parse(text: &str) -> Option<Self> {
        let (first, last) = text.split_once(':').unwrap_or((text, text));
        let (a, b) = (parse(first)?, parse(last)?);
        Some(Self {
            top: a.0.min(b.0),
            left: a.1.min(b.1),
            bottom: a.0.max(b.0),
            right: a.1.max(b.1),
        })
    }

    pub fn name(&self) -> String {
        let first = name(self.top, self.left);
        if (self.top, self.left) == (self.bottom, self.right) {
            return first;
        }
        format!("{first}:{}", name(self.bottom, self.right))
    }
}

pub(crate) fn column(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let col = letters.bytes().try_fold(0, |n, b| {
        let digit = b
            .to_ascii_uppercase()
            .checked_sub(b'A')
            .filter(|d| *d < 26)?;
        Some(n * 26 + u32::from(digit) + 1)
    })?;
    (col <= MAX_COL).then_some(col)
}

pub(crate) fn row(digits: &str) -> Option<u32> {
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|n| (1..=MAX_ROW).contains(n))
}

/// `(row, column)` of an address such as `B7`.
pub(crate) fn parse(text: &str) -> Option<(u32, u32)> {
    let text: String = text.chars().filter(|c| *c != '$').collect();
    let split = text.find(|c: char| c.is_ascii_digit())?;
    Some((row(&text[split..])?, column(&text[..split])?))
}

pub(crate) fn letters(mut col: u32) -> String {
    let mut made = Vec::new();
    while col > 0 {
        col -= 1;
        made.push(b'A' + (col % 26) as u8);
        col /= 26;
    }
    made.iter().rev().map(|&b| char::from(b)).collect()
}

pub(crate) fn name(row: u32, col: u32) -> String {
    format!("{}{row}", letters(col))
}
