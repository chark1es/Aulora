//! Text functions. They count characters as UTF-16 does in Excel, so text with
//! a character of two such units is left alone.

use super::engine::{Engine, Given, Out, unknown};
use super::math::{Way, rounded};
use super::value::{Fault, Operand, Value, number_in};

const WIDE: &str = "programs count some of its characters differently";

fn characters(text: &str) -> Out<Vec<char>> {
    if text.chars().any(|c| c.len_utf16() > 1) {
        return unknown(WIDE);
    }
    Ok(text.chars().collect())
}

/// A count of characters, which may not be negative.
fn count(number: f64) -> Out<usize> {
    if number < 0.0 {
        return Err(Fault::Value.into());
    }
    Ok(number.min(1e6) as usize)
}

/// Text in another case, where that keeps its length: a few letters don't.
fn cased(text: &str, upper: bool) -> Out<String> {
    let made = if upper {
        text.to_uppercase()
    } else {
        text.to_lowercase()
    };
    if made.chars().count() != text.chars().count() {
        return unknown("programs change the case of its letters differently");
    }
    Ok(made)
}

fn proper(text: &str) -> Out<String> {
    let mut made = String::new();
    let mut inside = false;
    for c in text.chars() {
        made += &cased(&c.to_string(), !inside)?;
        inside = c.is_alphabetic();
    }
    Ok(made)
}

/// The place, from one, where a text is found, looking from `start` on.
fn found(within: &str, wanted: &str, start: f64, exact: bool) -> Out<f64> {
    let (mut within, mut wanted) = (characters(within)?, characters(wanted)?);
    if !exact {
        if wanted.iter().any(|c| matches!(c, '*' | '?' | '~')) {
            return unknown("it looks for a pattern");
        }
        let lower = |text: &[char]| cased(&text.iter().collect::<String>(), false);
        within = lower(&within)?.chars().collect();
        wanted = lower(&wanted)?.chars().collect();
    }
    if start < 1.0 || start > within.len() as f64 + 1.0 {
        return Err(Fault::Value.into());
    }
    let from = start as usize - 1;
    if wanted.is_empty() {
        return Ok(from as f64 + 1.0);
    }
    let mut places = within[from..].windows(wanted.len());
    let at = places.position(|w| w == wanted.as_slice());
    Ok((at.ok_or(Fault::Value)? + from + 1) as f64)
}

/// Replaces every time `old` stands in the text, or only the `nth`.
fn substituted(text: &str, old: &str, new: &str, nth: Option<usize>) -> String {
    let Some(nth) = nth else {
        return text.replace(old, new);
    };
    match text.match_indices(old).nth(nth - 1) {
        Some((at, _)) => format!("{}{new}{}", &text[..at], &text[at + old.len()..]),
        None => text.to_owned(),
    }
}

/// Number formats every program reads alike: `0`, `0.00`, `#,##0`, `0%`.
fn formatted(number: f64, format: &str) -> Out<String> {
    const OTHER: &str = "it uses a number format that isn't worked out here";
    let (body, percent) = match format.strip_suffix('%') {
        Some(body) => (body, true),
        None => (format, false),
    };
    let (whole, places) = body.split_once('.').unwrap_or((body, ""));
    let grouped = whole == "#,##0";
    let known = grouped || whole == "0";
    if !known || !places.bytes().all(|b| b == b'0') || body.ends_with('.') || places.len() > 9 {
        return unknown(OTHER);
    }
    let number = if percent { number * 100.0 } else { number };
    let found = rounded(number, places.len() as f64, Way::Nearest)?;
    if found.abs() >= 1e15 {
        return unknown(OTHER);
    }
    let digits = format!("{:.*}", places.len(), found.abs());
    let (whole, part) = digits.split_once('.').unwrap_or((digits.as_str(), ""));
    let mut made = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if grouped && at > 0 && (whole.len() - at).is_multiple_of(3) {
            made.push(',');
        }
        made.push(digit);
    }
    if !part.is_empty() {
        made = format!("{made}.{part}");
    }
    let sign = if found < 0.0 { "-" } else { "" };
    Ok(format!("{sign}{made}{}", if percent { "%" } else { "" }))
}

fn joined(engine: &mut Engine, given: Given, from: usize) -> Out<Vec<(bool, String)>> {
    let mut found = Vec::new();
    for at in from..given.len() {
        let operand = given.operand(engine, at)?;
        for value in engine.many(operand)?.cells {
            found.push((value == Value::Blank, engine.text(&value)?));
        }
    }
    Ok(found)
}

