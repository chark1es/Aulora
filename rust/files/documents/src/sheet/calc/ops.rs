//! Operators, comparisons and the logical functions.

use super::engine::{Engine, Given, Out, unknown};
use super::parse::Op;
use super::rules::{NO_NUMBER, PASSED, UNTOLD};
use super::value::{Fault, Operand, Value};
use std::cmp::Ordering;

/// Two numbers that programs take to be the same, though their last bits differ.
pub(crate) fn alike(a: f64, b: f64) -> bool {
    const APART: f64 = 1.0 / (1u64 << 48) as f64;
    a == b || (a - b).abs() < a.abs().min(b.abs()) * APART
}

/// Text without regard to case.
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn blank_as(other: &Value) -> Value {
    match other {
        Value::Text(_) => Value::Text(String::new()),
        Value::Bool(_) => Value::Bool(false),
        _ => Value::Number(0.0),
    }
}

/// How two values compare. Numbers come before text.
pub(crate) fn compare(a: &Value, b: &Value) -> Out<Ordering> {
    let (a, b) = match (a, b) {
        (Value::Fault(fault), _) | (_, Value::Fault(fault)) => return Err((*fault).into()),
        (Value::Blank, other) => (blank_as(other), other.clone()),
        (other, Value::Blank) => (other.clone(), blank_as(other)),
        _ => (a.clone(), b.clone()),
    };
    match (&a, &b) {
        (Value::Number(x), Value::Number(y)) if alike(*x, *y) => Ok(Ordering::Equal),
        (Value::Number(x), Value::Number(y)) => Ok(x.total_cmp(y)),
        (Value::Bool(x), Value::Bool(y)) => Ok(x.cmp(y)),
        (Value::Text(x), Value::Text(y)) if same_text(x, y) => Ok(Ordering::Equal),
        (Value::Text(x), Value::Text(y)) => {
            // The order of marks, blanks and accents depends on the language.
            let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric());
            if plain(x) && plain(y) {
                Ok(x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()))
            } else {
                unknown("the order of text depends on the language")
            }
        }
        (Value::Number(_), Value::Text(_)) => Ok(Ordering::Less),
        (Value::Text(_), Value::Number(_)) => Ok(Ordering::Greater),
        _ => unknown(UNTOLD),
    }
}

/// Whether two values are equal, which never depends on the language.
pub(crate) fn equal(a: &Value, b: &Value) -> Out<bool> {
    if let (Value::Text(x), Value::Text(y)) = (a, b) {
        return Ok(same_text(x, y));
    }
    Ok(compare(a, b)? == Ordering::Equal)
}

pub(crate) fn binary(op: Op, a: &Value, b: &Value) -> Out<Value> {
    match op {
        Op::Equal => return equal(a, b).map(Value::Bool),
        Op::Unequal => return equal(a, b).map(|e| Value::Bool(!e)),
        Op::Less => return Ok(Value::Bool(compare(a, b)?.is_lt())),
        Op::More => return Ok(Value::Bool(compare(a, b)?.is_gt())),
        Op::AtMost => return Ok(Value::Bool(compare(a, b)?.is_le())),
        Op::AtLeast => return Ok(Value::Bool(compare(a, b)?.is_ge())),
        Op::Join => return Ok(Value::Text(a.text()?? + &b.text()??)),
        _ => {}
    }
    let (x, y) = (a.number()??, b.number()??);
    Ok(Value::of(match op {
        Op::Add if alike(x, -y) => 0.0,
        Op::Add => x + y,
        Op::Subtract if alike(x, y) => 0.0,
        Op::Subtract => x - y,
        Op::Multiply => x * y,
        Op::Divide if y == 0.0 => return Err(Fault::Div.into()),
        Op::Divide => x / y,
        _ => return power(x, y),
    }))
}

pub(crate) fn power(x: f64, y: f64) -> Out<Value> {
    if x == 0.0 && y == 0.0 {
        return unknown("programs differ on nought to the power of nought");
    }
    if x == 0.0 && y < 0.0 {
        return Err(Fault::Div.into());
    }
    if x < 0.0 && y.fract() != 0.0 {
        return unknown("programs differ on roots of negative numbers");
    }
    Ok(Value::of(x.powf(y)))
}

