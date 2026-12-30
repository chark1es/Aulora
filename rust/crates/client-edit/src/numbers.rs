//! A number of a workbook as its format shows it: decimals, thousands, percent and currency. Days
//! and times are in [`dates`](crate::dates).
//!
//! What isn't understood isn't guessed. The cell then shows the bare number, as it did before.

use crate::region::Region;

/// More digits than this no program keeps.
const DIGITS: f64 = 1e15;
const MOST: usize = 30;

/// One section of a format, such as `#,##0.00 "kr"`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Shape {
    before: String,
    after: String,
    /// Digits that are always there, before the point and after it.
    whole: usize,
    least: usize,
    /// Digits after the point at most, and whether there is a point.
    most: usize,
    point: bool,
    thousands: bool,
    percent: i32,
    /// So many times a thousand is left out.
    scaled: i32,
}

/// The sections of a format, without cutting a text in it.
fn sections(format: &str) -> Vec<String> {
    let (mut all, mut quoted, mut plain) = (vec![String::new()], false, false);
    for letter in format.chars() {
        match letter {
            _ if plain => plain = false,
            '\\' | '_' | '*' if !quoted => plain = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                all.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(own) = all.last_mut() {
            own.push(letter);
        }
    }
    all
}

/// Which section shows a number, and the sign in front of it.
fn section(sections: &[String], value: f64) -> Option<(&String, &'static str)> {
    let own = |at: usize| sections.get(at).filter(|own| !own.is_empty());
    // A section for negative numbers says itself how the sign looks.
    if value < 0. {
        own(1).map_or_else(|| Some((own(0)?, "-")), |own| Some((own, "")))
    } else if value == 0. {
        Some((own(2).or(own(0))?, ""))
    } else {
        Some((own(0)?, ""))
    }
}

/// The parts of a format that can show this number: one, or all of them if a condition decides.
pub(crate) fn parts_for(value: f64, format: &str) -> Vec<String> {
    let sections = sections(format);
    let decides = |own: &String| ["[<", "[>", "[="].iter().any(|sign| own.contains(sign));
    if sections.iter().any(decides) {
        return sections;
    }
    let own = section(&sections, value).map(|(own, _)| own.clone());
    own.into_iter().collect()
}

/// What a section writes beside the digits, and whether it shows percent. Unlike a [`Shape`] it is
/// known of every section, as signs that aren't understood here are left out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Beside {
    pub front: String,
    pub behind: String,
    pub percent: bool,
}

