//! Which cells a formula of a Google Sheet reads, as far as its words alone say that.
//!
//! **What isn't understood is never guessed.** A name, a table, or a function that finds its cells only
//! when it is worked out can read anything, and then nobody says here what it is.

use crate::{grid::Area, look::place};

/// Behind the last row and the last column of every sheet.
const END: usize = usize::MAX / 2;
/// No sheet has a row with more digits.
const DIGITS: usize = 8;

/// These give something else each time, whatever they read.
const CHANGING: [&str; 4] = ["NOW", "RAND", "RANDBETWEEN", "TODAY"];

/// These read what stands between their brackets, and nothing else. `SUMIF` and `AVERAGEIF` aren't here:
/// their last range goes on as far as the first one. Nor is any that fills more cells than its own.
const PLAIN: [&str; 104] = [
    "ABS",
    "AND",
    "AVERAGE",
    "AVERAGEA",
    "AVERAGEIFS",
    "CEILING",
    "CHAR",
    "CHOOSE",
    "CODE",
    "COLUMN",
    "COLUMNS",
    "CONCAT",
    "CONCATENATE",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "COUNTUNIQUE",
    "DATE",
    "DATEDIF",
    "DATEVALUE",
    "DAY",
    "DAYS",
    "EDATE",
    "EOMONTH",
    "EXACT",
    "EXP",
    "FALSE",
    "FIND",
    "FIXED",
    "FLOOR",
    "FV",
    "HLOOKUP",
    "HOUR",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "INDEX",
    "INT",
    "ISBLANK",
    "ISERR",
    "ISERROR",
    "ISLOGICAL",
    "ISNA",
    "ISNUMBER",
    "ISTEXT",
    "LARGE",
    "LEFT",
    "LEN",
    "LN",
    "LOG",
    "LOG10",
    "LOWER",
    "MATCH",
    "MAX",
    "MAXIFS",
    "MEDIAN",
    "MID",
    "MIN",
    "MINIFS",
    "MINUTE",
    "MOD",
    "MONTH",
    "MROUND",
    "NA",
    "NETWORKDAYS",
    "NOT",
    "NPV",
    "OR",
    "PERCENTILE",
    "PI",
    "PMT",
    "POWER",
    "PRODUCT",
    "PROPER",
    "PV",
    "QUOTIENT",
    "RANK",
    "REPLACE",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "ROW",
    "ROWS",
    "SEARCH",
    "SIGN",
    "SMALL",
    "SQRT",
    "STDEV",
    "SUBSTITUTE",
    "SUBTOTAL",
    "SUM",
    "SUMIFS",
    "SUMPRODUCT",
    "TEXT",
    "TRIM",
    "TRUE",
    "VALUE",
    "VLOOKUP",
    "YEAR",
];

/// Cells that a formula reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Nothing for the sheet that the formula is in.
    pub sheet: Option<String>,
    /// It can go on behind the end of the sheet, such as for `A:A`.
    pub area: Area,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    pub parts: Vec<Part>,
    /// It gives something else each time, also if nobody has changed anything.
    pub is_changing: bool,
}

/// The row and the column of `B7`, `B` or `7`, either of which can be missing.
type Corner = (Option<usize>, Option<usize>);

fn corner(word: &str) -> Option<Corner> {
    let word = word.replace('$', "");
    let split = word.find(|own: char| !own.is_ascii_alphabetic());
    let (letters, digits) = word.split_at(split.unwrap_or(word.len()));
    let is_number = digits.bytes().all(|own| own.is_ascii_digit());
    if letters.len() > 3 || digits.len() > DIGITS || !is_number {
        return None;
    }
    let column = match letters {
        "" => None,
        own => Some(place(&format!("{own}1"))?.1),
    };
    let row = match digits {
        "" => None,
        own => Some(own.parse::<usize>().ok()?.checked_sub(1)?),
    };
    (row.is_some() || column.is_some()).then_some((row, column))
}

fn between(first: Corner, last: Corner) -> Option<Area> {
    let side = |first: Option<usize>, last: Option<usize>| match (first, last) {
        (Some(a), Some(b)) => Some(a.min(b)..a.max(b) + 1),
        // `A2:A` goes on to the last row.
        (Some(from), None) => Some(from..END),
        (None, None) => Some(0..END),
        (None, Some(_)) => None,
    };
    Some(Area::new(side(first.0, last.0)?, side(first.1, last.1)?))
}

/// Cells, rows or columns as an edit names them: `B2`, `B2:C5`, `3:4` or `B`.
pub(crate) fn named(name: &str) -> Option<Area> {
    let (first, last) = name.split_once(':').unwrap_or((name, name));
    between(corner(first)?, corner(last)?)
}

/// What stands in quotes from here on, and where it goes on behind them. One that is doubled is a letter.
fn quoted(all: &[char], from: usize) -> Option<(String, usize)> {
    let quote = *all.get(from)?;
    let (mut text, mut at) = (String::new(), from + 1);
    loop {
        let letter = *all.get(at)?;
        if letter != quote {
            text.push(letter);
            at += 1;
        } else if all.get(at + 1) == Some(&quote) {
            text.push(quote);
            at += 2;
        } else {
            return Some((text, at + 1));
        }
    }
}

fn is_word(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '_' | '$' | '.')
}

