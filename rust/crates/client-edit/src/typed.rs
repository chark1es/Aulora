//! What somebody means by what they type into a cell of a workbook. A number, a percentage, an
//! amount of money, a day or a time is read as one if that is unmistakable, by the
//! [`Region`] where it isn't written in only one way. Everything else stays text.
//!
//! The field shows what a cell holds in words that are read as the same thing again.

use aulora_api::documents::{CellContent, CellFormat, SheetEdit};

use crate::{
    dates,
    numbers::{self, Beside, is_percent, parts_for, shows_same, unit},
    region::{Order, Region},
};

/// How the cell looks where something is typed, and what it held.
#[derive(Clone, Copy, Debug, Default)]
pub struct Around<'a> {
    /// The format of its numbers.
    pub format: Option<&'a str>,
    /// It holds a number already, so a long one isn't that of a telephone or a card.
    pub is_number: bool,
    pub region: Region,
    pub from_1904: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub content: CellContent,
    /// The format that the cell needs, so that it shows what was read.
    pub format: Option<String>,
}

/// A bare number without thousands that is longer than this is that of a telephone, a card or an
/// article. A program would round it, too, from sixteen digits on.
const LONGEST: usize = 11;
const DIGITS: usize = 15;
/// A number, an amount, a day or a time has fewer letters than this. Whatever is longer is a text,
/// and isn't looked at any further: somebody can paste a whole report into a cell.
const LONG: usize = 100;
/// What an amount of money is written with, in front of it or behind it.
const MONEY: [&str; 14] = [
    "€", "$", "£", "¥", "EUR", "USD", "GBP", "CHF", "SEK", "NOK", "DKK", "PLN", "CZK", "JPY",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It says nothing.
    Bare,
    Text,
    Number,
    Moment,
}

fn kind(format: Option<&str>) -> Kind {
    let Some(format) = format.filter(|own| !own.is_empty()) else {
        return Kind::Bare;
    };
    if format.eq_ignore_ascii_case("general") {
        Kind::Bare
    } else if format == "@" {
        Kind::Text
    } else if dates::is_moment(format) {
        Kind::Moment
    } else {
        Kind::Number
    }
}

/// Whether the cell shows this number as so many of a hundred.
fn in_percent(value: f64, format: Option<&str>) -> bool {
    let format = format.filter(|_| kind(format) == Kind::Number);
    format.is_some_and(|own| is_percent(value, own))
}

/// What a format writes around the digits, with everything else that isn't a condition or a
/// colour. `[$€-407]` is a sign with a language, and `[$-407]` only a language.
fn beside(format: &str) -> String {
    let mut said = String::new();
    let mut rest = format;
    while let Some((front, behind)) = rest.split_once('[') {
        said += front;
        let Some((inside, behind)) = behind.split_once(']') else {
            rest = "";
            break;
        };
        if let Some(sign) = inside.strip_prefix('$') {
            said += sign.rsplit_once('-').map_or(sign, |(sign, _)| sign);
        }
        rest = behind;
    }
    said += rest;
    said.retain(|letter| !matches!(letter, '"' | '\\'));
    said
}

/// Whether a format shows an amount in the money that somebody has typed.
fn is_in(format: &str, money: &str) -> bool {
    let said = beside(format);
    let has = |signs: &[&str]| signs.iter().any(|sign| said.contains(sign));
    match money {
        "€" | "EUR" => has(&["€", "EUR"]),
        "£" | "GBP" => has(&["£", "GBP"]),
        "¥" | "JPY" => has(&["¥", "JPY"]),
        // In a cell for Canadian dollars, a bare sign means those.
        "$" => has(&["$", "USD"]),
        "USD" => {
            let mut before = said.split('$').rev().skip(1);
            let is_bare = |front: &str| !front.ends_with(|own: char| own.is_ascii_alphabetic());
            has(&["USD", "US$"]) || before.any(is_bare)
        }
        own => has(&[own]),
    }
}

/// Digits as they are typed, and as they are read.
#[derive(Clone, Debug, PartialEq)]
struct Digits {
    /// Such as `-1234.5`.
    plain: String,
    decimals: usize,
    grouped: bool,
}

impl Digits {
    /// With the point moved by so many places. Dividing would leave a trace in the last digit.
    fn value(&self, places: i32) -> Option<f64> {
        let value: f64 = format!("{}e{places}", self.plain).parse().ok()?;
        value.is_finite().then_some(value)
    }

    /// Two digits behind the point, as money has them, or as many as there are.
    fn money(&self) -> String {
        match self.decimals {
            0 => "#,##0".into(),
            own => format!("#,##0.{}", "0".repeat(own.max(2))),
        }
    }
}

