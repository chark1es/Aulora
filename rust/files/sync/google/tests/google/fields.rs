//! `fields=a,b(c,d)`: a reply has what was asked for and nothing else.

use serde_json::{Map, Value};

/// Keep of `value` what the mask names.
pub fn masked(value: &Value, mask: &str) -> Value {
    match value {
        Value::Array(items) => items.iter().map(|item| masked(item, mask)).collect(),
        Value::Object(object) => {
            let mut kept = Map::new();
            for (name, inner) in parts(mask) {
                if let Some(found) = object.get(name) {
                    let found = match inner {
                        Some(inner) => masked(found, inner),
                        None => found.clone(),
                    };
                    kept.insert(name.to_owned(), found);
                }
            }
            Value::Object(kept)
        }
        other => other.clone(),
    }
}

/// The names at the top of a mask, each with the mask of what is inside.
fn parts(mask: &str) -> Vec<(&str, Option<&str>)> {
    let (mut found, mut depth, mut from) = (Vec::new(), 0, 0);
    let ends = mask.char_indices().chain([(mask.len(), ',')]);
    for (at, sign) in ends {
        match sign {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                let part = &mask[from..at];
                from = at + 1;
                found.push(match part.split_once('(') {
                    Some((name, inner)) => (name, inner.strip_suffix(')')),
                    None => (part, None),
                });
            }
            _ => {}
        }
    }
    found
}