fn word(all: &[char], from: usize) -> (String, usize) {
    let rest = all.get(from..).unwrap_or_default();
    let text: String = rest.iter().take_while(|own| is_word(**own)).collect();
    let end = from + text.chars().count();
    (text, end)
}

fn is_value(word: &str) -> bool {
    let is_number = word.starts_with(|own: char| own.is_ascii_digit() || own == '.');
    is_number && word.parse::<f64>().is_ok()
        || word.eq_ignore_ascii_case("true")
        || word.eq_ignore_ascii_case("false")
}

/// All that a formula reads, without its `=`. `None` if its words don't say that.
pub fn reads(formula: &str) -> Option<Reads> {
    let all: Vec<char> = formula.chars().collect();
    let (mut made, mut at) = (Reads::default(), 0);
    // The sheet of the cells that come next.
    let mut sheet: Option<String> = None;
    while let Some(letter) = all.get(at).copied() {
        if !is_word(letter) {
            if sheet.is_some() {
                return None;
            }
            match letter {
                '"' => at = quoted(&all, at)?.1,
                '\'' => {
                    let (name, end) = quoted(&all, at)?;
                    if all.get(end) != Some(&'!') {
                        return None;
                    }
                    (sheet, at) = (Some(name), end + 1);
                }
                own if own.is_whitespace() || "+-*/^&=<>(),;%".contains(own) => at += 1,
                _ => return None,
            }
            continue;
        }
        let (first, end) = word(&all, at);
        let next = all.get(end).copied();
        if sheet.is_none() {
            if next == Some('(') {
                let name = first.to_ascii_uppercase();
                let is_changing = CHANGING.contains(&name.as_str());
                if !is_changing && !PLAIN.contains(&name.as_str()) {
                    return None;
                }
                made.is_changing |= is_changing;
                at = end;
                continue;
            }
            if next == Some('!') {
                (sheet, at) = (Some(first), end + 1);
                continue;
            }
            if next != Some(':') && is_value(&first) {
                at = end;
                continue;
            }
        }
        let first = corner(&first)?;
        let (last, end) = if next == Some(':') {
            let (last, end) = word(&all, end + 1);
            // The other end is worked out, or is somewhere else.
            if matches!(all.get(end), Some('(' | '!' | ':')) {
                return None;
            }
            (corner(&last)?, end)
        } else {
            // Without a row it is a name.
            if first.0.is_none() || first.1.is_none() {
                return None;
            }
            (first, end)
        };
        made.parts.push(Part {
            sheet: sheet.take(),
            area: between(first, last)?,
        });
        at = end;
    }
    sheet.is_none().then_some(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(formula: &str) -> Option<Vec<(Option<String>, Area)>> {
        let parts = reads(formula)?.parts.into_iter();
        Some(parts.map(|part| (part.sheet, part.area)).collect())
    }

    #[test]
    fn a_formula_says_which_cells_it_reads() {
        let here = |area: Area| (None, area);
        let on = |sheet: &str, area: Area| (Some(sheet.to_owned()), area);
        for (formula, wanted) in [
            ("2+3", vec![]),
            ("A800", vec![here(Area::cell((799, 0)))]),
            ("$a$1*1.5", vec![here(Area::cell((0, 0)))]),
            ("SUM(B2:C5; 7)", vec![here(Area::new(1..5, 1..3))]),
            ("C5:B2", vec![here(Area::new(1..5, 1..3))]),
            ("Costs!B7*5", vec![on("Costs", Area::cell((6, 1)))]),
            (
                "'Mira''s costs'!B7+A1",
                vec![
                    on("Mira's costs", Area::cell((6, 1))),
                    here(Area::cell((0, 0))),
                ],
            ),
            ("SUM(A:A)", vec![here(Area::new(0..END, 0..1))]),
            ("SUM(A2:A)", vec![here(Area::new(1..END, 0..1))]),
            ("SUM(3:4)", vec![here(Area::new(2..4, 0..END))]),
            // What stands in a text is no cell.
            ("IF(TRUE, \"B2 \"\"C3\", 1e5)", vec![]),
        ] {
            assert_eq!(parts(formula), Some(wanted), "{formula}");
        }
        assert!(reads("NOW()").unwrap().is_changing);
        assert!(!reads("SUM(A1)").unwrap().is_changing);
    }

    #[test]
    fn what_a_formula_does_not_say_is_not_guessed() {
        for formula in [
            "INDIRECT(\"B2\")",
            "OFFSET(A1, 1, 1)",
            "rent*2",
            "TAX",
            "A1:INDEX(B1:B9, 2)",
            "INDEX(B1:B9, 2):A1",
            "Costs!rent",
            "'Costs'",
            "#REF!",
            "{1, 2}",
            "SUMIF(A1:A9, 1, B1)",
            "MINE(A1)",
            "\"open",
            "Costs!",
            "A0",
        ] {
            assert_eq!(reads(formula), None, "{formula}");
        }
    }

    #[test]
    fn an_edit_names_cells_rows_and_columns() {
        assert_eq!(named("B2"), Some(Area::cell((1, 1))));
        assert_eq!(named("B2:C5"), Some(Area::new(1..5, 1..3)));
        assert_eq!(named("3:4"), Some(Area::new(2..4, 0..END)));
        assert_eq!(named("B"), Some(Area::new(0..END, 1..2)));
        assert_eq!(named("rent"), None);
    }
}