/// The truth of every value the arguments hold. Text in cells and arrays is
/// passed over.
fn truths(engine: &mut Engine, given: Given) -> Out<Vec<bool>> {
    let (mut found, mut passed) = (Vec::new(), false);
    for at in 0..given.len() {
        let each = match given.operand(engine, at)? {
            Operand::One(value) => {
                found.push(value.truth()??);
                continue;
            }
            Operand::Area(area) => engine.listed(area)?,
            Operand::Grid(grid) => {
                passed |= grid.cells.iter().any(|v| matches!(v, Value::Text(_)));
                grid.cells
            }
        };
        for value in each {
            if !matches!(value, Value::Text(_) | Value::Blank) {
                found.push(value.truth()??);
            }
        }
    }
    // With nothing else in them it is an error by either rule.
    if found.is_empty() {
        return Err(Fault::Value.into());
    }
    if passed {
        engine.note(PASSED);
    }
    Ok(found)
}

/// The operand of an argument chosen by the others; nothing there is nought.
fn chosen(engine: &mut Engine, given: Given, at: usize) -> Out<Operand> {
    let found = given.operand(engine, at)?;
    Ok(match found {
        Operand::One(Value::Blank) => Operand::One(Value::Number(0.0)),
        other => other,
    })
}

pub(crate) fn logic(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let count = given.len();
    let value = match name {
        "IF" => {
            let at = if given.truth(engine, 0)? { 1 } else { 2 };
            if at >= count {
                return Ok(Some(Operand::One(Value::Bool(at == 1))));
            }
            return chosen(engine, given, at).map(Some);
        }
        "IFS" => {
            for at in (0..count.saturating_sub(1)).step_by(2) {
                if given.truth(engine, at)? {
                    return chosen(engine, given, at + 1).map(Some);
                }
            }
            return Err(Fault::Missing.into());
        }
        "SWITCH" => {
            let wanted = given.value(engine, 0)?;
            let mut at = 1;
            while at + 1 < count {
                let case = given.value(engine, at)?;
                if equal(&wanted, &case)? {
                    return chosen(engine, given, at + 1).map(Some);
                }
                at += 2;
            }
            if at < count {
                return chosen(engine, given, at).map(Some);
            }
            return Err(Fault::Missing.into());
        }
        "CHOOSE" => {
            let at = given.number(engine, 0)?.trunc();
            if at < 1.0 || at >= count as f64 {
                return Err(Fault::Value.into());
            }
            return chosen(engine, given, at as usize).map(Some);
        }
        "IFERROR" | "IFNA" => {
            let found = given.operand(engine, 0)?;
            let value = engine.one(found)?;
            let caught = match value {
                Value::Fault(fault) => name == "IFERROR" || fault == Fault::Missing,
                _ => false,
            };
            if caught {
                return chosen(engine, given, 1).map(Some);
            }
            value
        }
        "AND" => Value::Bool(truths(engine, given)?.into_iter().all(|t| t)),
        "OR" => Value::Bool(truths(engine, given)?.into_iter().any(|t| t)),
        "XOR" => {
            let on = truths(engine, given)?.into_iter().filter(|t| *t).count();
            Value::Bool(on % 2 == 1)
        }
        "NOT" => Value::Bool(!given.truth(engine, 0)?),
        "TRUE" => Value::Bool(true),
        "FALSE" => Value::Bool(false),
        "NA" => return Err(Fault::Missing.into()),
        "ISBLANK" | "ISNUMBER" | "ISTEXT" | "ISNONTEXT" | "ISLOGICAL" | "ISERROR" | "ISERR"
        | "ISNA" => {
            let found = given.value(engine, 0)?;
            let missing = found == Value::Fault(Fault::Missing);
            let fault = matches!(found, Value::Fault(_));
            if name == "ISNUMBER" && matches!(found, Value::Bool(_)) {
                engine.note(NO_NUMBER);
            }
            Value::Bool(match name {
                "ISBLANK" => found == Value::Blank,
                "ISNUMBER" => matches!(found, Value::Number(_)),
                "ISTEXT" => matches!(found, Value::Text(_)),
                "ISNONTEXT" => !matches!(found, Value::Text(_)),
                "ISLOGICAL" => matches!(found, Value::Bool(_)),
                "ISERROR" => fault,
                "ISERR" => fault && !missing,
                _ => missing,
            })
        }
        "N" => match given.value(engine, 0)? {
            Value::Fault(fault) => return Err(fault.into()),
            Value::Text(_) | Value::Blank => Value::Number(0.0),
            other => Value::Number(other.number()??),
        },
        "T" => match given.value(engine, 0)? {
            Value::Fault(fault) => return Err(fault.into()),
            Value::Text(text) => Value::Text(text),
            _ => Value::Text(String::new()),
        },
        "TODAY" | "NOW" | "RAND" | "RANDBETWEEN" | "_XLWS.RANDARRAY" => {
            return unknown("it changes every time it is worked out");
        }
        _ => return Ok(None),
    };
    Ok(Some(Operand::One(value)))
}