fn digits(text: &str, around: Around) -> Option<Digits> {
    let region = around.region;
    let (sign, body) = match text.strip_prefix(['-', '\u{2212}']) {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    // Which digits there are, and what stands between them.
    let alike = |letter: char| match letter {
        '\u{a0}' | '\u{202f}' => ' ',
        '’' => '\'',
        letter => letter,
    };
    let mut runs = vec![String::new()];
    let mut between = vec![];
    for letter in body.chars() {
        if letter.is_ascii_digit() {
            runs.last_mut()?.push(letter);
        } else {
            between.push(alike(letter));
            runs.push(String::new());
        }
    }
    let odd = |letter: &char| !matches!(letter, '.' | ',' | ' ' | '\'');
    if runs.iter().any(String::is_empty) || between.iter().any(odd) {
        return None;
    }
    let count: usize = runs.iter().map(String::len).sum();
    let group = region.group.map(alike);
    let mut fraction = String::new();
    if let Some((&last, others)) = between.split_last() {
        let same = others.iter().all(|own| *own == last);
        let is_fraction = if others.is_empty() {
            last == region.decimal
        } else {
            // The last one is another one than those before it, so there is only one way.
            !same && matches!(last, '.' | ',') && others.iter().all(|own| *own == others[0])
        };
        if is_fraction {
            fraction = runs.pop()?;
        } else {
            let is_address = last == '.' && runs.len() == 4;
            // A comma can stand only once in front of a fraction.
            let is_group = last == '\'' || group == Some(last) || last == ',' && !others.is_empty();
            // A telephone number is often written in threes.
            let is_telephone = last == ' ' && count > 8;
            if !same || is_address || !is_group || is_telephone {
                return None;
            }
        }
    }
    let grouped = runs.len() > 1;
    if grouped && (runs[0].len() > 3 || runs[1..].iter().any(|run| run.len() != 3)) {
        return None;
    }
    // Somebody wants to keep a nought in front.
    if runs[0].len() > 1 && runs[0].starts_with('0') || grouped && runs[0].starts_with('0') {
        return None;
    }
    let whole = runs.concat();
    let is_long = !grouped && !around.is_number && whole.len() > LONGEST;
    if is_long || count > DIGITS {
        return None;
    }
    let decimals = fraction.len();
    let point = if decimals > 0 { "." } else { "" };
    Some(Digits {
        plain: format!("{sign}{whole}{point}{fraction}"),
        decimals,
        grouped,
    })
}

/// An amount with a sign for money, and the format that shows it like this. No format if the cell
/// has one in the same money, which stays then.
fn money(text: &str, around: Around) -> Option<(f64, Option<String>)> {
    let (sign, body) = match text.strip_prefix(['-', '\u{2212}']) {
        Some(rest) => ("-", rest.trim_start()),
        None => ("", text),
    };
    MONEY.iter().find_map(|money| {
        let (rest, in_front) = match body.strip_prefix(money) {
            Some(rest) => (rest, true),
            None => (body.strip_suffix(money)?, false),
        };
        let amount = rest.trim();
        let gap = if amount.len() < rest.len() { " " } else { "" };
        // Letters stand apart, or it could be the name of an article.
        let is_joined = gap.is_empty() && money.chars().count() > 1;
        if is_joined || !sign.is_empty() && amount.starts_with(['-', '\u{2212}']) {
            return None;
        }
        let digits = digits(&format!("{sign}{amount}"), around)?;
        let own = digits.money();
        let format = match in_front {
            true => format!("\"{money}\"{gap}{own}"),
            false => format!("{own}{gap}\"{money}\""),
        };
        let value = digits.value(0)?;
        // Amounts below nought can have a part of their own, and that one in another money.
        let shows = around.format.map(|own| parts_for(value, own));
        let shows = shows.unwrap_or_default();
        let stays = !shows.is_empty() && shows.iter().all(|own| is_in(own, money));
        Some((value, (!stays).then_some(format)))
    })
}

/// A number that somebody types, and the format that it asks for.
fn number(text: &str, around: Around) -> Option<(f64, Option<String>)> {
    if let Some(digits) = digits(text, around) {
        let value = digits.value(0)?;
        // As in Excel, `30` means 30% where the cell shows percentages.
        if value.abs() >= 1. && in_percent(value, around.format) {
            return Some((digits.value(-2)?, None));
        }
        let zeros = "0".repeat(digits.decimals);
        let point = if zeros.is_empty() { "" } else { "." };
        let format = digits.grouped.then(|| format!("#,##0{point}{zeros}"));
        return Some((value, format.filter(|_| kind(around.format) == Kind::Bare)));
    }
    if let Some(rest) = text.strip_suffix('%') {
        let digits = digits(rest.trim_end(), around)?;
        let zeros = "0".repeat(digits.decimals);
        let point = if zeros.is_empty() { "" } else { "." };
        let value = digits.value(-2)?;
        let is_new = !in_percent(value, around.format);
        let format = is_new.then(|| format!("0{point}{zeros}%"));
        return Some((value, format));
    }
    money(text, around)
}

/// Days from 1970 on, if there is such a day.
fn day_number(year: i64, month: i64, day: i64) -> Option<i64> {
    let is_leap = year % 4 == 0 && year % 100 != 0 || year % 400 == 0;
    let last = match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=last).contains(&day) || !(1900..=9999).contains(&year) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some(era * 146_097 + days - 719_468)
}

