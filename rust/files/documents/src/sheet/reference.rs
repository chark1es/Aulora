//! Parameters Excel takes only as a reference. A formula that gives one a value
//! there is one it would offer to repair the workbook over.

use super::{
    formula::{self, Item},
    lexer::{Kind, Token},
};
use crate::Refusal;

const VALUE: Refusal = Refusal("the formula gives a value where only a cell or range will do");

/// Whether the function takes only a reference as its argument number `at`.
fn wanted(name: &str, at: usize, arguments: &[&[Token]]) -> bool {
    match name {
        "COUNTIF" | "COUNTBLANK" | "ROW" | "COLUMN" | "AREAS" | "PHONETIC" | "OFFSET" => at == 0,
        "COUNTIFS" => at.is_multiple_of(2),
        "SUMIF" | "AVERAGEIF" => at == 0 || at == 2,
        "SUMIFS" | "AVERAGEIFS" | "_XLFN.MAXIFS" | "_XLFN.MINIFS" => at == 0 || at % 2 == 1,
        "RANK" | "_XLFN.RANK.EQ" | "_XLFN.RANK.AVG" | "CELL" => at == 1,
        "SUBTOTAL" => at >= 1,
        "_XLFN.AGGREGATE" => at >= 2 && !array_form(arguments),
        "DAVERAGE" | "DCOUNT" | "DCOUNTA" | "DGET" | "DMAX" | "DMIN" | "DPRODUCT" | "DSTDEV"
        | "DSTDEVP" | "DSUM" | "DVAR" | "DVARP" => at == 0 || at == 2,
        _ => false,
    }
}

/// AGGREGATE's functions 14 to 19 also take an array. Only a number written out
/// says which function is meant.
fn array_form(arguments: &[&[Token]]) -> bool {
    let first = match arguments.first() {
        Some([only]) => only.text.parse::<u8>().ok(),
        _ => None,
    };
    first.is_some_and(|n| (14..=19).contains(&n))
}

/// The parameter may be left empty.
fn optional(name: &str, at: usize) -> bool {
    matches!(name, "SUMIF" | "AVERAGEIF") && at == 2
}

fn split<'a, 't>(tokens: &'a [Token<'t>], name: usize) -> Option<Vec<&'a [Token<'t>]>> {
    let ranges = formula::arguments(tokens, name)?;
    ranges.into_iter().map(|r| tokens.get(r)).collect()
}

/// A cell, a range or a name, on this sheet or one other.
fn written(tokens: &[Token]) -> bool {
    let prefixed = tokens.get(1).is_some_and(|t| t.text == "!");
    let rest = &tokens[if prefixed { 2 } else { 0 }..];
    let whole = rest.len() == 1 || (rest.len() == 3 && rest[1].text == ":");
    let Some(mut items) = formula::scan(tokens).filter(|i| whole && i.len() == 1) else {
        return false;
    };
    match items.pop() {
        Some(Item::Area(area)) => area.sheets.is_none_or(|s| s.1.is_none()),
        Some(Item::Name { .. }) => rest.len() == 1,
        _ => false,
    }
}

/// Whether the whole of `tokens` is one call, and if so whether it can only
/// give a reference.
fn returned(tokens: &[Token]) -> bool {
    let called = tokens.get(1).is_some_and(|t| t.text == "(");
    let ends = formula::arguments(tokens, 0).and_then(|a| a.last().map(|r| r.end + 1));
    if !called || ends != Some(tokens.len()) {
        return false;
    }
    let Some(arguments) = split(tokens, 0) else {
        return false;
    };
    match tokens[0].text.to_ascii_uppercase().as_str() {
        "OFFSET" | "INDIRECT" | "INDEX" => true,
        // Left without its last result, IF gives FALSE.
        "IF" => arguments.len() == 3 && arguments[1..].iter().all(|a| is_reference(a)),
        "CHOOSE" => arguments.iter().skip(1).all(|a| is_reference(a)),
        _ => false,
    }
}

/// What Excel leaves where a referenced cell was deleted.
fn deleted(tokens: &[Token]) -> bool {
    match tokens {
        [only] => only.text == "#REF!",
        [_, bang, last] => bang.text == "!" && last.text == "#REF!",
        _ => false,
    }
}

/// A reference in parentheses, or a union of them such as `(A1,B2)`.
fn grouped(tokens: &[Token]) -> bool {
    let [open, inside @ .., close] = tokens else {
        return false;
    };
    if open.text != "(" || close.text != ")" {
        return false;
    }
    let (mut depth, mut start) = (0usize, 0);
    for (at, token) in inside.iter().enumerate() {
        match token.text {
            "(" => depth += 1,
            // Closing the first `(` early means the two ends aren't a pair.
            ")" => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            "," if depth == 0 => {
                if !is_reference(&inside[start..at]) {
                    return false;
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    is_reference(&inside[start..])
}

fn is_reference(tokens: &[Token]) -> bool {
    let table = matches!(tokens, [t] if t.kind == Kind::Bracket)
        || matches!(tokens, [_, t] if t.kind == Kind::Bracket);
    table || deleted(tokens) || written(tokens) || returned(tokens) || grouped(tokens)
}

/// Check every call in a formula whose brackets are known to match.
pub(crate) fn check(tokens: &[Token]) -> Result<(), Refusal> {
    for (at, token) in tokens.iter().enumerate() {
        let called = token.kind == Kind::Word && tokens.get(at + 1).is_some_and(|t| t.text == "(");
        if !called {
            continue;
        }
        let name = token.text.to_ascii_uppercase();
        let arguments = split(tokens, at).ok_or(VALUE)?;
        // `ROW()` has no arguments, not an empty one.
        let none = matches!(arguments[..], [only] if only.is_empty());
        for (nth, argument) in arguments.iter().enumerate() {
            let left_out = argument.is_empty() && (none || optional(&name, nth));
            if wanted(&name, nth, &arguments) && !left_out && !is_reference(argument) {
                return Err(VALUE);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unions can't be written by this editor, but real formulas hold them.
    #[test]
    fn a_union_or_group_of_references_is_a_reference() {
        let holds = |formula: &str| check(&formula::tokens(formula).unwrap()).is_ok();
        for formula in [
            "RANK(A1,(B1,B2,B3),1)",
            "COUNTBLANK(((A1)))",
            "AREAS((A1:B2,Data!C3,(D4)))",
            "SUM(Table1[Qty])+COUNTIF(Table1[Qty],1)",
        ] {
            assert!(holds(formula), "{formula}");
        }
        for formula in [
            "RANK(A1,(B1,2),1)",
            "COUNTBLANK((A1)+(B1))",
            "COUNTBLANK((1))",
            "COUNTBLANK(())",
            "AREAS((A1,))",
        ] {
            assert!(!holds(formula), "{formula}");
        }
    }
}
