//! Finding a value in a range, and the places of cells.

use super::engine::{Engine, Given, Out, unknown};
use super::ops::{compare, equal};
use super::rules::UNTOLD;
use super::stats::rising;
use super::value::{Area, Fault, Operand, Value};
use crate::sheet::address::Rect;

/// One column or row of an area, by its place.
fn line(area: Area, at: u32, column: bool) -> Area {
    let rect = if column {
        let left = area.rect.left + at;
        Rect {
            left,
            right: left,
            ..area.rect
        }
    } else {
        let top = area.rect.top + at;
        Rect {
            top,
            bottom: top,
            ..area.rect
        }
    };
    Area { rect, ..area }
}

/// The place of the first cell equal to a value.
fn exactly(engine: &mut Engine, wanted: &Value, along: Area) -> Out<Option<u32>> {
    if let Value::Text(text) = wanted
        && text.contains(['*', '?', '~'])
    {
        return unknown("it looks for a pattern");
    }
    for ((row, col), value) in engine.placed(along)? {
        if matches!(
            (&value, wanted),
            (Value::Bool(_), Value::Number(_)) | (Value::Number(_), Value::Bool(_))
        ) {
            return unknown(UNTOLD);
        }
        // An error in the range isn't what is looked for.
        let same_kind = std::mem::discriminant(&value) == std::mem::discriminant(wanted);
        if same_kind && equal(wanted, &value)? {
            return Ok(Some(row + col));
        }
    }
    Ok(None)
}

/// The place of the last cell no greater than a value, in a sorted range.
fn nearest(engine: &mut Engine, wanted: &Value, along: Area) -> Out<Option<u32>> {
    let listed = engine.placed(along)?;
    let values: Vec<Value> = listed.iter().map(|(_, v)| v.clone()).collect();
    if !rising(&values, wanted)? {
        return unknown("the range it looks in isn't sorted");
    }
    let mut found = None;
    for ((row, col), value) in listed {
        if compare(&value, wanted)?.is_gt() {
            break;
        }
        found = Some(row + col);
    }
    Ok(found)
}

fn wanted(engine: &mut Engine, given: Given) -> Out<Value> {
    match given.value(engine, 0)? {
        Value::Fault(fault) => Err(fault.into()),
        Value::Blank => unknown("it looks for a blank"),
        value => Ok(value),
    }
}

/// VLOOKUP and HLOOKUP.
fn table(engine: &mut Engine, given: Given, down: bool) -> Out<Operand> {
    let wanted = wanted(engine, given)?;
    let area = given.area(engine, 1)?;
    let at = given.number(engine, 2)?.trunc();
    let near = given.len() < 4 || given.truth(engine, 3)?;
    let most = if down { area.columns() } else { area.rows() };
    if at < 1.0 {
        return Err(Fault::Value.into());
    }
    if at > f64::from(most) {
        return Err(Fault::Ref.into());
    }
    let along = line(area, 0, down);
    let found = if near {
        nearest(engine, &wanted, along)?
    } else {
        exactly(engine, &wanted, along)?
    };
    let found = found.ok_or(Fault::Missing)?;
    let across = line(area, at as u32 - 1, down);
    Ok(Operand::Area(line(across, found, !down)))
}

fn straight(area: Area) -> Out<Area> {
    if area.rows() > 1 && area.columns() > 1 {
        return Err(Fault::Missing.into());
    }
    Ok(area)
}

fn matched(engine: &mut Engine, given: Given) -> Out<f64> {
    let wanted = wanted(engine, given)?;
    let along = straight(given.area(engine, 1)?)?;
    let way = given.number_or(engine, 2, 1.0)?;
    let found = if way == 0.0 {
        exactly(engine, &wanted, along)?
    } else if way > 0.0 {
        nearest(engine, &wanted, along)?
    } else {
        return unknown("it looks in a range sorted downwards");
    };
    Ok(f64::from(found.ok_or(Fault::Missing)?) + 1.0)
}

/// XLOOKUP, for the exact value and from the start.
fn wide(engine: &mut Engine, given: Given) -> Out<Operand> {
    let wanted = wanted(engine, given)?;
    let along = given.area(engine, 1)?;
    let from = given.area(engine, 2)?;
    let mode = given.number_or(engine, 4, 0.0)?;
    let order = given.number_or(engine, 5, 1.0)?;
    let down = along.columns() == 1;
    let even = if down {
        along.rows() == from.rows()
    } else {
        along.rows() == 1 && along.columns() == from.columns()
    };
    if !even {
        return Err(Fault::Value.into());
    }
    if mode != 0.0 || order != 1.0 {
        return unknown("it looks for the nearest value");
    }
    match exactly(engine, &wanted, along)? {
        Some(at) => Ok(Operand::Area(line(from, at, !down))),
        None if given.node(3).is_some() => given.operand(engine, 3),
        None => Err(Fault::Missing.into()),
    }
}

fn indexed(engine: &mut Engine, given: Given) -> Out<Operand> {
    if given.len() > 3 {
        return unknown("it picks one of several ranges");
    }
    let area = given.area(engine, 0)?;
    let first = given.number(engine, 1)?.trunc();
    let (row, column) = if given.len() == 3 {
        (first, given.number(engine, 2)?.trunc())
    } else if area.rows() == 1 && area.columns() > 1 {
        // One number counts along a single row.
        (1.0, first)
    } else if area.columns() == 1 {
        (first, 1.0)
    } else {
        (first, 0.0)
    };
    if row < 0.0 || column < 0.0 {
        return Err(Fault::Value.into());
    }
    if row > f64::from(area.rows()) || column > f64::from(area.columns()) {
        return Err(Fault::Ref.into());
    }
    // Nought is the whole row or column.
    let mut found = area;
    if row > 0.0 {
        found = line(found, row as u32 - 1, false);
    }
    if column > 0.0 {
        found = line(found, column as u32 - 1, true);
    }
    Ok(Operand::Area(found))
}

/// The rows and columns of a range, or of an array written out in the formula.
fn sized(engine: &mut Engine, given: Given) -> Out<(f64, f64)> {
    if let Operand::Grid(grid) = given.operand(engine, 0)? {
        return Ok((grid.rows() as f64, grid.columns as f64));
    }
    let area = given.area(engine, 0)?;
    Ok((f64::from(area.rows()), f64::from(area.columns())))
}

pub(crate) fn call(engine: &mut Engine, name: &str, given: Given) -> Out<Option<Operand>> {
    let number = match name {
        "VLOOKUP" | "HLOOKUP" => return table(engine, given, name == "VLOOKUP").map(Some),
        "XLOOKUP" => return wide(engine, given).map(Some),
        "INDEX" => return indexed(engine, given).map(Some),
        "MATCH" => matched(engine, given)?,
        "ROW" | "COLUMN" => {
            let (row, col) = if given.len() == 0 {
                (engine.home.1, engine.home.2)
            } else {
                let area = given.area(engine, 0)?;
                let one = if name == "ROW" {
                    area.rows()
                } else {
                    area.columns()
                };
                if one != 1 {
                    return unknown("a range stands where one value is needed");
                }
                (area.rect.top, area.rect.left)
            };
            f64::from(if name == "ROW" { row } else { col })
        }
        "ROWS" => sized(engine, given)?.0,
        "COLUMNS" => sized(engine, given)?.1,
        _ => return Ok(None),
    };
    Ok(Some(Operand::One(Value::Number(number))))
}