/// A year that is written with two digits, as Excel reads it.
fn whole_year(year: i64) -> i64 {
    if year < 30 { 2000 + year } else { 1900 + year }
}

/// A day in digits.
fn day(text: &str, region: Region) -> Option<(i64, &'static str)> {
    let sign = text.chars().find(|own| !own.is_ascii_digit())?;
    let parts: Vec<&str> = text.split(sign).collect();
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let is_plain = |part: &&str| {
        matches!(part.len(), 1 | 2 | 4) && part.bytes().all(|own| own.is_ascii_digit())
    };
    if !matches!(sign, '-' | '/' | '.') || ![a, b, c].into_iter().all(is_plain) || b.len() == 4 {
        return None;
    }
    let (first, second, third): (i64, i64, i64) =
        (a.parse().ok()?, b.parse().ok()?, c.parse().ok()?);
    if a.len() == 4 {
        let is_short = c.len() < 4;
        return is_short
            .then(|| day_number(first, second, third))
            .flatten()
            .map(|day| (day, "yyyy-mm-dd"));
    }
    let order = match (sign, region.order) {
        // Whoever writes points writes the day first. Nobody does where the month is first.
        ('.', None) => Some(Order::Day),
        ('.', Some(Order::Month)) => None,
        (_, order) => order,
    };
    // `1.2.26` can be the number of a version.
    let is_padded = a.len() == 2 && b.len() == 2;
    let year = match c.len() {
        4 => third,
        2 if order.is_some() && sign != '-' && is_padded => whole_year(third),
        _ => return None,
    };
    let order = match order {
        Some(order) => order,
        // Only one of them can be the month, or both are the same.
        None if first > 12 && second <= 12 || first == second => Order::Day,
        None if second > 12 && first <= 12 => Order::Month,
        None => return None,
    };
    let (day, month, format) = match (order, sign) {
        (Order::Day, '.') => (first, second, "dd.mm.yyyy"),
        (Order::Day, '-') => (first, second, "dd-mm-yyyy"),
        (Order::Day, _) => (first, second, "dd/mm/yyyy"),
        (Order::Month, '-') => (second, first, "mm-dd-yyyy"),
        (Order::Month, _) => (second, first, "mm/dd/yyyy"),
    };
    Some((day_number(year, month, day)?, format))
}

/// A day with the name of its month: `31 May 2026` or `May 31, 2026`.
fn named_day(text: &str) -> Option<(i64, &'static str)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [first, second, year] = words.as_slice() else {
        return None;
    };
    let month = |word: &str| {
        let word = word.to_lowercase();
        let is = |name: &&str| word == **name || word.len() == 3 && name.starts_with(&word);
        MONTHS.iter().position(is).map(|at| at as i64 + 1)
    };
    let number = |word: &str, longest: usize| {
        let is_plain = word.len() <= longest && word.bytes().all(|own| own.is_ascii_digit());
        is_plain.then(|| word.parse::<i64>().ok()).flatten()
    };
    let year = number(year, 4).filter(|year| *year >= 1900)?;
    if let Some(month) = month(second) {
        let day = number(first.trim_end_matches('.'), 2)?;
        return Some((day_number(year, month, day)?, "d mmm yyyy"));
    }
    let day = number(second.strip_suffix(',').unwrap_or(second), 2)?;
    Some((day_number(year, month(first)?, day)?, "mmm d, yyyy"))
}

