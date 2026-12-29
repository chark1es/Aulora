//! What somebody saw when they changed something. Whoever changes a text or a list that somebody
//! else has just changed would undo that without knowing it. So a command can say what was there,
//! and it is compared under the lock of what it changes.
use crate::{Error, Result};
use std::collections::BTreeSet;

pub(crate) fn changed() -> Error {
    Error::conflict("Someone else has just changed this. Look at it again.")
}

/// Fails if there is something else `now` than what was `seen`. Whoever wants what is there already
/// changes nothing, and without `seen` nobody asked.
pub(crate) fn check_seen<T: PartialEq + ?Sized>(
    seen: Option<&T>,
    now: &T,
    wanted: &T,
) -> Result<()> {
    if seen.is_some_and(|seen| seen != now) && wanted != now {
        return Err(changed());
    }
    Ok(())
}

/// The same for a text. The blanks around it don't count: they are taken away when it is stored.
pub(crate) fn check_text(seen: Option<&str>, now: &str, wanted: &str) -> Result<()> {
    check_seen(seen.map(str::trim), now.trim(), wanted.trim())
}

/// The same for a list whose order says nothing.
pub(crate) fn check_list<T: Ord>(seen: Option<&[T]>, now: &[T], wanted: &[T]) -> Result<()> {
    let seen = seen.map(set);
    check_seen(seen.as_ref(), &set(now), &set(wanted))
}

fn set<T: Ord>(list: &[T]) -> BTreeSet<&T> {
    list.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_somebody_elses_change_is_in_the_way() {
        assert!(check_text(None, "new", "mine").is_ok());
        assert!(check_text(Some(" old "), "old", "mine").is_ok());
        assert!(check_text(Some("old"), "new", "mine").is_err());
        // Both want the same.
        assert!(check_text(Some("old"), "new", "new ").is_ok());
        assert!(check_list(Some(&[2, 1]), &[1, 2], &[1]).is_ok());
        assert!(check_list(Some(&[1, 2]), &[1], &[1, 2, 3]).is_err());
        assert!(check_list(Some(&[1, 2]), &[1], &[1]).is_ok());
    }
}
