//! What a moderator, or the host of a meeting, does about the others in a call.
use super::Desk;
use aulora_api::{
    Id,
    calls::{Call, EndCall, Participant, RemoveFromCall, Silence},
};
use aulora_client_calls::moderate::{Offers, Powers, may_end};
use leptos::prelude::*;

/// Somebody whom this person has put out. The server names them to nobody, so this page
/// remembers them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Removed {
    pub call: Id,
    pub user: Id,
}

impl Desk {
    fn powers(self, call: &Call) -> Powers {
        (self.facts.powers)(&call.id, call.channel.as_ref())
    }

    /// A call that goes on, and who this person is.
    fn found(self, call: &Id) -> Option<(Call, Id)> {
        self.read(|session| {
            let call = session.live().find(|one| one.id == *call)?;
            Some((call.clone(), session.me().clone()))
        })?
    }

    pub fn row(self, call: &Id, user: &Id) -> Option<Participant> {
        let (call, _) = self.found(call)?;
        call.participants.into_iter().find(|row| row.user == *user)
    }

    /// What can be done about somebody. Tracks it.
    pub fn offers(self, call: &Id, user: &Id) -> Offers {
        let offers = || {
            let (call, me) = self.found(call)?;
            let row = call.participants.iter().find(|row| row.user == *user)?;
            Some(Offers::of(self.powers(&call), row, &me))
        };
        offers().unwrap_or_default()
    }

    pub fn may_end(self, call: &Id) -> bool {
        let found = self.found(call);
        found.is_some_and(|(call, me)| may_end(&call, &me, self.powers(&call)))
    }

    /// Whom this person has put out of a call and may let in again.
    pub fn put_out(self, call: &Id) -> Vec<Id> {
        let Some((found, _)) = self
            .found(call)
            .filter(|(call, _)| self.powers(call).removes)
        else {
            return vec![];
        };
        let is_back = |user: &Id| found.participants.iter().any(|row| row.user == *user);
        self.removed.with(|all| {
            let all = all.iter().filter(|one| one.call == *call);
            let out = all.filter(|one| !is_back(&one.user));
            out.map(|one| one.user.clone()).collect()
        })
    }

    pub fn silence(self, call: Id, user: Id, silenced: bool) {
        let command = Silence {
            call,
            user,
            silenced,
        };
        self.run(&command, |_| {});
    }

    /// `removed: false` lets them in again.
    pub fn remove(self, call: Id, user: Id, removed: bool) {
        // A guest has no account that could come back. They knock again.
        let is_guest = untrack(|| self.row(&call, &user)).is_some_and(|row| row.guest.is_some());
        let one = Removed {
            call: call.clone(),
            user: user.clone(),
        };
        let command = RemoveFromCall {
            call,
            user,
            removed,
        };
        self.run(&command, move |done| {
            if done.is_none() || is_guest {
                return;
            }
            self.removed.update(|all| {
                all.retain(|other| *other != one);
                if removed {
                    all.push(one);
                }
            });
        });
    }

    pub fn end(self, call: Id) {
        self.run(&EndCall { call }, |_| {});
    }
}