pub(crate) fn beside(section: &str) -> Beside {
    let mut own = Beside::default();
    let (mut letters, mut is_behind) = (section.chars(), false);
    while let Some(letter) = letters.next() {
        let mut text = String::new();
        match letter {
            '0' | '#' | '?' => is_behind = true,
            '%' => own.percent = true,
            '"' => text.extend(letters.by_ref().take_while(|own| *own != '"')),
            '\\' => text.extend(letters.next()),
            '_' | '*' => {
                letters.next();
            }
            '[' => {
                let inside: String = letters.by_ref().take_while(|own| *own != ']').collect();
                if let Some(money) = inside.strip_prefix('$') {
                    text.push_str(money.split('-').next().unwrap_or_default());
                }
            }
            ' ' => text.push(' '),
            letter if letter == '$' || !letter.is_ascii() => text.push(letter),
            _ => {}
        }
        match is_behind {
            true => own.behind.push_str(&text),
            false => own.front.push_str(&text),
        }
    }
    for side in [&mut own.front, &mut own.behind] {
        // How a number below nought is written is no word.
        let words = side.trim_matches(|own: char| own.is_whitespace() || "-()".contains(own));
        *side = words.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    own
}

/// Whether a number is shown as so many of a hundred. A sign in quotes is only a word, and each part
/// of a format says it for itself.
pub(crate) fn is_percent(value: f64, format: &str) -> bool {
    let parts = parts_for(value, format);
    !parts.is_empty() && parts.iter().all(|own| beside(own).percent)
}

/// All that a format makes of a number besides rounding it.
#[derive(Debug, PartialEq, Eq)]
struct Shows {
    front: String,
    behind: String,
    percent: i32,
    scaled: i32,
    /// Whether a number below nought looks like one.
    is_signed: bool,
}

/// None if that can't be told, such as with a condition or a fraction.
fn shows(value: f64, format: &str) -> Option<Shows> {
    if format.eq_ignore_ascii_case("general") {
        return Some(Shows {
            front: String::new(),
            behind: String::new(),
            percent: 0,
            scaled: 0,
            is_signed: true,
        });
    }
    let parts = parts_for(value, format);
    let [section] = parts.as_slice() else {
        return None;
    };
    let Shape {
        percent, scaled, ..
    } = shape(section)?;
    let Beside { front, behind, .. } = beside(section);
    // One of its own for those writes the sign itself, or doesn't.
    let is_own = sections(format).get(1).is_some_and(|own| !own.is_empty());
    Some(Shows {
        front,
        behind,
        percent,
        scaled,
        is_signed: value >= 0. || !is_own || section.contains(['-', '(']),
    })
}

/// Whether two formats say the same of a number: as much, and of the same. Not if nobody can tell.
pub(crate) fn shows_same(value: f64, a: &str, b: &str) -> bool {
    a == b || shows(value, a).is_some_and(|own| shows(value, b) == Some(own))
}

/// All words and signs that a format can write beside a number, such as its money.
pub(crate) fn unit(format: &str) -> String {
    let mut all: Vec<String> = vec![];
    for section in sections(format) {
        let Beside {
            front,
            behind,
            percent,
        } = beside(&section);
        let percent = if percent { "percent" } else { "" };
        for own in [front.as_str(), behind.as_str(), percent] {
            if !own.is_empty() && all.iter().all(|known| known != own) {
                all.push(own.to_owned());
            }
        }
    }
    all.join(" ")
}

/// `None` if there is something in it that isn't understood, such as a condition or a fraction.
fn shape(section: &str) -> Option<Shape> {
    let mut own = Shape::default();
    let (mut letters, mut digits, mut ended) = (section.chars().peekable(), 0, false);
    while let Some(letter) = letters.next() {
        let mut text = String::new();
        match letter {
            '0' | '#' | '?' => {
                // Digits with something between them, such as a telephone number.
                if ended {
                    return None;
                }
                digits += 1;
                if own.point {
                    own.most += 1;
                    own.least = if letter == '0' { own.most } else { own.least };
                } else {
                    own.whole += usize::from(letter == '0' || own.whole > 0);
                }
                continue;
            }
            '.' if !own.point && !ended => {
                own.point = true;
                continue;
            }
            ',' if digits > 0 && !ended => {
                // Between digits it parts thousands, and behind them it leaves them out.
                let mut commas = 1;
                while letters.next_if_eq(&',').is_some() {
                    commas += 1;
                }
                if matches!(letters.peek(), Some('0' | '#' | '?')) && !own.point {
                    own.thousands = true;
                } else {
                    own.scaled += commas;
                }
                continue;
            }
            '%' => {
                own.percent += 1;
                text.push('%');
            }
            '"' => text.extend(letters.by_ref().take_while(|own| *own != '"')),
            '\\' => text.extend(letters.next()),
            '_' => {
                letters.next()?;
                text.push(' ');
            }
            '*' => {
                letters.next()?;
            }
            '[' => {
                let inside: String = letters.by_ref().take_while(|own| *own != ']').collect();
                if let Some(money) = inside.strip_prefix('$') {
                    text.push_str(money.split('-').next().unwrap_or_default());
                } else if inside.starts_with(['<', '>', '=']) {
                    return None;
                }
                // Otherwise it is a colour.
            }
            // Scientific, a fraction, a text or a day.
            letter if letter.is_ascii_alphabetic() || matches!(letter, '/' | '@') => return None,
            letter => text.push(letter),
        }
        ended |= digits > 0 || own.point;
        if ended {
            own.after.push_str(&text);
        } else {
            own.before.push_str(&text);
        }
    }
    (digits > 0 && own.most <= MOST).then_some(own)
}

/// The digits of a number that isn't negative, as programs round: the half away from nought, and
/// by the fifteen digits that they keep.
fn digits(number: f64, shape: &Shape) -> (String, String) {
    let scaled = number * 100_f64.powi(shape.percent) / 1000_f64.powi(shape.scaled);
    let step = 10_f64.powi(shape.most.min(15) as i32);
    let near = scaled * step * (1. + 4. * f64::EPSILON);
    let rounded = if near < DIGITS {
        (near + 0.5).floor() / step
    } else {
        scaled
    };
    let all = format!("{rounded:.*}", shape.most);
    let (whole, rest) = all.split_once('.').unwrap_or((&all, ""));
    let whole = whole.trim_start_matches('0');
    let mut rest = rest.to_owned();
    while rest.len() > shape.least && rest.ends_with('0') {
        rest.pop();
    }
    (format!("{whole:0>0$}", shape.whole), rest)
}

fn parted(whole: &str, group: char) -> String {
    let mut shown = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at).is_multiple_of(3) {
            shown.push(group);
        }
        shown.push(digit);
    }
    shown
}

