//! Guests, for those who invite them: the links, and who waits to be let in. What a
//! guest sees is in [`guest`](crate::guest).
use aulora_api::{
    Id,
    guests::{
        DEFAULT_LIFE_MS, GUEST_PAGE, GuestLink, LINK_PREFIX, Lobby, LobbyGuest, MAX_LIFE_MS,
        MAX_USES,
    },
    meetings::Meeting,
};
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// The code of a new link, from 32 random bytes of the system. Show the link at once:
/// the server doesn't know the code, so nobody can show it again.
#[must_use]
pub fn code(random: [u8; 32]) -> String {
    crate::guest::secret(LINK_PREFIX, random)
}

/// The link itself. What stands behind `#` never reaches a server.
#[must_use]
pub fn address(origin: &str, code: &str) -> String {
    format!("{}{GUEST_PAGE}#{code}", origin.trim_end_matches('/'))
}

/// How long a link can work: milliseconds, and the words for them. The first one is
/// what most people want. A link for a meeting ends with it at the latest.
#[must_use]
pub fn lifetimes(meeting: Option<&Meeting>, now: i64) -> Vec<(i64, &'static str)> {
    let until_the_end = meeting
        .map(|meeting| meeting.ends_at - now)
        .filter(|left| (1..=MAX_LIFE_MS).contains(left));
    let mut all = vec![
        (DEFAULT_LIFE_MS, "1 hour"),
        (15 * MINUTE, "15 minutes"),
        (4 * HOUR, "4 hours"),
        (24 * HOUR, "1 day"),
        (MAX_LIFE_MS, "7 days"),
    ];
    if let Some(left) = until_the_end {
        all.insert(0, (left, "Until the meeting is over"));
    }
    all
}

/// Whether a link would be over before the meeting opens.
#[must_use]
pub fn is_too_short(meeting: &Meeting, now: i64, life: i64) -> bool {
    now + life <= meeting.opens_at
}

/// Reads how many guests a link lets in.
pub fn uses(text: &str) -> Result<i32, &'static str> {
    let number = text.trim().parse().ok();
    number
        .filter(|number| (1..=MAX_USES).contains(number))
        .ok_or("Enter a number from 1 to 25.")
}

/// Whether a link still works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    Works,
    Revoked,
    Expired,
    UsedUp,
    /// Whoever made it may not join there now.
    Paused,
}

#[must_use]
pub fn stand(link: &GuestLink, now: i64) -> Stand {
    if link.revoked {
        Stand::Revoked
    } else if link.expires_at <= now {
        Stand::Expired
    } else if link.uses >= link.max_uses {
        Stand::UsedUp
    } else if link.paused {
        Stand::Paused
    } else {
        Stand::Works
    }
}

impl Stand {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Works => "Works",
            Self::Revoked => "Revoked",
            Self::Expired => "Expired",
            Self::UsedUp => "Used up",
            Self::Paused => "Paused while whoever made it can’t join",
        }
    }

    /// A paused link can work again by itself.
    #[must_use]
    pub fn can_be_revoked(self) -> bool {
        matches!(self, Self::Works | Self::Paused)
    }
}

/// Whether there is a reason left to copy a new link. `made` is what the server said about it when
/// it was made, and `links` is what it has said since. A paused one can work again.
#[must_use]
pub fn is_worth_copying(made: &GuestLink, links: &[GuestLink], now: i64) -> bool {
    let known = links.iter().find(|link| link.id == made.id);
    let over = |link: &GuestLink| !stand(link, now).can_be_revoked();
    !over(made) && !known.is_some_and(over)
}

/// Above those who wait.
#[must_use]
pub fn waiting(count: usize) -> String {
    match count {
        1 => "1 guest is waiting to be let in".into(),
        _ => format!("{count} guests are waiting to be let in"),
    }
}

/// Beside a guest who waits, with the name of whoever made their link.
#[must_use]
pub fn made_by(name: &str) -> String {
    format!("Link made by: {name}")
}

/// The guests of each call that this person answers for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lobbies(BTreeMap<Id, Lobby>);

impl Lobbies {
    /// Takes an answer or an event. Without a lobby, this person doesn't answer for
    /// the guests of that call.
    pub fn set(&mut self, call: Id, lobby: Option<Lobby>) {
        match lobby {
            Some(lobby) => self.0.insert(call, lobby),
            None => self.0.remove(&call),
        };
    }

    /// The calls whose guests this person answers for.
    #[must_use]
    pub fn calls(&self) -> Vec<Id> {
        self.0.keys().cloned().collect()
    }

    /// Whether this person answers for the guests of a call.
    #[must_use]
    pub fn answers(&self, call: &Id) -> bool {
        self.0.contains_key(call)
    }

