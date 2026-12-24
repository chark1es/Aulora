//! Random formulas, valid by construction, and the same broken in one place.

use rand::{Rng, rngs::StdRng};

const ATOMS: [&str; 12] = [
    "1",
    "2.5",
    "0",
    "\"a\"",
    "TRUE",
    "#N/A",
    "A1",
    "A1:A3",
    "$B$2",
    "Data!A1",
    "{1,2;3,4}",
    "{\"x\",-1}",
];
const OPERATORS: [&str; 11] = ["+", "-", "*", "/", "^", "&", "=", "<>", "<", ">=", "<="];
const PIECES: [&str; 14] = [
    ",", "(", ")", "+", "*", "%", ":", "{", "}", ";", "\"", "A1", "1", "-",
];
/// Name, fewest and most arguments, and whether the first is a range.
const FUNCTIONS: [(&str, usize, usize, bool); 9] = [
    ("SUM", 1, 4, false),
    ("MAX", 1, 3, false),
    ("IF", 2, 3, false),
    ("ROUND", 2, 2, false),
    ("ABS", 1, 1, false),
    ("AND", 1, 3, false),
    ("PI", 0, 0, false),
    ("COUNTIF", 2, 2, true),
    ("CONCATENATE", 1, 3, false),
];

fn pick<'a>(random: &mut StdRng, from: &[&'a str]) -> &'a str {
    from[random.random_range(0..from.len())]
}

fn call(random: &mut StdRng, depth: usize, out: &mut Vec<&'static str>) {
    let (name, fewest, most, ranged) = FUNCTIONS[random.random_range(0..FUNCTIONS.len())];
    out.extend([name, "("]);
    for nth in 0..random.random_range(fewest..=most) {
        if nth > 0 {
            out.push(",");
        }
        if nth == 0 && ranged {
            out.push("A1:A3");
        // Some arguments after the first are left out.
        } else if !(nth > 0 && !ranged && random.random_bool(0.1)) {
            expression(random, depth + 1, out);
        }
    }
    out.push(")");
}

fn term(random: &mut StdRng, depth: usize, out: &mut Vec<&'static str>) {
    match random.random_range(0..20) {
        0..4 if depth < 3 => call(random, depth, out),
        4..6 if depth < 3 => {
            out.push("(");
            expression(random, depth + 1, out);
            out.push(")");
        }
        6 => {
            out.push(pick(random, &["-", "+"]));
            term(random, depth, out);
        }
        7 => out.extend([pick(random, &ATOMS[..2]), "%"]),
        _ => out.push(pick(random, &ATOMS)),
    }
}

fn expression(random: &mut StdRng, depth: usize, out: &mut Vec<&'static str>) {
    term(random, depth, out);
    for _ in 0..random.random_range(0..3) {
        out.push(pick(random, &OPERATORS));
        term(random, depth, out);
    }
}

pub fn valid(random: &mut StdRng) -> Vec<&'static str> {
    let mut out = Vec::new();
    expression(random, 0, &mut out);
    out
}

/// One token removed, doubled, added, replaced or swapped with the next.
pub fn broken(random: &mut StdRng, tokens: &[&'static str]) -> Vec<&'static str> {
    let mut made = tokens.to_vec();
    let at = random.random_range(0..made.len());
    match random.random_range(0..5) {
        0 => drop(made.remove(at)),
        1 => made.insert(at, made[at]),
        2 => made.insert(at, pick(random, &PIECES)),
        3 => made[at] = pick(random, &PIECES),
        _ => {
            let next = (at + 1) % made.len();
            made.swap(at, next);
        }
    }
    made
}
