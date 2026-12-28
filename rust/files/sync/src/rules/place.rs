//! R14 and R15: where a revision belongs beside a push, by head observations
//! ordered by file `version` alone (E2). Each such observation says what was
//! head at one version, and stays true however stale the answer was or whoever
//! wrote it down first. Times never take part.

use serde::Serialize;

/// The versions around one push's write.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    /// The version at which the last pre-check before a send read P (v_pc).
    pub checked: Option<i64>,
    /// The version its completion stated (v_c).
    pub completed: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Place {
    /// Proven after P and before U.
    Member,
    /// Before U, but it may have been there before P and left out of S_b.
    Omission,
    /// Nothing proves that it came before U.
    Ambiguous,
    /// Proven after U: no business of this push.
    Later,
}

impl Place {
    /// The G7 that goes with a capture placed so.
    pub fn gap(self) -> Option<&'static str> {
        match self {
            Self::Omission => Some("baseline omission not excluded"),
            Self::Ambiguous => Some("ambiguous placement"),
            Self::Member | Self::Later => None,
        }
    }
}

/// `versions` are those at which the revision was head. `under_u` says that a
/// traversal listed it and the head read that closed the bracket then named U.
pub fn place(versions: &[i64], span: Span, under_u: bool) -> Place {
    let Some(completed) = span.completed else {
        return Place::Ambiguous;
    };
    if versions.iter().any(|v| *v > completed) {
        return Place::Later;
    }
    let before_u = versions.iter().any(|v| *v < completed);
    let after_p = |v: &i64| span.checked.is_some_and(|checked| *v > checked) && *v < completed;
    if versions.iter().any(after_p) {
        Place::Member
    } else if before_u || under_u {
        Place::Omission
    } else {
        Place::Ambiguous
    }
}

/// Whether one revision is proven to have been head before another ever was. A
/// head that came back after a deletion proves nothing either way.
pub fn precedes(a: &[i64], b: &[i64]) -> bool {
    matches!((a.iter().max(), b.iter().min()), (Some(a), Some(b)) if a < b)
}

#[cfg(test)]
mod tests;