    fn some<'a>(
        &'a self,
        call: &Id,
        now: i64,
        list: fn(&Lobby) -> &Vec<LobbyGuest>,
    ) -> impl Iterator<Item = &'a LobbyGuest> {
        let lobby = self.0.get(call).map(list);
        // A request ends by itself, and nothing is sent then.
        let there = lobby.into_iter().flatten();
        there.filter(move |guest| guest.expires_at > now)
    }

    /// Who waits to be let in, first come first.
    pub fn pending<'a>(&'a self, call: &Id, now: i64) -> impl Iterator<Item = &'a LobbyGuest> {
        self.some(call, now, |lobby| &lobby.pending)
    }

    /// Who was let in.
    pub fn admitted<'a>(&'a self, call: &Id, now: i64) -> impl Iterator<Item = &'a LobbyGuest> {
        self.some(call, now, |lobby| &lobby.admitted)
    }

    /// When something here looks different without any news.
    #[must_use]
    pub fn wake(&self, now: i64) -> Option<i64> {
        let lobbies = self.0.values();
        let guests = lobbies.flat_map(|lobby| lobby.pending.iter().chain(&lobby.admitted));
        let times = guests.map(|guest| guest.expires_at);
        times.filter(|at| *at > now).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{guests::well_formed, meetings::MeetingStatus};

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn link() -> GuestLink {
        GuestLink {
            id: id("l"),
            created_by: id("eli"),
            created_at: 0,
            expires_at: 100,
            max_uses: 2,
            uses: 0,
            revoked: false,
            paused: false,
            label: None,
        }
    }

    fn meeting(starts_at: i64) -> Meeting {
        Meeting {
            id: id("m"),
            title: "Roadmap".into(),
            description: String::new(),
            starts_at,
            duration_minutes: Some(30),
            lead_minutes: 5,
            opens_at: starts_at - 5 * MINUTE,
            ends_at: starts_at + 30 * MINUTE,
            channel: None,
            invite_only: true,
            people: vec![],
            roles: vec![],
            created_by: id("eli"),
            status: MeetingStatus::Scheduled,
            locked: false,
            call: None,
            invited: true,
            hosts: true,
            early: false,
            copied: false,
            note: None,
        }
    }

    fn guest(name: &str, expires_at: i64) -> LobbyGuest {
        LobbyGuest {
            guest: id(name),
            link_by: None,
            name: name.into(),
            affiliation: None,
            requested_at: 0,
            admitted_at: None,
            expires_at,
        }
    }

    #[test]
    fn a_link_holds_its_code_where_no_server_sees_it() {
        let code = code([0xa7; 32]);
        assert!(well_formed(&code, LINK_PREFIX));
        let address = address("https://aulora.example/", &code);
        assert_eq!(address, format!("https://aulora.example/call/guest#{code}"));
        let fragment = &address[address.find('#').unwrap()..];
        assert_eq!(crate::guest::code(fragment), Some(code.as_str()));
    }

    #[test]
    fn a_link_says_why_it_does_not_work() {
        let mut one = link();
        assert_eq!(stand(&one, 99), Stand::Works);
        one.paused = true;
        assert_eq!(stand(&one, 99), Stand::Paused);
        assert!(stand(&one, 99).can_be_revoked());
        assert_eq!(stand(&one, 100), Stand::Expired);
        assert!(!stand(&one, 100).can_be_revoked());
        one.uses = 2;
        assert_eq!(stand(&one, 99), Stand::UsedUp);
        one.revoked = true;
        assert_eq!(stand(&one, 100), Stand::Revoked);
    }

    #[test]
    fn a_link_that_lets_nobody_in_is_not_offered_any_more() {
        let made = link();
        let now_is = |change: fn(&mut GuestLink)| {
            let mut now = link();
            change(&mut now);
            now
        };
        // The server hasn't said anything about it yet, or it is another one that is over.
        assert!(is_worth_copying(&made, &[], 99));
        let other = now_is(|link| (link.id, link.revoked) = (id("other"), true));
        assert!(is_worth_copying(&made, &[other], 99));
        assert!(is_worth_copying(&made, &[link()], 99));
        assert!(is_worth_copying(
            &made,
            &[now_is(|one| one.paused = true)],
            99
        ));
        assert!(!is_worth_copying(
            &made,
            &[now_is(|one| one.revoked = true)],
            99
        ));
        assert!(!is_worth_copying(&made, &[now_is(|one| one.uses = 2)], 99));
        // Its time ends without any news.
        assert!(!is_worth_copying(&made, &[], 100));
    }

    #[test]
    fn a_link_lasts_as_long_as_its_meeting_if_it_can() {
        assert_eq!(lifetimes(None, 0)[0], (DEFAULT_LIFE_MS, "1 hour"));
        let soon = meeting(HOUR);
        assert_eq!(lifetimes(Some(&soon), 0)[0].0, 90 * MINUTE);
        assert!(!is_too_short(&soon, 0, HOUR));
        assert!(is_too_short(&soon, 0, 15 * MINUTE));
        // No link lasts so long.
        let far = meeting(2 * MAX_LIFE_MS);
        assert_eq!(lifetimes(Some(&far), 0), lifetimes(None, 0));
        assert!(is_too_short(&far, 0, MAX_LIFE_MS));
    }

    #[test]
    fn the_number_of_guests_has_to_be_one_that_the_server_takes() {
        assert_eq!(uses(" 5 "), Ok(5));
        assert_eq!(uses("25"), Ok(MAX_USES));
        for text in ["", "0", "26", "-1", "2.5", "two"] {
            assert!(uses(text).is_err(), "{text}");
        }
    }

    #[test]
    fn requests_end_by_themselves() {
        let mut lobbies = Lobbies::default();
        let call = id("c");
        assert!(!lobbies.answers(&call));
        let lobby = Lobby {
            pending: vec![guest("ada", 10), guest("bo", 20)],
            admitted: vec![guest("cy", 30)],
        };
        lobbies.set(call.clone(), Some(lobby));
        let names = |now| -> Vec<&str> {
            let pending = lobbies.pending(&call, now);
            pending.map(|guest| guest.name.as_str()).collect()
        };
        assert_eq!(lobbies.calls(), std::slice::from_ref(&call));
        assert_eq!(names(9), ["ada", "bo"]);
        assert_eq!(names(10), ["bo"]);
        assert_eq!(lobbies.wake(10), Some(20));
        assert_eq!(lobbies.admitted(&call, 29).count(), 1);
        assert_eq!(lobbies.pending(&id("other"), 0).count(), 0);
        lobbies.set(call.clone(), None);
        assert!(!lobbies.answers(&call));
        assert_eq!(lobbies.wake(0), None);
    }
}