pub(crate) fn call(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let text = match name {
        "CONCATENATE" => {
            let mut made = String::new();
            for at in 0..given.len() {
                made += &given.text(engine, at)?;
            }
            made
        }
        "CONCAT" => {
            let each = joined(engine, given, 0)?.into_iter();
            each.map(|(_, text)| text).collect()
        }
        "TEXTJOIN" => {
            let between = given.text(engine, 0)?;
            let skips = given.truth(engine, 1)?;
            let each = joined(engine, given, 2)?.into_iter();
            let each = each.filter(|(_, text)| !(skips && text.is_empty()));
            each.map(|(_, text)| text)
                .collect::<Vec<_>>()
                .join(&between)
        }
        "LEFT" | "RIGHT" => {
            let text = characters(&given.text(engine, 0)?)?;
            let count = count(given.number_or(engine, 1, 1.0)?)?.min(text.len());
            let kept = if name == "LEFT" {
                &text[..count]
            } else {
                &text[text.len() - count..]
            };
            kept.iter().collect()
        }
        "MID" => {
            let text = characters(&given.text(engine, 0)?)?;
            let (start, length) = (given.number(engine, 1)?, given.number(engine, 2)?);
            if start < 1.0 {
                return Err(Fault::Value.into());
            }
            let rest = text.iter().skip(count(start)? - 1);
            rest.take(count(length)?).collect()
        }
        "REPLACE" => {
            let text = characters(&given.text(engine, 0)?)?;
            let (start, length) = (given.number(engine, 1)?, given.number(engine, 2)?);
            if start < 1.0 {
                return Err(Fault::Value.into());
            }
            let from = (count(start)? - 1).min(text.len());
            let to = (from + count(length)?).min(text.len());
            let (first, last): (String, String) =
                (text[..from].iter().collect(), text[to..].iter().collect());
            first + &given.text(engine, 3)? + &last
        }
        "SUBSTITUTE" => {
            let (text, old, new) = (
                given.text(engine, 0)?,
                given.text(engine, 1)?,
                given.text(engine, 2)?,
            );
            let nth = match given.len() {
                4 => Some(count(given.number(engine, 3)?)?),
                _ => None,
            };
            if nth == Some(0) {
                return Err(Fault::Value.into());
            }
            if old.is_empty() {
                text
            } else {
                substituted(&text, &old, &new, nth)
            }
        }
        "UPPER" => cased(&given.text(engine, 0)?, true)?,
        "LOWER" => cased(&given.text(engine, 0)?, false)?,
        "PROPER" => proper(&given.text(engine, 0)?)?,
        "TRIM" => {
            let text = given.text(engine, 0)?;
            let words = text.split(' ').filter(|w| !w.is_empty());
            words.collect::<Vec<_>>().join(" ")
        }
        "REPT" => {
            let text = given.text(engine, 0)?;
            let times = count(given.number(engine, 1)?)?;
            if text.len().saturating_mul(times) > 32_767 {
                return Err(Fault::Value.into());
            }
            text.repeat(times)
        }
        "TEXT" => {
            let value = given.value(engine, 0)?;
            let format = given.text(engine, 1)?;
            match value {
                Value::Number(number) => formatted(number, &format)?,
                Value::Fault(fault) => return Err(fault.into()),
                _ => return unknown("it formats something that isn't a number"),
            }
        }
        _ => return numbered(engine, name, given),
    };
    Ok(Some(Operand::One(Value::Text(text))))
}

/// Functions of text that give a number or a truth.
fn numbered(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let value = match name {
        "LEN" => Value::Number(characters(&given.text(engine, 0)?)?.len() as f64),
        "FIND" | "SEARCH" => {
            let (wanted, within) = (given.text(engine, 0)?, given.text(engine, 1)?);
            let start = given.number_or(engine, 2, 1.0)?;
            Value::Number(found(&within, &wanted, start, name == "FIND")?)
        }
        "EXACT" => Value::Bool(given.text(engine, 0)? == given.text(engine, 1)?),
        "VALUE" => match given.value(engine, 0)? {
            Value::Text(text) => Value::Number(number_in(&text)??),
            other => Value::Number(other.number()??),
        },
        _ => return Ok(None),
    };
    Ok(Some(Operand::One(value)))
}
