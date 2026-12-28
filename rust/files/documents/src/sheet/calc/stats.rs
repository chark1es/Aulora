//! Functions over many cells: sums, counts, averages and the like, with and
//! without a condition.

use super::engine::{Engine, Given, Out, unknown};
use super::ops::{alike, compare, same_text};
use super::parse::Op;
use super::rules::{NO_NUMBER, NUMERAL, UNTOLD};
use super::value::{Area, Fault, Operand, Value, number_in, wordy};
use std::cmp::Ordering;

/// Added so that small numbers aren't lost beside large ones.
pub(crate) fn sum(numbers: &[f64]) -> f64 {
    let (mut total, mut lost) = (0.0f64, 0.0f64);
    for &number in numbers {
        let next = total + number;
        lost += if total.abs() >= number.abs() {
            (total - next) + number
        } else {
            (number - next) + total
        };
        total = next;
    }
    if total.is_finite() {
        total + lost
    } else {
        total
    }
}

/// What a function's page says of arguments that aren't numbers.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Others {
    /// TRUE and numerals count where they are given by themselves, and are
    /// passed over in cells and arrays.
    Counted,
    /// They are passed over in cells and arrays. Of the rest Microsoft's pages
    /// say nothing, or not the same.
    InCells,
    /// Nothing is said.
    Untold,
}

/// The numbers an argument gives.
pub(crate) fn numbers_of(
    engine: &mut Engine,
    given: Given,
    at: usize,
    others: Others,
) -> Out<Vec<f64>> {
    let each = match given.operand(engine, at)? {
        Operand::One(value) => {
            let number = value.number()??;
            match value {
                Value::Bool(_) | Value::Text(_) if others != Others::Counted => {
                    return unknown("programs differ on TRUE or text given as a number here");
                }
                Value::Text(_) => engine.note(NUMERAL),
                _ => {}
            }
            return Ok(vec![number]);
        }
        Operand::Area(area) => engine.listed(area)?,
        Operand::Grid(grid) => grid.cells,
    };
    let (mut found, mut passed) = (Vec::new(), false);
    for value in each {
        match value {
            Value::Number(number) => found.push(number),
            Value::Fault(fault) => return Err(fault.into()),
            Value::Bool(_) => passed = true,
            _ => {}
        }
    }
    if passed && others == Others::Untold {
        return unknown(UNTOLD);
    }
    // An error among them is the result whatever the rule.
    if passed {
        engine.note(NO_NUMBER);
    }
    Ok(found)
}

fn numbers(engine: &mut Engine, given: Given, others: Others) -> Out<Vec<f64>> {
    let mut found = Vec::new();
    for at in 0..given.len() {
        found.extend(numbers_of(engine, given, at, others)?);
    }
    Ok(found)
}

/// COUNT and COUNTA, which errors don't stop.
fn counted(engine: &mut Engine, given: Given, any: bool) -> Out<f64> {
    let mut count = 0;
    for at in 0..given.len() {
        let each = match given.operand(engine, at)? {
            Operand::One(value) => {
                let counts = match &value {
                    Value::Number(_) | Value::Bool(_) | Value::Blank => true,
                    Value::Fault(_) => any,
                    Value::Text(text) => any || number_in(text)?.is_ok(),
                };
                count += usize::from(counts);
                continue;
            }
            Operand::Area(area) => engine.listed(area)?,
            Operand::Grid(grid) => grid.cells,
        };
        if !any && each.iter().any(|v| matches!(v, Value::Bool(_))) {
            engine.note(NO_NUMBER);
        }
        let counts = |v: &&Value| any || matches!(v, Value::Number(_));
        count += each.iter().filter(counts).count();
    }
    Ok(count as f64)
}

/// What a cell must be for a condition to hold.
enum Test {
    Number(Op, f64),
    Text(Vec<Glob>, bool),
    Bool(bool),
}

#[derive(PartialEq)]
enum Glob {
    One(char),
    AnyOne,
    Any,
}

fn pattern(text: &str) -> Vec<Glob> {
    let mut chars = text.chars().flat_map(char::to_lowercase).peekable();
    let mut found = Vec::new();
    while let Some(c) = chars.next() {
        found.push(match c {
            '~' if matches!(chars.peek(), Some('*' | '?' | '~')) => {
                Glob::One(chars.next().unwrap_or('~'))
            }
            '*' => Glob::Any,
            '?' => Glob::AnyOne,
            c => Glob::One(c),
        });
    }
    found
}

