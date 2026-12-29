//! Who may see a conflicted copy: nobody that may not see the original, for no
//! longer and with no more than they have there. What cannot be shown to be
//! equal is not equal.

use crate::drive::{Grantee, Permission, Role};
use serde::{Deserialize, Serialize};

/// How long a change of who may see the original can go unnoticed, if Drive's log
/// does not show it: every copy is looked at this often.
pub const LEARN_MS: i64 = 60 * 60_000;
/// How long it can take from then until the copy follows, while Drive answers and a
/// worker runs. A job in hand has at most 10 minutes left, or 11 for the proof of an
/// upload, and one request over. A worker that died holds the copy for 130 seconds.
/// The look itself has 10 minutes. Nothing is sent to the copy in the meantime.
pub const ACT_MS: i64 = 30 * 60_000;

/// Access as it is compared: who, with what role, until when.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Access {
    pub who: Grantee,
    pub role: Role,
    pub expires: Option<String>,
    /// A domain's or everybody's grant that also shows up in search.
    pub discoverable: bool,
}

/// What a reader of the original gets on the copy. Whoever owns or organizes the
/// original may edit the copy and no more: the copy stays its holder's.
fn on_copy(role: Role) -> Role {
    match role {
        Role::Owner | Role::Organizer | Role::FileOrganizer => Role::Writer,
        role => role,
    }
}

/// Whether a time is over. One that cannot be read is taken to be.
fn over(expires: Option<&str>, now: &str) -> bool {
    expires.is_some_and(|at| !super::account::before(Some(now), Some(at)))
}

/// The access that everyone but the grant holder has, once each: the most that
/// any of their grants gives. Direct, inherited and group grants count alike.
/// `holder` is the holder's address, in whatever case.
pub fn wanted(original: &[Permission], holder: &str, now: &str) -> Vec<Access> {
    let mut wanted: Vec<Access> = Vec::new();
    for permission in original {
        if is_holder(&permission.who, holder) || over(permission.expires.as_deref(), now) {
            continue;
        }
        let access = Access {
            who: permission.who.clone(),
            role: on_copy(permission.role),
            expires: permission.expires.clone(),
            discoverable: permission.discoverable,
        };
        match wanted.iter_mut().find(|a| a.who == access.who) {
            Some(known) => *known = more(known.clone(), access),
            None => wanted.push(access),
        }
    }
    wanted.sort();
    wanted
}

/// The stronger role, and between equal roles the one that lasts longer. The
/// weaker one ends with it, which can only take access away early.
fn more(a: Access, b: Access) -> Access {
    let longer = match (&a.expires, &b.expires) {
        (None, _) => true,
        (_, None) => false,
        (Some(x), Some(y)) => !super::account::before(Some(x), Some(y)),
    };
    let keep_a = a.role > b.role || (a.role == b.role && longer);
    if keep_a { a } else { b }
}

fn is_holder(who: &Grantee, holder: &str) -> bool {
    matches!(who, Grantee::User(address) if address.eq_ignore_ascii_case(holder))
}

/// One change on the copy that brings it nearer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repair {
    Grant(Access),
    /// By the permission's ID.
    Remove(String),
}

/// What the copy's permissions lack or have too much, and whether anything there
/// is not Aulora's to remove. `ours` are the permissions Aulora made on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub repairs: Vec<Repair>,
    /// Access on the copy that nothing on the original matches, and that somebody
    /// else gave. A person has to end it.
    pub foreign: Vec<Access>,
    /// Somebody may see the original whom nobody can give the copy: Drive says no address.
    pub unnamed: bool,
}

impl Difference {
    pub fn equal(&self) -> bool {
        self.repairs.is_empty() && self.foreign.is_empty() && !self.unnamed
    }
}

/// Compare the copy with what the original gives. Removals come first, so that
/// no moment has more access than the original.
pub fn compare(
    wanted: &[Access],
    copy: &[Permission],
    ours: &[String],
    holder: &str,
    now: &str,
) -> Difference {
    let mut found = Difference::default();
    let mut met: Vec<&Access> = Vec::new();
    for permission in copy {
        if is_holder(&permission.who, holder) {
            continue;
        }
        let has = access_of(permission);
        let same = wanted.iter().find(|w| same_access(w, &has));
        match same {
            Some(want) if !met.contains(&want) => met.push(want),
            _ if ours.contains(&permission.id) => {
                found.repairs.push(Repair::Remove(permission.id.clone()));
            }
            // Over by its own time: Drive may be slow to drop it.
            _ if over(permission.expires.as_deref(), now) => {}
            Some(_) => {}
            None => found.foreign.push(has),
        }
    }
    for want in wanted.iter().filter(|w| !met.contains(w)) {
        match want.who {
            Grantee::Unnamed(_) => found.unnamed = true,
            _ => found.repairs.push(Repair::Grant(want.clone())),
        }
    }
    found
}

fn access_of(permission: &Permission) -> Access {
    Access {
        who: permission.who.clone(),
        role: permission.role,
        expires: permission.expires.clone(),
        discoverable: permission.discoverable,
    }
}

/// Whether a permission gives exactly this access.
pub fn gives(permission: &Permission, access: &Access) -> bool {
    same_access(&access_of(permission), access)
}

/// Times are compared as times: Drive may write one with another precision.
fn same_access(a: &Access, b: &Access) -> bool {
    let when = |x: &Access, y: &Access| match (&x.expires, &y.expires) {
        (None, None) => true,
        (Some(x), Some(y)) => super::account::same_time(x, y),
        _ => false,
    };
    a.who == b.who && a.role == b.role && a.discoverable == b.discoverable && when(a, b)
}

/// The earliest time at which any of this access ends.
pub fn next_expiry(wanted: &[Access]) -> Option<i64> {
    let at = |a: &Access| a.expires.as_deref().and_then(super::account::millis);
    wanted.iter().filter_map(at).min()
}

#[cfg(test)]
mod tests;