/// Seconds since midnight, and the format that shows them.
fn time(text: &str) -> Option<(i64, &'static str)> {
    let lower = text.to_ascii_lowercase();
    let half = ["am", "pm"].into_iter().find(|half| lower.ends_with(half));
    let clock = half.map_or(lower.as_str(), |half| {
        lower[..lower.len() - half.len()].trim_end()
    });
    let parts: Vec<&str> = clock.split(':').collect();
    let (hour, rest) = parts.split_first()?;
    let is_plain = |part: &&str| part.bytes().all(|own| own.is_ascii_digit());
    let is_whole = matches!(hour.len(), 1 | 2) && rest.iter().all(|part| part.len() == 2);
    if !matches!(rest.len(), 1 | 2) || !is_whole || !parts.iter().all(is_plain) {
        return None;
    }
    let hour: i64 = hour.parse().ok()?;
    let minute: i64 = rest[0].parse().ok()?;
    let second: i64 = rest.get(1).map_or(Some(0), |own| own.parse().ok())?;
    let hour = match half {
        None => hour,
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some("pm") => hour % 12 + 12,
        Some(_) => hour % 12,
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let format = match (rest.len(), half) {
        (1, None) => "hh:mm",
        (_, None) => "hh:mm:ss",
        (1, _) => "h:mm AM/PM",
        _ => "h:mm:ss AM/PM",
    };
    Some((hour * 3600 + minute * 60 + second, format))
}

/// A day, a time, or both.
fn moment(text: &str, around: Around) -> Option<(f64, Option<String>)> {
    let some_day = |text: &str| day(text, around.region).or_else(|| named_day(text));
    let (day, time, new) = if let Some((seconds, format)) = time(text) {
        (None, Some(seconds), format.to_owned())
    } else if let Some((day, format)) = some_day(text) {
        (Some(day), None, format.to_owned())
    } else {
        let mut gaps = text.match_indices([' ', 'T']);
        let (at, seconds, clock) = gaps.find_map(|(at, _)| {
            let (seconds, clock) = time(text[at + 1..].trim_start())?;
            Some((at, seconds, clock))
        })?;
        let (day, format) = some_day(text[..at].trim_end().trim_end_matches(','))?;
        (Some(day), Some(seconds), format!("{format} {clock}"))
    };
    // From 1970 back to the day that the workbook counts from.
    let (back, first) = if around.from_1904 {
        (24_107, 0)
    } else {
        // Programs differ on days before March 1900.
        (25_569, 61)
    };
    let days = day.map_or(Some(0), |day| Some(day + back).filter(|day| *day >= first))?;
    let value = days as f64 + time.unwrap_or(0) as f64 / 86_400.;
    // The cell keeps a format of its own that shows all of it.
    let own = around.format.unwrap_or_default().to_lowercase();
    let has_day = own.contains(['d', 'y']);
    let shows = kind(around.format) == Kind::Moment
        && has_day == day.is_some()
        && (time.is_none() || own.contains('h'));
    Some((value, (!shows).then_some(new)))
}

/// What a text means that somebody types into a cell.
pub fn read(text: &str, around: Around) -> Read {
    let plain = |content| Read {
        content,
        format: None,
    };
    if text.is_empty() {
        return plain(CellContent::Empty);
    }
    // As in Excel, this says that it is text, and isn't a part of it.
    if let Some(rest) = text.strip_prefix('\'') {
        return plain(CellContent::Text(rest.to_owned()));
    }
    let as_text = || CellContent::Text(text.to_owned());
    if kind(around.format) == Kind::Text {
        return plain(as_text());
    }
    let trimmed = text.trim();
    if let Some(formula) = trimmed.strip_prefix('=').filter(|rest| !rest.is_empty()) {
        return plain(CellContent::Formula(formula.to_owned()));
    }
    // Most texts have no digit, and there can be a million of them.
    let can_be = trimmed.len() <= LONG && trimmed.bytes().any(|own| own.is_ascii_digit());
    let found = can_be.then(|| number(trimmed, around).or_else(|| moment(trimmed, around)));
    if let Some((value, format)) = found.flatten() {
        return Read {
            content: CellContent::Number(value),
            format,
        };
    }
    plain(if trimmed.eq_ignore_ascii_case("true") {
        CellContent::Bool(true)
    } else if trimmed.eq_ignore_ascii_case("false") {
        CellContent::Bool(false)
    } else {
        as_text()
    })
}

/// The format of a cell under the name that the server has for one without any.
pub(crate) fn usual(format: Option<&str>) -> &str {
    format.filter(|own| !own.is_empty()).unwrap_or("General")
}

/// The format of the cell that a typed number is meant with: `20` is an amount, a percentage or a day
/// by that alone. Nothing if it brings one of its own.
pub(crate) fn meant_with(read: &Read, around: Around) -> Option<String> {
    let counts = matches!(read.content, CellContent::Number(_)) && read.format.is_none();
    counts.then(|| usual(around.format).to_owned())
}

/// A number with its point moved to the right, digit by digit.
fn shifted(value: f64, places: i32) -> Option<String> {
    let shown = format!("{value:e}");
    let (digits, power) = shown.split_once('e')?;
    let power: i32 = power.parse().ok()?;
    let moved: f64 = format!("{digits}e{}", power + places).parse().ok()?;
    Some(moved.to_string())
}

/// A day or a time that is read as the same one.
fn shown_moment(value: f64, around: Around) -> Option<String> {
    let format = around.format?.to_lowercase();
    let formats: &[&str] = if value < 1. && !format.contains(['d', 'y']) {
        &["hh:mm", "hh:mm:ss"]
    } else {
        &["yyyy-mm-dd", "yyyy-mm-dd hh:mm", "yyyy-mm-dd hh:mm:ss"]
    };
    formats.iter().find_map(|format| {
        let dates::Moment::Shown(text) = dates::moment(value, format, around.from_1904)? else {
            return None;
        };
        let CellContent::Number(again) = read(&text, around).content else {
            return None;
        };
        // Less than half a thousandth of a second is only how the number was written.
        ((again - value).abs() < 5e-9).then_some(text)
    })
}

/// What a cell holds, for whoever compares it with another: a number as its format says, with its
/// money or whatever else it is of, and a text that could be something else with a `'` in front, as in
/// the field for it.
pub(crate) fn said(content: &CellContent, around: Around) -> String {
    match content {
        CellContent::Number(value) => {
            let own = field(content, around);
            match around.format {
                Some(format) if kind(around.format) == Kind::Number => of(&own, *value, format),
                _ => own,
            }
        }
        CellContent::Text(_) => field(content, around),
        _ => crate::look::words(content),
    }
}

/// A number with what its format writes beside it.
fn of(number: &str, value: f64, format: &str) -> String {
    let mut parts = parts_for(value, format);
    // Where a condition decides, nobody knows here which part it is.
    if parts.len() > 1 {
        let unit = unit(format);
        return match unit.is_empty() {
            true => number.to_owned(),
            false => format!("{number}, in {unit}"),
        };
    }
    let own = parts.pop().map(|own| numbers::beside(&own));
    let Beside { front, behind, .. } = own.unwrap_or_default();
    let (sign, digits) = match number.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", number),
    };
    let first = if front.chars().count() > 1 { " " } else { "" };
    let last = if behind.is_empty() { "" } else { " " };
    format!("{sign}{front}{first}{digits}{last}{behind}")
}

