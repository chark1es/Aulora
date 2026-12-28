//! What the server means, in words. They are in `aulora-client-settings`, for every client. This
//! adds only what takes the lists of an account.

use aulora_account::Lists;
use aulora_api::{Id, access::Decision};
use aulora_client_settings::words;

pub use aulora_client_settings::{
    amount::{bytes, parse_bytes, size},
    audit::{self, GROUPS},
    words::*,
};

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
