//! Whether something at Google is still what the person saw, all of it. A client is shown only
//! a part of what Google says of a slide or a paragraph, and the rest goes with it too when
//! somebody removes it.
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Two that are equal stand for the same.
pub(super) type Whole = [u8; 32];

/// What is another at every look although nobody has changed anything: addresses of pictures,
/// which expire, places, which move with what stands before, and names that edits leave.
const PASSING: [&str; 5] = [
    "contentUri",
    "contentUrl",
    "endIndex",
    "namedRanges",
    "startIndex",
];

/// Everything that Google says of it.
pub(super) fn whole<'a>(parts: impl IntoIterator<Item = &'a Value>) -> Whole {
    let mut all = Sha256::new();
    for part in parts {
        add(part, &mut all);
    }
    all.finalize().into()
}

/// What it is after a change of our own. Two that were equal still are after the same change, and two
/// that weren't never become so.
pub(super) fn changed(old: &Whole, by: &impl Serialize) -> Whole {
    let mut all = Sha256::new();
    all.update(old);
    // Plain data always has a JSON form.
    all.update(serde_json::to_vec(by).unwrap_or_default());
    all.finalize().into()
}

fn add(value: &Value, all: &mut Sha256) {
    match value {
        Value::Object(map) => {
            let mut fields: Vec<_> = map.iter().collect();
            fields.retain(|(name, _)| !PASSING.contains(&name.as_str()));
            fields.sort_unstable_by_key(|(name, _)| *name);
            all.update("{");
            for (name, value) in fields {
                all.update(format!("{name:?}:"));
                add(value, all);
            }
            all.update("}");
        }
        Value::Array(items) => {
            all.update("[");
            for item in items {
                add(item, all);
            }
            all.update("]");
        }
        other => all.update(format!("{other},")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_somebody_can_have_changed_counts() {
        let picture = |id: &str, address: &str, at: u32| {
            let own = json!({"id": id, "contentUri": address});
            whole([&json!({"startIndex": at, "elements": [own], "bold": true})])
        };
        assert_eq!(picture("a", "one", 1), picture("a", "two", 9));
        assert_ne!(picture("a", "one", 1), picture("b", "one", 1));
        let (one, two) = (json!({"a": 1, "b": 2}), json!({"b": 2, "a": 1}));
        assert_eq!(whole([&one]), whole([&two]));
        assert_ne!(whole([&json!([1, 2])]), whole([&json!([12])]));
        assert_ne!(whole([&json!([[1], 2])]), whole([&json!([[1, 2]])]));
    }
}