/// Whether what a cell holds means the same with either format. What a formula gives isn't known
/// here, so that has to go for any number.
pub(crate) fn means_same(content: &CellContent, a: Option<&str>, b: Option<&str>) -> bool {
    let (a, b) = (usual(a), usual(b));
    if a == b {
        return true;
    }
    if dates::is_moment(a) || dates::is_moment(b) {
        // `[h]` counts all hours, and `h` only those of the day.
        let counts = |own: &str| {
            let own = own.to_lowercase();
            ["[h", "[m", "[s"].iter().any(|all| own.contains(all))
        };
        let both = dates::is_moment(a) && dates::is_moment(b);
        return both && meaning(Some(a)) == meaning(Some(b)) && counts(a) == counts(b);
    }
    match content {
        CellContent::Number(value) => shows_same(*value, a, b),
        _ => [1., -1., 0.].iter().all(|value| shows_same(*value, a, b)),
    }
}

/// What a format makes of a number, in words: a day, a time, or an amount of something.
pub(crate) fn meaning(format: Option<&str>) -> String {
    let format = usual(format);
    if !dates::is_moment(format) {
        return unit(format);
    }
    let own = format.to_lowercase();
    let has = |letters: [char; 2]| own.contains(letters);
    match (has(['d', 'y']), has(['h', 's'])) {
        (false, true) => "a time".into(),
        (true, true) => "a day and a time".into(),
        _ => "a day".into(),
    }
}

/// The step that gives a cell the format of its number. Nothing is the usual one.
pub(crate) fn numbered(sheet: &str, cell: &str, number: Option<&str>) -> SheetEdit {
    SheetEdit::FormatCells {
        sheet: sheet.to_owned(),
        range: cell.to_owned(),
        format: CellFormat {
            number: Some(usual(number).to_owned()),
            ..CellFormat::default()
        },
    }
}

/// What a typed text has become, for the one who typed it. Nothing if it reads the same.
pub fn told(text: &str, read: &Read, around: Around) -> Option<String> {
    let CellContent::Number(value) = read.content else {
        return None;
    };
    let bare = around.region.number(value);
    if text.trim() == bare {
        return None;
    }
    let format = read.format.as_deref().or(around.format);
    let shown = |format: &str| match dates::moment(value, format, around.from_1904) {
        Some(dates::Moment::Shown(text)) => Some(text),
        _ => None,
    };
    Some(match kind(format) {
        // With the name of the month, so that nobody has to wonder which number that is.
        Kind::Moment if value >= 1. && value.fract() == 0. => shown("d mmmm yyyy")?,
        Kind::Moment if value >= 1. => shown("d mmmm yyyy, hh:mm:ss")?,
        Kind::Moment => shown("hh:mm:ss")?,
        _ if in_percent(value, format) => format!("{}%, which is the number {bare}", {
            let own = shifted(value, 2)?;
            own.replace('.', around.region.decimal.encode_utf8(&mut [0; 4]))
        }),
        _ => format!("the number {bare}"),
    })
}