/// How a number is shown with this format, as people write it there. Nothing if the number itself is all that can be shown.
pub fn number(value: f64, format: &str, region: Region) -> Option<String> {
    if !value.is_finite() || value.abs() >= DIGITS || format.eq_ignore_ascii_case("general") {
        return None;
    }
    let sections = sections(format);
    let (section, sign) = section(&sections, value)?;
    let shape = shape(section)?;
    let (whole, rest) = digits(value.abs(), &shape);
    let whole = if shape.thousands {
        parted(&whole, region.group.unwrap_or(','))
    } else {
        whole
    };
    let point = shape.point.then(|| region.decimal.to_string());
    let point = point.unwrap_or_default();
    // What is rounded to nought has no sign.
    let is_none = !(whole.clone() + &rest).contains(|own: char| matches!(own, '1'..='9'));
    let sign = if is_none { "" } else { sign };
    let Shape { before, after, .. } = &shape;
    Some(format!("{sign}{before}{whole}{point}{rest}{after}"))
}

/// The format with one digit more or fewer behind the point. Nothing if it has none for numbers,
/// or no such digit.
pub fn decimals(format: &str, more: bool) -> Option<String> {
    let format = match format {
        "" | "General" => "0",
        format => format,
    };
    let changed = sections(format).into_iter().map(|section| {
        let own = shape(&section)?;
        // Behind the last digit, and not behind one in a text.
        let (mut quoted, mut last) = (false, None);
        for (at, letter) in section.char_indices() {
            match letter {
                '"' => quoted = !quoted,
                '0' | '#' | '?' | '.' if !quoted => last = Some(at + 1),
                _ => {}
            }
        }
        let last = last?;
        let (front, back) = section.split_at(last);
        Some(if more {
            if own.most >= 9 {
                return None;
            }
            format!("{front}{}0{back}", if own.point { "" } else { "." })
        } else {
            let less = own.most.checked_sub(1)?;
            let front = &front[..front.len() - 1];
            let front = if less == 0 {
                front.trim_end_matches('.')
            } else {
                front
            };
            format!("{front}{back}")
        })
    });
    changed.collect::<Option<Vec<_>>>().map(|all| all.join(";"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_look_as_their_format_says() {
        for (value, format, wanted) in [
            (1234.5, "#,##0.00", "1,234.50"),
            (1_234_567.891, "#,##0", "1,234,568"),
            (0.256, "0%", "26%"),
            (0.256, "0.00%", "25.60%"),
            (12.5, "#,##0.00 \"€\"", "12.50 €"),
            (-12.5, "\"$\"#,##0.00", "-$12.50"),
            (
                -12.5,
                "[$€-407] #,##0.00;[Red]([$€-407] #,##0.00)",
                "(€ 12.50)",
            ),
            (0., "0.00;-0.00;\"none yet\"0", "none yet0"),
            (7., "000", "007"),
            (0.5, "#.##", ".5"),
            (2., "0.0#", "2.0"),
            (1_500_000., "0.0,,\" M\"", "1.5 M"),
            // Rounded as people do, although the number is a little less inside.
            (1.005, "0.00", "1.01"),
            (2.5, "0", "3"),
            (-0.001, "0.00", "0.00"),
            (1234.5, "_-* #,##0.00_-", " 1,234.50 "),
            (-1234.5, "#,##0.00_);(#,##0.00)", "(1,234.50)"),
        ] {
            let shown = number(value, format, Region::default());
            assert_eq!(shown.as_deref(), Some(wanted), "{format}");
        }
    }

    #[test]
    fn a_percent_sign_counts_only_where_it_means_that() {
        for (value, format, wanted) in [
            (25., "0%", true),
            (25., "0.00\" \"%", true),
            (25., "0.00\"%\"", false),
            (25., "0.00\\%", false),
            (25., "0_%", false),
            (25., "0*%", false),
            (25., "[$%-409]0", false),
            // Each part for its own numbers.
            (25., "0.00;0.00%", false),
            (-25., "0.00;0.00%", true),
            (0., "0%;-0%;0", false),
            (-25., "0%", true),
            // Nobody works out a condition here.
            (25., "[<1]0%;0", false),
            (25., "[<1]0%;0.0%", true),
        ] {
            assert_eq!(is_percent(value, format), wanted, "{value} as {format}");
            // The cell shows a hundred times as much if, and only if, it is one.
            if let Some(shown) = number(value, format, Region::default()) {
                assert_eq!(shown.contains("2500"), wanted, "{shown} as {format}");
            }
        }
    }

    #[test]
    fn a_format_says_what_its_numbers_are_of() {
        for (format, wanted) in [
            ("General", ""),
            ("#,##0.00", ""),
            ("0.00;[Red]-0.00", ""),
            ("\"$\"#,##0.00", "$"),
            ("[$€-407] #,##0", "€"),
            ("#,##0.00\\ \"€\"", "€"),
            (
                "_(\"$\"* #,##0.00_);_(\"$\"* (#,##0.00);_(\"$\"* \"-\"??_);_(@_)",
                "$",
            ),
            ("\"$\"0;\"€\"0", "$ €"),
            ("0 \"kg of  tea\"", "kg of tea"),
            ("0.0%", "percent"),
            ("0.0\"%\"", "%"),
        ] {
            assert_eq!(unit(format), wanted, "{format}");
        }
    }

    #[test]
    fn two_formats_say_the_same_only_if_the_number_comes_to_the_same() {
        for (value, a, b, wanted) in [
            (25., "General", "0.00", true),
            (
                25.,
                "\"$\"#,##0",
                "_(\"$\"* #,##0.00_);_(\"$\"* (#,##0.00)",
                true,
            ),
            (0.25, "0%", "0.00%", true),
            // A hundred times as much, or a thousandth.
            (0.25, "0.00%", "0.00\"%\"", false),
            (25., "0\"%\"", "0%", false),
            (2500., "0", "0,", false),
            // Both have the same signs, each for other numbers.
            (25., "\"$\"0;\"€\"0", "\"€\"0;\"$\"0", false),
            (25., "\"$\"0;\"€\"0", "\"$\"0;\"$\"0", true),
            (-25., "\"$\"0;\"€\"0", "\"$\"0", false),
            // Five below nought without its sign.
            (-5., "0", "0;0", false),
            (-5., "0", "0;(0)", true),
            // Nobody works these out here.
            (25., "0", "[<10]0;0.0", false),
            (25., "0", "# ?/?", false),
            (25., "# ?/?", "# ?/?", true),
        ] {
            assert_eq!(shows_same(value, a, b), wanted, "{value}: {a} {b}");
        }
    }

    #[test]
    fn numbers_look_as_people_write_them_there() {
        for (region, wanted) in [("de_DE", "1.234,50 €"), ("fr_FR", "1\u{a0}234,50 €")] {
            let shown = number(1234.5, "#,##0.00 \"€\"", Region::of(region));
            assert_eq!(shown.as_deref(), Some(wanted));
        }
    }

    #[test]
    fn what_is_not_understood_shows_the_bare_number() {
        for format in [
            "General",
            "",
            "@",
            "# ?/?",
            "0.00E+00",
            "yyyy-mm-dd",
            "[>100]0;0.0",
            "000-0000",
            "\"only words\"",
        ] {
            assert_eq!(number(5., format, Region::default()), None, "{format}");
        }
        assert_eq!(number(f64::NAN, "0", Region::default()), None);
        assert_eq!(number(1e300, "0", Region::default()), None);
    }

    #[test]
    fn digits_behind_the_point_come_and_go() {
        for (format, more, wanted) in [
            ("General", true, Some("0.0")),
            ("#,##0", true, Some("#,##0.0")),
            ("#,##0.00 \"0 €\"", true, Some("#,##0.000 \"0 €\"")),
            ("0.0%", false, Some("0%")),
            ("0.00;-0.00", false, Some("0.0;-0.0")),
            ("0", false, None),
            ("yyyy", true, None),
            ("0.000000000", true, None),
        ] {
            assert_eq!(decimals(format, more).as_deref(), wanted, "{format}");
        }
    }
}
