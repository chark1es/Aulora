//! What the server means, in words. They are in `aulora-client-settings`, for every client. This
//! adds only what takes the lists of an account.

use aulora_account::{Account, Lists};
use aulora_api::{Id, access::Decision};
use aulora_client_settings::words;

pub use aulora_client_settings::{
    amount::{bytes, parse_bytes, size},
    audit::{self, GROUPS},
    words::*,
};

/// What to say before a private channel becomes public.
pub const OPENED: &str = "Everybody whose roles allow it can see this channel then, with everything that was ever \
     written in it. Those who are in it stay.";

/// So many are named before a channel becomes private, besides whoever asks.
pub(crate) const NAMED: usize = 20;

/// What to say before a channel becomes private, with the people whom [`Staying`] names.
///
/// [`Staying`]: aulora_api::access::Staying
pub fn staying(people: &[Id], account: &Account) -> String {
    let others = people.iter().filter(|one| **one != account.kept.user);
    let others: Vec<&Id> = others.collect();
    let called = |one: &&Id| account.lists.called(one).to_owned();
    let mut names = vec!["You".to_owned()];
    names.extend(others.iter().take(NAMED).map(called));
    let more = others.len().saturating_sub(NAMED);
    if more > 0 {
        names.push(format!("{more} more"));
    }
    let who = match names.split_last() {
        Some((last, before)) if !before.is_empty() => {
            format!("These people stay in it: {} and {last}.", before.join(", "))
        }
        _ => "Only you stay in it.".to_owned(),
    };
    format!("{who} Nobody else can see this channel then, until somebody lets them in.")
}

/// Why someone has a right, or hasn't.
pub fn because(decision: &Decision, lists: &Lists) -> String {
    let role = |id: &Id| {
        let role = lists.roles().iter().find(|role| role.id == *id);
        role.map_or("a role that is gone", |role| role.name.as_str())
            .to_owned()
    };
    let person = |id: &Id| lists.called(id).to_owned();
    words::because(decision, role, person)
}