/// What stands in the field for something that a cell holds.
pub fn field(content: &CellContent, around: Around) -> String {
    let around = Around {
        is_number: true,
        ..around
    };
    match content {
        CellContent::Number(value) => {
            let own = match kind(around.format) {
                Kind::Moment => shown_moment(*value, around),
                _ if in_percent(*value, around.format) => shifted(*value, 2).map(|own| {
                    let own = own.replace('.', around.region.decimal.encode_utf8(&mut [0; 4]));
                    format!("{own}%")
                }),
                _ => None,
            };
            own.unwrap_or_else(|| around.region.number(*value))
        }
        CellContent::Text(text) if text.is_empty() => String::new(),
        CellContent::Text(text) => {
            let around = Around {
                is_number: false,
                ..around
            };
            if read(text, around).content == *content {
                text.clone()
            } else {
                format!("'{text}")
            }
        }
        _ => crate::look::words(content),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at<'a>(region: &str, format: &'a str) -> Around<'a> {
        Around {
            format: Some(format).filter(|own| !own.is_empty()),
            region: Region::of(region),
            ..Around::default()
        }
    }

    /// The number and the new format, or nothing for a text.
    fn read_in(region: &str, text: &str) -> Option<(f64, Option<String>)> {
        match read(text, at(region, "")) {
            Read {
                content: CellContent::Number(value),
                format,
            } => Some((value, format)),
            Read { content, format } => {
                assert_eq!((content, format), (CellContent::Text(text.into()), None));
                None
            }
        }
    }

    #[test]
    fn a_number_is_read_as_people_write_it_there() {
        for (region, text, value, format) in [
            ("en_US", "1,234.50", 1234.5, Some("#,##0.00")),
            ("en_US", "1,234", 1234., Some("#,##0")),
            ("en_US", "-0.5", -0.5, None),
            ("de_DE", "1.234,50", 1234.5, Some("#,##0.00")),
            ("de_DE", "1.234", 1234., Some("#,##0")),
            ("de_DE", "1,5", 1.5, None),
            ("fr_FR", "1 234,5", 1234.5, Some("#,##0.0")),
            ("fr_FR", "1\u{202f}234", 1234., Some("#,##0")),
            ("de_CH", "1’234.50", 1234.5, Some("#,##0.00")),
            // There is only one way to read these, wherever that is.
            ("", "1,234.50", 1234.5, Some("#,##0.00")),
            ("en_US", "1.234,50", 1234.5, Some("#,##0.00")),
            ("", "1,234,567", 1_234_567., Some("#,##0")),
            ("", "25%", 0.25, Some("0%")),
            ("de", "12,5 %", 0.125, Some("0.0%")),
            ("", "28.7%", 0.287, Some("0.0%")),
            ("en_US", "$1,234.5", 1234.5, Some("\"$\"#,##0.00")),
            ("en_US", "-$5", -5., Some("\"$\"#,##0")),
            ("de_DE", "12,50 €", 12.5, Some("#,##0.00 \"€\"")),
            ("de_CH", "CHF 1'200", 1200., Some("\"CHF\" #,##0")),
        ] {
            let wanted = Some((value, format.map(str::to_owned)));
            assert_eq!(read_in(region, text), wanted, "{text} in {region}");
        }
    }

    #[test]
    fn what_could_be_something_else_stays_text() {
        for (region, text) in [
            // Without a region a comma can be either of the two.
            ("", "1,234"),
            ("", "1,5"),
            ("en_US", "1,5"),
            ("de_DE", "1.5"),
            // Noughts in front, telephones, cards, and addresses of computers.
            ("en_US", "007"),
            ("en_US", "0,123"),
            ("en_US", "+49 30 1234"),
            ("de_DE", "030 123 456"),
            ("pl_PL", "601 123 456"),
            ("en_US", "4915112345678"),
            ("en_US", "4111 1111 1111 1111"),
            ("de_DE", "192.168.100.200"),
            ("en_US", "1e5"),
            ("en_US", "USD1"),
            ("en_US", "--5"),
            ("en_US", "5%%"),
            ("en_US", "."),
            ("en_US", "%"),
            // Days that don't say which number is the month, and those that never were.
            ("", "03/04/2026"),
            ("sv_SE", "03/04/2026"),
            ("en_US", "31/05/2026"),
            ("en_GB", "31/02/2026"),
            ("", "03/04/26"),
            ("en_US", "03.04.2026"),
            ("de_DE", "1.2.26"),
            ("en_US", "1/2"),
            ("en_US", "1899-12-31"),
            ("en_US", "1900-02-28"),
            ("en_US", "24:00"),
            ("en_US", "3:2"),
            ("en_US", "13:00 pm"),
            ("en_US", "31 Mai 2026"),
        ] {
            assert_eq!(read_in(region, text), None, "{text} in {region}");
        }
    }

    #[test]
    fn a_day_and_a_time_are_read_as_people_write_them_there() {
        let day = 46_115.; // 3 April 2026
        for (region, text, value, format) in [
            ("", "2026-04-03", day, "yyyy-mm-dd"),
            ("en_GB", "03/04/2026", day, "dd/mm/yyyy"),
            ("en_US", "04/03/2026", day, "mm/dd/yyyy"),
            ("de_DE", "3.4.2026", day, "dd.mm.yyyy"),
            ("", "03.04.2026", day, "dd.mm.yyyy"),
            ("de_DE", "03.04.26", day, "dd.mm.yyyy"),
            ("", "3 April 2026", day, "d mmm yyyy"),
            ("", "Apr 3, 2026", day, "mmm d, yyyy"),
            // Only one of the two can be a month.
            ("", "28/03/2026", day - 6., "dd/mm/yyyy"),
            ("", "03/28/2026", day - 6., "mm/dd/yyyy"),
            ("", "06:00", 0.25, "hh:mm"),
            ("", "6:00:00 PM", 0.75, "h:mm:ss AM/PM"),
            ("", "12:00 am", 0., "h:mm AM/PM"),
            ("", "2026-04-03T18:00", day + 0.75, "yyyy-mm-dd hh:mm"),
            (
                "en_US",
                "4/3/2026 6:00 pm",
                day + 0.75,
                "mm/dd/yyyy h:mm AM/PM",
            ),
        ] {
            let wanted = Some((value, Some(format.to_owned())));
            assert_eq!(read_in(region, text), wanted, "{text} in {region}");
        }
        let around = Around {
            from_1904: true,
            ..Around::default()
        };
        let read = read("2026-04-03", around);
        assert_eq!(read.content, CellContent::Number(day - 1_462.));
    }

    #[test]
    fn the_cell_has_a_say_in_it() {
        let one = |format: &str, text: &str| read(text, at("en_US", format));
        // One that is formatted as text takes nothing for a number, and no formula either.
        for text in ["25%", "007", "=1+1", "TRUE"] {
            let wanted = CellContent::Text(text.into());
            assert_eq!(one("@", text).content, wanted, "{text}");
        }
        assert_eq!(one("", "'25%").content, CellContent::Text("25%".into()));
        let number = |format: &str, text: &str| {
            let read = one(format, text);
            (read.content, read.format)
        };
        // One that shows percentages takes a bare number for one, as Excel does.
        assert_eq!(number("0.0%", "30"), (CellContent::Number(0.3), None));
        assert_eq!(number("0.0%", "0.3"), (CellContent::Number(0.3), None));
        assert_eq!(number("0%", "12.5%"), (CellContent::Number(0.125), None));
        // Not one that only writes such a sign behind it, or shows them only below nought.
        for format in ["0.00\"%\"", "0.00\\%", "0.00;0.00%"] {
            assert_eq!(number(format, "25"), (CellContent::Number(25.), None));
            let percent = Some("0%".to_owned());
            assert_eq!(number(format, "25%"), (CellContent::Number(0.25), percent));
        }
        assert_eq!(
            number("0.00;0.00%", "-25"),
            (CellContent::Number(-0.25), None)
        );
        // Its own format stays if it shows what was typed.
        let day = CellContent::Number(46_115.);
        assert_eq!(number("d mmm yy", "2026-04-03"), (day.clone(), None));
        let format = Some("yyyy-mm-dd".to_owned());
        assert_eq!(number("0.00", "2026-04-03"), (day.clone(), format.clone()));
        assert_eq!(number("hh:mm", "2026-04-03"), (day, format));
    }

    #[test]
    fn an_amount_stays_in_the_money_that_it_was_typed_in() {
        let read = |format: &str, text: &str| {
            let read = read(text, at("en_US", format));
            assert_eq!(read.content, CellContent::Number(20.), "{text} in {format}");
            read.format
        };
        for (format, text, wanted) in [
            // Another money needs another format, or 20 euros would be 20 dollars.
            ("\"$\"#,##0.00", "€20", "\"€\"#,##0"),
            ("#,##0 \"€\"", "$20", "\"$\"#,##0"),
            ("[$€-407] #,##0", "£20", "\"£\"#,##0"),
            ("[$$-409]#,##0.00", "20 EUR", "#,##0 \"EUR\""),
            ("[$CHF] #,##0", "SEK 20", "\"SEK\" #,##0"),
            ("[$CA$-1009]#,##0", "USD 20", "\"USD\" #,##0"),
            // This one names only a language.
            ("[$-409]#,##0.00", "$20", "\"$\"#,##0"),
        ] {
            assert_eq!(
                read(format, text).as_deref(),
                Some(wanted),
                "{text} in {format}"
            );
        }
        for (format, text) in [
            ("\"$\"#,##0.00", "$20"),
            ("\"$\"#,##0.00", "USD 20"),
            ("_(\"$\"* #,##0.00_)", "USD 20"),
            ("\"US$\" #,##0", "USD 20"),
            ("[$CA$-1009]#,##0", "$20"),
            ("[$€-407] #,##0", "20 EUR"),
            ("\"EUR\" #,##0", "€20"),
            ("#,##0\\ [$£-809]", "GBP 20"),
            // A bare number is one of whatever stands there.
            ("\"$\"#,##0.00", "20"),
        ] {
            assert_eq!(read(format, text), None, "{text} in {format}");
        }
    }

    #[test]
    fn an_amount_is_read_by_the_part_of_the_format_that_shows_it() {
        let read = |format: &str, text: &str| read(text, at("en_US", format)).format;
        // Dollars above nought and euros below it.
        let both = "\"$\"0;\"€\"0";
        assert_eq!(read(both, "€20").as_deref(), Some("\"€\"#,##0"));
        assert_eq!(read(both, "$20"), None);
        assert_eq!(read(both, "-€20"), None);
        assert_eq!(read(both, "-$20").as_deref(), Some("\"$\"#,##0"));
        // Without a part for those, the first one shows them too.
        assert_eq!(read("\"$\"0", "-$20"), None);
        // Nobody works out a condition here, so the format only stays if each part fits.
        assert_eq!(read("[<1000]\"$\"0;\"$\"0,\"K\"", "$20"), None);
        let decides = "[<100]\"€\"0;\"$\"0";
        assert_eq!(read(decides, "€20").as_deref(), Some("\"€\"#,##0"));
    }

    /// With the work growing by the square of its length, this wouldn't end.
    #[test]
    fn a_report_in_a_cell_is_a_text_at_once() {
        let report = "On day 1 The boats go out at 9 and come back. ".repeat(50_000);
        let content = read(&report, Around::default()).content;
        assert!(matches!(&content, CellContent::Text(text) if *text == report));
        assert_eq!(field(&content, Around::default()).len(), report.len());
        // Whatever somebody means as a day still is one, with room around it.
        let day = format!("2026-04-03{}6:00 pm", " ".repeat(40));
        assert!(matches!(
            read(&day, Around::default()).content,
            CellContent::Number(_)
        ));
    }

    #[test]
    fn what_the_field_shows_is_read_as_the_same_again() {
        let text = |own: &str| CellContent::Text(own.into());
        let third = 46_115. + 1. / 3.;
        for (region, format, content, shown) in [
            ("en_US", "", CellContent::Number(1234.5), "1234.5"),
            ("de_DE", "", CellContent::Number(1234.5), "1234,5"),
            ("de_DE", "#,##0.00", CellContent::Number(-0.25), "-0,25"),
            (
                "en_US",
                "",
                CellContent::Number(4_915_112_345_678.),
                "4915112345678",
            ),
            ("en_US", "0%", CellContent::Number(0.07), "7%"),
            ("de_DE", "0%", CellContent::Number(0.287), "28,7%"),
            ("en_US", "0.00\"%\"", CellContent::Number(25.), "25"),
            ("en_US", "0.00;0.00%", CellContent::Number(0.5), "0.5"),
            ("en_US", "0.00;0.00%", CellContent::Number(-0.5), "-50%"),
            (
                "en_US",
                "dd.mm.yyyy",
                CellContent::Number(46_115.),
                "2026-04-03",
            ),
            (
                "en_US",
                "d.m. hh:mm",
                CellContent::Number(third),
                "2026-04-03 08:00",
            ),
            ("en_US", "h:mm", CellContent::Number(0.75), "18:00"),
            ("en_US", "", text("words"), "words"),
            ("en_US", "", text("25%"), "'25%"),
            ("en_US", "@", text("25%"), "25%"),
            ("en_US", "", text("=1+1"), "'=1+1"),
            ("en_US", "", text("'a"), "''a"),
            ("en_US", "", text("4915112345678"), "4915112345678"),
            ("en_US", "", text(""), ""),
        ] {
            let around = at(region, format);
            assert_eq!(field(&content, around), shown, "{format} in {region}");
            let is_number = matches!(content, CellContent::Number(_));
            let again = read(
                shown,
                Around {
                    is_number,
                    ..around
                },
            );
            match (&again.content, &content) {
                (CellContent::Number(a), CellContent::Number(b)) => {
                    assert!((a - b).abs() < 5e-9, "{shown}");
                }
                (CellContent::Empty, _) => {}
                (again, content) => assert_eq!(again, content),
            }
            assert_eq!(again.format, None, "{shown}");
        }
        // A duration and a day that programs differ on have no such words.
        let bare = |value: f64, format| field(&CellContent::Number(value), at("", format));
        assert_eq!(bare(1.5, "[h]:mm"), "1.5");
        assert_eq!(bare(12., "yyyy-mm-dd"), "12");
    }

    #[test]
    fn a_number_that_is_compared_says_what_it_is_of() {
        for (value, format, wanted) in [
            (20., "\"$\"#,##0.00", "$20"),
            (-20., "\"$\"#,##0.00", "-$20"),
            (20., "#,##0 \"€\"", "20 €"),
            (20., "[$CHF] #,##0", "CHF 20"),
            (20., "0.00\"%\"", "20 %"),
            (0.2, "0%", "20%"),
            (20., "[<100]\"€\"0;\"$\"0", "20, in € $"),
            (20., "0.00", "20"),
            (20., "", "20"),
            (46_115., "dd.mm.yyyy", "2026-04-03"),
        ] {
            let shown = said(&CellContent::Number(value), at("en_US", format));
            assert_eq!(shown, wanted, "{format}");
        }
    }

    #[test]
    fn it_says_what_a_text_has_become() {
        let became = |region: &str, format: &str, text: &str| {
            let around = at(region, format);
            told(text, &read(text, around), around)
        };
        let is = |region: &str, format: &str, text: &str, wanted: &str| {
            assert_eq!(became(region, format, text).as_deref(), Some(wanted));
        };
        is("en_US", "", "03/04/2026", "4 March 2026");
        is("en_GB", "", "03/04/2026", "3 April 2026");
        is("", "", "2026-04-03 6:00 pm", "3 April 2026, 18:00:00");
        is("", "", "9:30", "09:30:00");
        is("de", "", "12,5%", "12,5%, which is the number 0,125");
        is("", "0%", "30", "30%, which is the number 0.3");
        is("de", "", "1.234,50 €", "the number 1234,5");
        for text in ["12.5", "words", "'25%", "=1+1", "true"] {
            assert_eq!(became("", "", text), None, "{text}");
        }
    }
}
