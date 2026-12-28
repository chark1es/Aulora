//! What can't be opened is said once in the log, and again only if the reason
//! changes. The same value can be read with every request.
use aulora_crypto::Error;
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

/// The reason that was said last about each thing.
struct Said(Mutex<BTreeMap<String, String>>);

static SAID: Said = Said(Mutex::new(BTreeMap::new()));

impl Said {
    /// Whether this is news. No reason means that all is well again.
    fn news(&self, what: &str, reason: Option<&str>) -> bool {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if said.get(what).map(String::as_str) == reason {
            return false;
        }
        match reason {
            Some(reason) => said.insert(what.into(), reason.into()),
            None => said.remove(what),
        };
        true
    }
}

/// The value, or `None` with a line in the log. `what` names the value and must
/// not hold any of it.
pub(crate) fn opened(what: &str, value: Result<String, Error>) -> Option<String> {
    let reason = value.as_ref().err().map(ToString::to_string);
    if SAID.news(what, reason.as_deref()) {
        match reason {
            Some(reason) => eprintln!("{what} can't be opened: {reason}"),
            None => eprintln!("{what} can be opened again"),
        }
    }
    value.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_reason_is_news() {
        let said = Said(Mutex::new(BTreeMap::new()));
        assert!(!said.news("a", None));
        assert!(said.news("a", Some("sealed")));
        assert!(!said.news("a", Some("sealed")));
        assert!(said.news("b", Some("sealed")));
        assert!(said.news("a", Some("wrong key")));
        assert!(said.news("a", None));
        assert!(!said.news("a", None));
        assert!(said.news("a", Some("wrong key")));
    }
}
