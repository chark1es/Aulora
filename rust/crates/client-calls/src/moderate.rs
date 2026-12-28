//! What somebody may do about the others in a call. The server decides again, and only it
//! knows who has the higher role.
use aulora_api::{
    Id,
    access::{Permission, Permissions},
    calls::{Call, Participant},
};

/// Over the others in one call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Powers {
    /// Taking a microphone away and giving it back.
    pub silences: bool,
    /// Putting people out and letting them in again. It includes ending the call.
    pub removes: bool,
}

impl Powers {
    /// `held` is what this person may do in the channel of the call, or in the workspace
    /// if it has none, and `hosts` whether they host the meeting that has it. A
    /// conversation has no moderators.
    #[must_use]
    pub fn of(held: Permissions, hosts: bool, is_direct: bool) -> Self {
        Self {
            silences: !is_direct && (hosts || held.has(Permission::ModerateAudio)),
            removes: !is_direct && (hosts || held.ends_calls()),
        }
    }
}

/// What to offer about one person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    /// `true` takes the microphone away, and `false` gives it back.
    pub silence: Option<bool>,
    pub remove: bool,
}

impl Offers {
    #[must_use]
    pub fn of(powers: Powers, row: &Participant, me: &Id) -> Self {
        // One mutes oneself, and leaves.
        if row.user == *me {
            return Self::default();
        }
        Self {
            silence: powers.silences.then_some(!row.silenced),
            remove: powers.removes,
        }
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// Whether this person may end the call for everybody: whoever started it or is in it may,
/// as in 1.x, and whoever may put people out.
#[must_use]
pub fn may_end(call: &Call, me: &Id, powers: Powers) -> bool {
    powers.removes || call.initiator == *me || call.participants.iter().any(|row| row.user == *me)
}

/// Before somebody is put out.
#[must_use]
pub fn removal(name: &str) -> String {
    format!("{name} can’t come back to this call until somebody lets them in again.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{call, id};

    #[test]
    fn a_conversation_has_no_moderators_and_a_host_needs_no_permission() {
        let all = Permissions::ALL.with(Permissions::EXPLICIT);
        let both = Powers {
            silences: true,
            removes: true,
        };
        assert_eq!(Powers::of(all, false, false), both);
        assert_eq!(Powers::of(Permissions::NONE, true, false), both);
        assert_eq!(Powers::of(all, true, true), Powers::default());
        // An administrator can't silence anybody without the explicit grant.
        let admin = Powers::of(Permissions::of(&[Permission::Administrator]), false, false);
        assert!(admin.removes && !admin.silences);
    }

    #[test]
    fn one_is_offered_what_can_be_done_now() {
        let mut call = call(1);
        let powers = Powers {
            silences: true,
            removes: false,
        };
        let of = |row: &Participant| Offers::of(powers, row, &id("me"));
        assert_eq!(of(&call.participants[0]).silence, Some(true));
        assert!(!of(&call.participants[0]).remove);
        call.participants[0].silenced = true;
        assert_eq!(of(&call.participants[0]).silence, Some(false));
        assert!(of(&call.participants[1]).is_empty(), "that is oneself");
        assert!(Offers::of(Powers::default(), &call.participants[0], &id("me")).is_empty());
    }

    #[test]
    fn whoever_is_in_a_call_may_end_it() {
        let call = call(1);
        let none = Powers::default();
        assert!(may_end(&call, &id("me"), none));
        assert!(!may_end(&call, &id("sam"), none));
        let removes = Powers {
            removes: true,
            ..none
        };
        assert!(may_end(&call, &id("sam"), removes));
    }
}