fn fits(pattern: &[Glob], text: &[char]) -> bool {
    // The last `*` met, and how much of the text it takes.
    let (mut p, mut t, mut star) = (0, 0, None);
    while t < text.len() {
        let here = match pattern.get(p) {
            Some(Glob::Any) => {
                star = Some((p, t));
                p += 1;
                continue;
            }
            Some(Glob::AnyOne) => true,
            Some(Glob::One(c)) => *c == text[t],
            None => false,
        };
        if here {
            (p, t) = (p + 1, t + 1);
        } else if let Some((at, taken)) = star {
            star = Some((at, taken + 1));
            (p, t) = (at + 1, taken + 1);
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|g| *g == Glob::Any)
}

const DOUBTFUL: &str = "programs differ on that condition";

fn test(condition: &Value) -> Out<Test> {
    let text = match condition {
        Value::Number(number) => return Ok(Test::Number(Op::Equal, *number)),
        Value::Bool(on) => return Ok(Test::Bool(*on)),
        Value::Fault(_) | Value::Blank => return unknown(DOUBTFUL),
        Value::Text(text) => text.as_str(),
    };
    let signs = [
        ("<=", Op::AtMost),
        (">=", Op::AtLeast),
        ("<>", Op::Unequal),
        ("<", Op::Less),
        (">", Op::More),
        ("=", Op::Equal),
    ];
    let found = signs
        .iter()
        .find_map(|(sign, op)| Some((*op, text.strip_prefix(sign)?)));
    let (op, rest) = found.unwrap_or((Op::Equal, text));
    if rest.is_empty() || ["true", "false"].iter().any(|b| same_text(rest, b)) {
        return unknown(DOUBTFUL);
    }
    match (number_in(rest), op) {
        (Ok(Ok(number)), op) => Ok(Test::Number(op, number)),
        _ if !wordy(rest) => unknown(DOUBTFUL),
        (_, Op::Equal) => Ok(Test::Text(pattern(rest), true)),
        (_, Op::Unequal) => Ok(Test::Text(pattern(rest), false)),
        _ => unknown(DOUBTFUL),
    }
}

impl Test {
    fn holds(&self, value: &Value) -> Out<bool> {
        Ok(match (self, value) {
            (Self::Number(op, wanted), Value::Number(number)) => {
                let order = if alike(*number, *wanted) {
                    Ordering::Equal
                } else {
                    number.total_cmp(wanted)
                };
                match op {
                    Op::Equal => order.is_eq(),
                    Op::Unequal => order.is_ne(),
                    Op::Less => order.is_lt(),
                    Op::More => order.is_gt(),
                    Op::AtMost => order.is_le(),
                    _ => order.is_ge(),
                }
            }
            (Self::Number(..), Value::Text(text)) if wordy(text) => {
                matches!(self, Self::Number(Op::Unequal, _))
            }
            (Self::Number(..), Value::Text(_)) => return unknown(DOUBTFUL),
            (Self::Number(..), Value::Bool(_)) | (Self::Bool(_), Value::Number(_)) => {
                return unknown(UNTOLD);
            }
            (Self::Number(op, _), _) => *op == Op::Unequal,
            (Self::Text(pattern, wanted), Value::Text(text)) => {
                let text: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
                fits(pattern, &text) == *wanted
            }
            (Self::Text(_, wanted), _) => !wanted,
            (Self::Bool(wanted), Value::Bool(on)) => on == wanted,
            (Self::Bool(_), _) => false,
        })
    }

    /// Whether a blank cell passes. Those aren't listed, so they are counted.
    fn blank(&self) -> bool {
        matches!(self, Self::Number(Op::Unequal, _) | Self::Text(_, false))
    }
}

/// Where every condition holds.
struct Passing {
    /// The first range, whose shape all the others have.
    shape: Area,
    /// The listed cells that pass, by their place in it.
    places: Vec<(u32, u32)>,
    /// How many blank cells pass, which have no place listed.
    blank: u64,
}

fn passing(engine: &mut Engine, given: Given, pairs: &[(usize, usize)]) -> Out<Passing> {
    let mut shape: Option<Area> = None;
    let mut tests = Vec::new();
    for &(range, condition) in pairs {
        let area = given.area(engine, range)?;
        let first = *shape.get_or_insert(area);
        if (first.rows(), first.columns()) != (area.rows(), area.columns()) {
            return Err(Fault::Value.into());
        }
        tests.push((area, test(&given.value(engine, condition)?)?));
    }
    let shape = shape.ok_or(Fault::Value)?;
    // How many conditions hold for each listed place, blanks counting where a
    // blank passes.
    let mut held: std::collections::BTreeMap<(u32, u32), Vec<(usize, bool)>> = Default::default();
    for (nth, (area, test)) in tests.iter().enumerate() {
        for (at, value) in engine.placed(*area)? {
            let holds = test.holds(&value)?;
            held.entry(at).or_default().push((nth, holds));
        }
    }
    let blank: Vec<bool> = tests.iter().map(|(_, t)| t.blank()).collect();
    let mut found = Vec::new();
    for (at, said) in &held {
        let mut each = blank.clone();
        said.iter().for_each(|&(nth, holds)| each[nth] = holds);
        if each.iter().all(|h| *h) {
            found.push(*at);
        }
    }
    let size = u64::from(shape.rows()) * u64::from(shape.columns());
    let blank = if blank.iter().all(|b| *b) {
        size - held.len() as u64
    } else {
        0
    };
    Ok(Passing {
        shape,
        places: found,
        blank,
    })
}

/// The numbers in `from`, laid over the shape, at the places that pass.
fn picked(engine: &mut Engine, from: Area, passing: &Passing) -> Out<Vec<f64>> {
    let shape = passing.shape;
    if passing.blank > 0 {
        return unknown("a blank cell passes the condition");
    }
    let rect = crate::sheet::address::Rect {
        bottom: from.rect.top + shape.rows() - 1,
        right: from.rect.left + shape.columns() - 1,
        ..from.rect
    };
    let from = Area { rect, ..from };
    let wanted: std::collections::HashSet<(u32, u32)> = passing.places.iter().copied().collect();
    let mut found = Vec::new();
    for (at, value) in engine.placed(from)? {
        match value {
            _ if !wanted.contains(&at) => {}
            Value::Number(number) => found.push(number),
            Value::Fault(fault) => return Err(fault.into()),
            Value::Bool(_) => return unknown(UNTOLD),
            _ => {}
        }
    }
    Ok(found)
}

fn conditional(engine: &mut Engine, name: &str, given: Given) -> Out<Option<f64>> {
    let pairs = |from: usize| -> Vec<(usize, usize)> {
        let firsts = (from..given.len()).step_by(2);
        firsts.map(|at| (at, at + 1)).collect()
    };
    let single = [(0, 1)];
    let (from, pairs) = match name {
        "COUNTIF" => (None, single.to_vec()),
        "COUNTIFS" => (None, pairs(0)),
        "SUMIF" | "AVERAGEIF" => {
            let from = if given.node(2).is_some() { 2 } else { 0 };
            (Some(from), single.to_vec())
        }
        "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => (Some(0), pairs(1)),
        _ => return Ok(None),
    };
    let passing = passing(engine, given, &pairs)?;
    let shape = passing.shape;
    let Some(from) = from else {
        return Ok(Some((passing.places.len() as u64 + passing.blank) as f64));
    };
    let source = given.area(engine, from)?;
    let sized = name.ends_with("IFS");
    if sized && (source.rows(), source.columns()) != (shape.rows(), shape.columns()) {
        return Err(Fault::Value.into());
    }
    let found = picked(engine, source, &passing)?;
    Ok(Some(match name {
        "SUMIF" | "SUMIFS" => sum(&found),
        "AVERAGEIF" | "AVERAGEIFS" => average(&found)?,
        "MAXIFS" => most(&found),
        _ => -most(&found.iter().map(|n| -n).collect::<Vec<_>>()),
    }))
}

fn average(numbers: &[f64]) -> Out<f64> {
    if numbers.is_empty() {
        return Err(Fault::Div.into());
    }
    Ok(sum(numbers) / numbers.len() as f64)
}

/// The largest, or nought of none.
fn most(numbers: &[f64]) -> f64 {
    let found = numbers.iter().copied().reduce(f64::max);
    found.unwrap_or(0.0)
}

fn variance(numbers: &[f64], sample: bool) -> Out<f64> {
    let count = numbers.len() as f64 - f64::from(u8::from(sample));
    if count <= 0.0 {
        return Err(Fault::Div.into());
    }
    let middle = average(numbers)?;
    let apart: Vec<f64> = numbers.iter().map(|n| (n - middle).powi(2)).collect();
    Ok(sum(&apart) / count)
}

/// The value a share of the way through the sorted numbers.
fn quantile(mut numbers: Vec<f64>, share: f64) -> Out<f64> {
    if numbers.is_empty() || !(0.0..=1.0).contains(&share) {
        return Err(Fault::Num.into());
    }
    numbers.sort_by(f64::total_cmp);
    let place = share * (numbers.len() - 1) as f64;
    let (low, part) = (place.floor() as usize, place.fract());
    let next = numbers.get(low + 1).copied().unwrap_or(numbers[low]);
    Ok(numbers[low] + part * (next - numbers[low]))
}

fn rank(engine: &mut Engine, given: Given) -> Out<f64> {
    let number = given.number(engine, 0)?;
    let all = numbers_of(engine, given, 1, Others::Untold)?;
    let rising = given.number_or(engine, 2, 0.0)? != 0.0;
    if !all.contains(&number) {
        return Err(Fault::Missing.into());
    }
    let ahead = |n: &&f64| if rising { **n < number } else { **n > number };
    Ok(all.iter().filter(ahead).count() as f64 + 1.0)
}

/// Whether the values of an area rise, or stay, from first to last and are all
/// of the kind looked for.
pub(crate) fn rising(values: &[Value], wanted: &Value) -> Out<bool> {
    let kind = std::mem::discriminant(wanted);
    if values.iter().any(|v| std::mem::discriminant(v) != kind) {
        return Ok(false);
    }
    for pair in values.windows(2) {
        if compare(&pair[0], &pair[1])?.is_gt() {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn call(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    if let Some(found) = conditional(engine, name, given)? {
        return Ok(Some(Operand::One(Value::of(found))));
    }
    let number = match name {
        "SUM" => sum(&numbers(engine, given, Others::Counted)?),
        "SUMSQ" => {
            let squares = numbers(engine, given, Others::Counted)?
                .into_iter()
                .map(|n| n * n);
            sum(&squares.collect::<Vec<_>>())
        }
        "PRODUCT" => {
            let found = numbers(engine, given, Others::Counted)?;
            if found.is_empty() {
                0.0
            } else {
                found.iter().product()
            }
        }
        "AVERAGE" => average(&numbers(engine, given, Others::InCells)?)?,
        "MAX" => most(&numbers(engine, given, Others::Counted)?),
        "MIN" => {
            let found: Vec<f64> = numbers(engine, given, Others::Counted)?
                .iter()
                .map(|n| -n)
                .collect();
            -most(&found)
        }
        "COUNT" => counted(engine, given, false)?,
        "COUNTA" => counted(engine, given, true)?,
        "COUNTBLANK" => {
            let area = given.area(engine, 0)?;
            let listed = engine.listed(area)?;
            let empty = |v: &&Value| matches!(v, Value::Text(t) if t.is_empty());
            let held = listed.len() - listed.iter().filter(empty).count();
            (u64::from(area.rows()) * u64::from(area.columns()) - held as u64) as f64
        }
        "MEDIAN" => quantile(numbers(engine, given, Others::Counted)?, 0.5)?,
        "PERCENTILE" | "PERCENTILE.INC" => {
            let share = given.number(engine, 1)?;
            quantile(numbers_of(engine, given, 0, Others::Untold)?, share)?
        }
        "QUARTILE" | "QUARTILE.INC" => {
            let quarter = given.number(engine, 1)?.trunc();
            quantile(numbers_of(engine, given, 0, Others::Untold)?, quarter / 4.0)?
        }
        "LARGE" | "SMALL" => {
            let mut found = numbers_of(engine, given, 0, Others::Untold)?;
            let place = given.number(engine, 1)?;
            if place.fract() != 0.0 {
                return unknown("programs round that place differently");
            }
            if place < 1.0 || place > found.len() as f64 {
                return Err(Fault::Num.into());
            }
            found.sort_by(f64::total_cmp);
            let place = place as usize;
            if name == "SMALL" {
                found[place - 1]
            } else {
                found[found.len() - place]
            }
        }
        "RANK" | "RANK.EQ" => rank(engine, given)?,
        "VAR" | "VAR.S" => variance(&numbers(engine, given, Others::Counted)?, true)?,
        "VARP" | "VAR.P" => variance(&numbers(engine, given, Others::Counted)?, false)?,
        "STDEV" | "STDEV.S" => variance(&numbers(engine, given, Others::Counted)?, true)?.sqrt(),
        "STDEVP" | "STDEV.P" => variance(&numbers(engine, given, Others::Counted)?, false)?.sqrt(),
        _ => return Ok(None),
    };
    Ok(Some(Operand::One(Value::of(number))))
}
