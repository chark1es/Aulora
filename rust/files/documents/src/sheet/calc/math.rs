//! Arithmetic of single numbers, and SUMPRODUCT.

use super::engine::{Engine, Given, Out, unknown};
use super::ops::power;
use super::rules::{NO_NUMBER, UNTOLD};
use super::stats::{Others, numbers_of};
use super::value::{Fault, Operand, Value};

/// Whether a number is a whole one but for its last bits. Programs differ on
/// which side of it they then are.
fn doubtful(number: f64) -> bool {
    let near = number.round();
    number != near && (number - near).abs() < 1e-9 * number.abs().max(1.0)
}

fn floor(number: f64) -> Out<f64> {
    if doubtful(number) {
        return unknown("programs round that number differently");
    }
    Ok(number.floor())
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Way {
    Nearest,
    Up,
    Down,
}

/// Rounded to a number of places: away from nought at the half.
pub(crate) fn rounded(number: f64, places: f64, way: Way) -> Out<f64> {
    let places = places.trunc();
    if places.abs() > 300.0 {
        return unknown("programs round that number differently");
    }
    let by = 10f64.powi(places.abs() as i32);
    let scaled = if places < 0.0 {
        number.abs() / by
    } else {
        number.abs() * by
    };
    if scaled.is_nan() || scaled >= 1e15 {
        return Ok(number);
    }
    // A decimal that isn't stored exactly counts as what it was written as.
    let near = scaled.round();
    let exact = (scaled - near).abs() <= scaled * 1e-15;
    let whole = match way {
        _ if exact => near,
        Way::Up => scaled.ceil(),
        Way::Down => scaled.floor(),
        Way::Nearest => {
            let half = scaled.floor() + 0.5;
            if (scaled - half).abs() <= scaled * 1e-15 {
                half + 0.5
            } else {
                near
            }
        }
    };
    let found = if places < 0.0 { whole * by } else { whole / by };
    Ok(found.copysign(number))
}

fn whole(number: f64) -> Out<u64> {
    let number = floor(number)?;
    if !(0.0..9e15).contains(&number) {
        return Err(Fault::Num.into());
    }
    Ok(number as u64)
}

fn divisor(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn shared(engine: &mut Engine, given: Given, least: bool) -> Out<f64> {
    let mut found: u64 = if least { 1 } else { 0 };
    for at in 0..given.len() {
        for number in numbers_of(engine, given, at, Others::Untold)? {
            let next = whole(number)?;
            found = if !least {
                divisor(found, next)
            } else if next == 0 {
                0
            } else {
                let step = next / divisor(found, next);
                let product = found.checked_mul(step).filter(|p| *p < 1 << 53);
                product.ok_or(Fault::Num)?
            };
        }
    }
    Ok(found as f64)
}

fn factorial(number: f64) -> Out<f64> {
    let last = whole(number)?;
    if last > 170 {
        return Err(Fault::Num.into());
    }
    Ok((1..=last).map(|n| n as f64).product())
}

/// The sum of products of the arguments' cells, what isn't a number counting as
/// nought.
fn products(engine: &mut Engine, given: Given) -> Out<Value> {
    let mut grids = Vec::new();
    for at in 0..given.len() {
        let node = given.node(at).ok_or(Fault::Value)?;
        let found = engine.arrayed(node)?;
        match found {
            Operand::One(Value::Fault(fault)) => return Err(fault.into()),
            // Only what an array holds is documented.
            Operand::One(Value::Bool(_)) => return unknown(UNTOLD),
            _ => {}
        }
        grids.push(engine.many(found)?);
    }
    let first = grids.first().ok_or(Fault::Value)?;
    let same =
        |g: &super::value::Grid| g.columns == first.columns && g.cells.len() == first.cells.len();
    if !grids.iter().all(same) {
        return Err(Fault::Value.into());
    }
    let mut each = Vec::with_capacity(first.cells.len());
    for at in 0..first.cells.len() {
        let mut product = 1.0;
        for grid in &grids {
            product *= match &grid.cells[at] {
                Value::Number(number) => *number,
                Value::Fault(fault) => return Err((*fault).into()),
                Value::Bool(_) => {
                    engine.note(NO_NUMBER);
                    0.0
                }
                _ => 0.0,
            };
        }
        each.push(product);
    }
    Ok(Value::of(super::stats::sum(&each)))
}

/// The nearest multiple up or down.
fn stepped(number: f64, step: f64, up: bool) -> Out<f64> {
    if number == 0.0 || (step == 0.0 && up) {
        return Ok(0.0);
    }
    if step == 0.0 {
        return Err(Fault::Div.into());
    }
    if number > 0.0 && step < 0.0 {
        return Err(Fault::Num.into());
    }
    if number < 0.0 {
        return unknown("programs round negative numbers differently");
    }
    let times = floor(number / step)?;
    let fits = times == number / step;
    Ok((if up && !fits { times + 1.0 } else { times }) * step)
}

pub(crate) fn call(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let mut n = |at: usize| given.number(engine, at);
    let number = match name {
        "ABS" => n(0)?.abs(),
        "SIGN" => {
            let number = n(0)?;
            if number == 0.0 { 0.0 } else { number.signum() }
        }
        "INT" => floor(n(0)?)?,
        "ROUND" => rounded(n(0)?, n(1)?, Way::Nearest)?,
        "ROUNDUP" => rounded(n(0)?, n(1)?, Way::Up)?,
        "ROUNDDOWN" => rounded(n(0)?, n(1)?, Way::Down)?,
        "TRUNC" => {
            let places = given.number_or(engine, 1, 0.0)?;
            rounded(given.number(engine, 0)?, places, Way::Down)?
        }
        "MOD" => {
            let (a, b) = (n(0)?, n(1)?);
            if b == 0.0 {
                return Err(Fault::Div.into());
            }
            if (a / b).abs() > 1e12 {
                return unknown("programs differ on so large a remainder");
            }
            a - b * floor(a / b)?
        }
        "QUOTIENT" => {
            let (a, b) = (n(0)?, n(1)?);
            if b == 0.0 {
                return Err(Fault::Div.into());
            }
            floor((a / b).abs())?.copysign(a / b)
        }
        "POWER" => {
            let (a, b) = (n(0)?, n(1)?);
            return power(a, b).map(|v| Some(Operand::One(v)));
        }
        "SQRT" => {
            let number = n(0)?;
            if number < 0.0 {
                return Err(Fault::Num.into());
            }
            number.sqrt()
        }
        "EXP" => n(0)?.exp(),
        "LN" | "LOG10" | "LOG" => {
            let number = n(0)?;
            let base = if name == "LOG" {
                given.number_or(engine, 1, 10.0)?
            } else {
                10.0
            };
            if number <= 0.0 || base <= 0.0 {
                return Err(Fault::Num.into());
            }
            if base == 1.0 {
                return Err(Fault::Div.into());
            }
            match name {
                "LN" => number.ln(),
                _ if base == 10.0 => number.log10(),
                _ => number.ln() / base.ln(),
            }
        }
        "PI" => std::f64::consts::PI,
        "SIN" => n(0)?.sin(),
        "COS" => n(0)?.cos(),
        "TAN" => n(0)?.tan(),
        "ASIN" | "ACOS" => {
            let number = n(0)?;
            if number.abs() > 1.0 {
                return Err(Fault::Num.into());
            }
            if name == "ASIN" {
                number.asin()
            } else {
                number.acos()
            }
        }
        "ATAN" => n(0)?.atan(),
        "ATAN2" => {
            let (x, y) = (n(0)?, n(1)?);
            if x == 0.0 && y == 0.0 {
                return Err(Fault::Div.into());
            }
            y.atan2(x)
        }
        "DEGREES" => n(0)?.to_degrees(),
        "RADIANS" => n(0)?.to_radians(),
        "EVEN" | "ODD" => {
            let number = n(0)?;
            let size = number.abs();
            let up = if name == "EVEN" {
                (size / 2.0).ceil() * 2.0
            } else {
                ((size - 1.0).max(0.0) / 2.0).ceil() * 2.0 + 1.0
            };
            if doubtful(size) {
                return unknown("programs round that number differently");
            }
            if number == 0.0 {
                up
            } else {
                up.copysign(number)
            }
        }
        "ISEVEN" | "ISODD" => {
            let odd = whole(n(0)?.abs())? % 2 == 1;
            let found = Value::Bool(odd == (name == "ISODD"));
            return Ok(Some(Operand::One(found)));
        }
        "FACT" => factorial(n(0)?)?,
        "COMBIN" => {
            let (all, some) = (whole(n(0)?)?, whole(n(1)?)?);
            if some > all || all > 1000 {
                return if some > all {
                    Err(Fault::Num.into())
                } else {
                    unknown("it takes too much work")
                };
            }
            let some = some.min(all - some);
            // Each step is a whole number of its own.
            let step = |found: f64, k: u64| (found * (all - some + k) as f64 / k as f64).round();
            let found = (1..=some).fold(1.0, step);
            if found >= 9e15 {
                return unknown("programs round that number differently");
            }
            found
        }
        "GCD" => shared(engine, given, false)?,
        "LCM" => shared(engine, given, true)?,
        "CEILING" => stepped(n(0)?, n(1)?, true)?,
        "FLOOR" => stepped(n(0)?, n(1)?, false)?,
        "SUMPRODUCT" => return products(engine, given).map(|v| Some(Operand::One(v))),
        "SLN" => {
            let (cost, left, life) = (n(0)?, n(1)?, n(2)?);
            if life == 0.0 {
                return Err(Fault::Div.into());
            }
            (cost - left) / life
        }
        "PMT" | "FV" | "PV" | "NPER" => annuity(engine, name, given)?,
        "NPV" => {
            let rate = n(0)?;
            if rate == -1.0 {
                return Err(Fault::Div.into());
            }
            let mut flows = Vec::new();
            for at in 1..given.len() {
                flows.extend(numbers_of(engine, given, at, Others::InCells)?);
            }
            let now = (1..).zip(&flows);
            let now: Vec<f64> = now.map(|(n, f)| f / (1.0 + rate).powi(n)).collect();
            super::stats::sum(&now)
        }
        _ => return Ok(None),
    };
    Ok(Some(Operand::One(Value::of(number))))
}

/// Loans and savings: a rate, periods, a payment, and values now and later.
fn annuity(engine: &mut Engine, name: &str, given: Given) -> Out<f64> {
    let (rate, second, third) = (
        given.number(engine, 0)?,
        given.number(engine, 1)?,
        given.number(engine, 2)?,
    );
    let fourth = given.number_or(engine, 3, 0.0)?;
    let start = given.number_or(engine, 4, 0.0)? != 0.0;
    let due = if start { 1.0 + rate } else { 1.0 };
    let grown = |periods: f64| (1.0 + rate).powf(periods);
    if rate <= -1.0 {
        return unknown("programs differ on so low a rate");
    }
    Ok(match (name, rate == 0.0) {
        ("PMT", _) if second == 0.0 => return Err(Fault::Num.into()),
        ("PMT", true) => -(third + fourth) / second,
        ("PMT", false) => {
            let growth = grown(second);
            -(fourth + third * growth) * rate / ((growth - 1.0) * due)
        }
        ("FV", true) => -(fourth + third * second),
        ("FV", false) => {
            let growth = grown(second);
            -(fourth * growth + third * due * (growth - 1.0) / rate)
        }
        ("PV", true) => -(fourth + third * second),
        ("PV", false) => {
            let growth = grown(second);
            -(fourth + third * due * (growth - 1.0) / rate) / growth
        }
        (_, true) if second == 0.0 => return Err(Fault::Div.into()),
        (_, true) => -(third + fourth) / second,
        (_, false) => {
            let payment = second * due / rate;
            let ratio = (payment - fourth) / (payment + third);
            if ratio.is_nan() || ratio <= 0.0 {
                return Err(Fault::Num.into());
            }
            ratio.ln() / (1.0 + rate).ln()
        }
    })
}
