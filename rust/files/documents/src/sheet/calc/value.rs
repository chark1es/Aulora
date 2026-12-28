//! What a formula works with, and how one kind of value becomes another.

use crate::sheet::address::Rect;

/// Why a result can't be told. It is shown beside the cell, never in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unknown(pub &'static str);

pub(crate) type Known<T> = Result<T, Unknown>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Null,
    Div,
    Value,
    Ref,
    Name,
    Num,
    Missing,
}

const FAULTS: [(Fault, &str); 7] = [
    (Fault::Null, "#NULL!"),
    (Fault::Div, "#DIV/0!"),
    (Fault::Value, "#VALUE!"),
    (Fault::Ref, "#REF!"),
    (Fault::Name, "#NAME?"),
    (Fault::Num, "#NUM!"),
    (Fault::Missing, "#N/A"),
];

impl Fault {
    pub fn parse(text: &str) -> Option<Self> {
        FAULTS.iter().find(|f| f.1 == text).map(|f| f.0)
    }

    pub fn name(self) -> &'static str {
        let found = FAULTS.iter().find(|f| f.0 == self);
        found.map_or("#VALUE!", |f| f.1)
    }
}

/// One cell's worth.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Blank,
    Number(f64),
    Text(String),
    Bool(bool),
    Fault(Fault),
}

/// Cells of one sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub sheet: usize,
    pub rect: Rect,
}

impl Area {
    pub fn rows(&self) -> u32 {
        self.rect.bottom - self.rect.top + 1
    }

    pub fn columns(&self) -> u32 {
        self.rect.right - self.rect.left + 1
    }
}

/// Values in rows of equal length.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Grid {
    pub columns: usize,
    pub cells: Vec<Value>,
}

impl Grid {
    pub fn rows(&self) -> usize {
        self.cells.len() / self.columns.max(1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Operand {
    One(Value),
    Area(Area),
    Grid(Grid),
}

/// A value, or the error it is.
pub(crate) type Plain<T> = Result<T, Fault>;

/// A number written the one way that every locale reads alike, and within what
/// is stored exactly enough. None if the text is something else.
fn numeral(text: &str) -> Option<f64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let all = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (all(whole) && all(part) && digits.len() <= 15).then(|| text.parse().ok())?
}

/// The number a text stands for in arithmetic.
pub(crate) fn number_in(text: &str) -> Known<Plain<f64>> {
    if let Some(number) = numeral(text) {
        return Ok(Ok(number));
    }
    // Dates, amounts and the like are read by the reader's own settings.
    if text.bytes().any(|b| b.is_ascii_digit()) {
        return Err(Unknown("text is used as a number"));
    }
    Ok(Err(Fault::Value))
}

/// Whether text is a word in anyone's settings, and never a number, a date or a
/// time: `Q1` is, and `1e3`, `Jan 1` and `5 pm` aren't.
pub(crate) fn wordy(text: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    if !text.bytes().any(|b| b.is_ascii_digit()) {
        return true;
    }
    let lower = text.to_lowercase();
    lower.starts_with(char::is_alphabetic) && !MONTHS.iter().any(|m| lower.contains(m))
}

/// A number as text, where every program writes it alike.
pub(crate) fn written(number: f64) -> Known<String> {
    if number == 0.0 {
        return Ok("0".to_owned());
    }
    let size = number.abs();
    if !(1e-4..1e15).contains(&size) {
        return Err(Unknown("a very large or small number is used as text"));
    }
    // Fifteen digits in all, and none of them a nought at the end.
    let before = size.log10().floor() as i32 + 1;
    let places = (15 - before).clamp(0, 19) as usize;
    let made = format!("{number:.places$}");
    let made = if made.contains('.') {
        made.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        made
    };
    Ok(made)
}

impl Value {
    pub fn number(&self) -> Known<Plain<f64>> {
        match self {
            Self::Blank => Ok(Ok(0.0)),
            Self::Number(number) => Ok(Ok(*number)),
            Self::Bool(on) => Ok(Ok(f64::from(u8::from(*on)))),
            Self::Text(text) => number_in(text),
            Self::Fault(fault) => Ok(Err(*fault)),
        }
    }

    pub fn text(&self) -> Known<Plain<String>> {
        Ok(match self {
            Self::Blank => Ok(String::new()),
            Self::Number(number) => Ok(written(*number)?),
            Self::Bool(on) => Ok(if *on { "TRUE" } else { "FALSE" }.to_owned()),
            Self::Text(text) => Ok(text.clone()),
            Self::Fault(fault) => Err(*fault),
        })
    }

    /// Only of a word is it plain that it is neither TRUE nor FALSE: of `"1"` and
    /// `"TRUE"` nothing is documented, and programs differ.
    pub fn truth(&self) -> Known<Plain<bool>> {
        const NAMES: [&str; 2] = ["true", "false"];
        Ok(match self {
            Self::Blank => Ok(false),
            Self::Number(number) => Ok(*number != 0.0),
            Self::Bool(on) => Ok(*on),
            Self::Text(text) => {
                let named = NAMES.iter().any(|n| text.trim().eq_ignore_ascii_case(n));
                if named || !matches!(number_in(text), Ok(Err(_))) {
                    return Err(Unknown("programs differ on text for TRUE or FALSE"));
                }
                Err(Fault::Value)
            }
            Self::Fault(fault) => Err(*fault),
        })
    }

    /// A result that overflowed or isn't a number is an error.
    pub fn of(number: f64) -> Self {
        if number.is_finite() {
            // Nought has no sign in a cell.
            Self::Number(if number == 0.0 { 0.0 } else { number })
        } else {
            Self::Fault(Fault::Num)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_with_fifteen_digits() {
        for (number, text) in [
            (0.0, "0"),
            (12.0, "12"),
            (-1.5, "-1.5"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.333333333333333"),
            (200.0 / 3.0, "66.6666666666667"),
            (123_456_789_012_345.0, "123456789012345"),
        ] {
            assert_eq!(written(number).as_deref(), Ok(text));
        }
        assert!(written(1e15).is_err() && written(1e-5).is_err());
    }

    #[test]
    fn only_plain_numerals_are_read_from_text() {
        assert_eq!(number_in("-12.50"), Ok(Ok(-12.5)));
        assert_eq!(number_in("word"), Ok(Err(Fault::Value)));
        assert!(wordy("Q1") && wordy("north") && !wordy("1e3") && !wordy("Jan 1"));
        for doubtful in ["1,5", "1/2", "5 %", "1e3", " 7", ".5"] {
            assert!(number_in(doubtful).is_err(), "{doubtful}");
        }
    }
}
