//! A guest's visit, from the link to the end. A guest has no account, sees one call
//! and hears no more about its end than that it has ended: whoever it was that
//! refused or removed them is named nowhere.
use crate::{Effect, Session, Target};
use aulora_api::{
    Id,
    calls::{Call, CallChange, CallKind, Entry, Participant, VideoCodec},
    guests::{
        GuestRoom, GuestStatus, LINK_PREFIX, MAX_AFFILIATION, MAX_NAME, Preview, TOKEN_PREFIX,
        well_formed,
    },
};

/// The code of a link, from what stands behind its `#`. Take that out of the address
/// bar at once. Links of 1.x have the same form.
#[must_use]
pub fn code(fragment: &str) -> Option<&str> {
    let code = fragment.strip_prefix('#')?;
    well_formed(code, LINK_PREFIX).then_some(code)
}

/// What an address says about an invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invitation<'a> {
    /// Nothing, such as after the page was loaded again.
    Missing,
    Whole(&'a str),
    /// Somebody has opened one, and a part of it got lost on the way. It is no reason to go on
    /// with another one as if nothing had happened.
    Broken,
}

/// Reads what stands behind the `#`. See [`code`].
#[must_use]
pub fn invitation(fragment: &str) -> Invitation<'_> {
    if fragment.trim_start_matches('#').is_empty() {
        return Invitation::Missing;
    }
    code(fragment).map_or(Invitation::Broken, Invitation::Whole)
}

/// The guest's own secret, from 32 random bytes of the system. Keep it for as long as
/// the visit lasts, and before it is first sent: the same request again changes
/// nothing, so a lost answer can be asked for once more.
#[must_use]
pub fn token(random: [u8; 32]) -> String {
    secret(TOKEN_PREFIX, random)
}

pub(crate) fn secret(prefix: &str, random: [u8; 32]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut secret = String::from(prefix);
    for byte in random {
        secret.push(char::from(DIGITS[usize::from(byte >> 4)]));
        secret.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    secret
}

/// Whether one can ask to be let in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    Open,
    Later {
        starts_at: i64,
        opens_at: i64,
    },
    /// Nobody has started it yet. Ask again in a while.
    NotStarted,
}

#[must_use]
pub fn opening(preview: &Preview, now: i64) -> Opening {
    match (preview.open, preview.starts_at, preview.opens_at) {
        (true, ..) => Opening::Open,
        (false, Some(starts_at), Some(opens_at)) if now < opens_at => Opening::Later {
            starts_at,
            opens_at,
        },
        _ => Opening::NotStarted,
    }
}

/// What somebody typed, as it is sent: one line without spaces at its ends or more
/// than one in a row.
#[must_use]
pub fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What is wrong with a tidied name.
#[must_use]
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Enter your name, so that people know who you are.");
    }
    (name.chars().count() > MAX_NAME).then_some("A name can have at most 40 characters.")
}

/// The same for the company or role, which may be missing.
#[must_use]
pub fn affiliation_problem(affiliation: &str) -> Option<&'static str> {
    let long = affiliation.chars().count() > MAX_AFFILIATION;
    long.then_some("A company or role can have at most 60 characters.")
}

/// Why a visit is over, or never began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The address has no code, or half of one.
    NoCode,
    /// The server gives one answer for every link that can't be used.
    Unusable,
    Denied,
    Removed,
    /// They left, or the call is over.
    Left,
    /// A planned call took the channel over.
    Displaced,
    /// Nobody answered.
    Expired,
    /// Whoever had let them in lost their own place.
    PutOut,
}

/// `was_admitted` is whether this guest was in the call before: then their time is
/// over, and otherwise only their request.
#[must_use]
pub fn end(status: GuestStatus, was_admitted: bool) -> Option<End> {
    match status {
        GuestStatus::Pending | GuestStatus::Admitted => None,
        GuestStatus::Denied => Some(End::Denied),
        GuestStatus::Removed => Some(End::Removed),
        GuestStatus::Left => Some(End::Left),
        GuestStatus::Displaced => Some(End::Displaced),
        GuestStatus::PutOut => Some(End::PutOut),
        GuestStatus::Expired if was_admitted => Some(End::Left),
        GuestStatus::Expired => Some(End::Expired),
    }
}

impl End {
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::NoCode => "This link isn't complete",
            Self::Unusable => "This guest link isn't available",
            Self::Denied => "You weren't let in",
            Self::Removed => "You were removed from the call",
            Self::Left => "The call has ended for you",
            Self::Displaced => "Another call has begun here",
            Self::Expired => "Your request expired",
            Self::PutOut => "You were taken out of the call",
        }
    }

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::NoCode => "Ask the person who invited you to send it again.",
            Self::Unusable => {
                "It may have expired, been replaced or used up. Ask the person who invited you for a new one."
            }
            Self::Denied => "The people in the call didn't let you in.",
            Self::Removed => "Someone in the call removed you. You can close this page.",
            Self::Left => "Thanks for joining. You can close this page.",
            Self::Displaced => {
                "A planned call needed this place, so yours is over. Ask the person who invited you for a new link."
            }
            Self::Expired => "Nobody let you in in time. You can ask again.",
            Self::PutOut => {
                "You can ask to be let in again if your link still works. Otherwise ask the person who invited you for a new one."
            }
        }
    }

    /// Whether the same link can still lead into the call. After [`Self::PutOut`] it may have ended
    /// too, so look at it first.
    #[must_use]
    pub fn can_ask_again(self) -> bool {
        matches!(self, Self::Denied | Self::Expired | Self::PutOut)
    }
}

fn id(text: &str) -> Id {
    Id::new(text).expect("a name of ours")
}

/// Stands for the guest, who has no account.
#[must_use]
pub fn me() -> Id {
    id("me")
}

/// The others have no accounts here either, only the identities of their seats.
fn person(identity: &str) -> Id {
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let fitted = identity.chars().take(Id::MAX - 2);
    let fitted: String = fitted.map(|c| if fits(c) { c } else { '_' }).collect();
    id(&format!("p_{fitted}"))
}

/// The call as [`Session`] and [`Stage`](crate::stage::Stage) know it. The names stay
/// in the [`GuestRoom`]. `version` has to grow with each answer.
#[must_use]
pub fn call(room: &GuestRoom, version: i64) -> Call {
    let user = |own: bool, identity: &str| if own { me() } else { person(identity) };
    let sharer = room.people.iter().find(|one| one.media.sharing);
    let people = room.people.iter().map(|one| Participant {
        user: user(one.own, &one.identity),
        generation: 1,
        identity: one.identity.clone(),
        guest: one.guest.then(|| one.name.clone()),
        joined_at: one.joined_at,
        media: one.media,
        silenced: one.silenced,
        client: one.own.then(me),
        rights: one.own.then_some(room.rights),
        share: None,
    });
    Call {
        id: id("call"),
        channel: None,
        kind: CallKind::Voice,
        status: room.status,
        initiator: me(),
        version,
        room: room.room,
        started_at: room.started_at,
        ringing: vec![],
        unrung: false,
        sharer: sharer.map(|one| user(one.own, &one.identity)),
        participants: people.collect(),
        alone_deadline: None,
        alone_timeout_seconds: None,
        ended_because: None,
        transcript: room.transcript.clone(),
        put_out: None,
        // A guest shares nothing, so nobody asks for more.
        codecs: vec![VideoCodec::Vp8],
        report: room.report,
        server_now: 0,
    }
}

/// Begins the call of a guest who was let in. The seat is there already.
pub fn enter(room: &GuestRoom, now: u64) -> (Session, Vec<Effect>) {
    let mut session = Session::new(me(), me());
    let call = call(room, 1);
    let mut effects = vec![];
    for effect in session.join(Target::Call(call.id.clone())) {
        if let Effect::Enter { ask, .. } = effect {
            let entry = Entry::Joined {
                call: Box::new(call.clone()),
                generation: 1,
                created: false,
            };
            effects = session.entered(ask, Some(entry), now);
        }
    }
    (session, effects)
}

/// Takes the next answer.
pub fn follow(session: &mut Session, room: &GuestRoom, version: i64, now: u64) -> Vec<Effect> {
    let call = call(room, version);
    let change = CallChange {
        id: call.id.clone(),
        call: Some(call),
    };
    session.changed(change, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{
        calls::{CallStatus, Media, Rights},
        guests::GuestPerson,
    };

    fn someone(identity: &str, own: bool) -> GuestPerson {
        GuestPerson {
            identity: identity.into(),
            name: identity.to_uppercase(),
            guest: own,
            own,
            joined_at: 0,
            media: Media::default(),
            silenced: false,
        }
    }

    fn room(people: Vec<GuestPerson>) -> GuestRoom {
        GuestRoom {
            title: None,
            status: CallStatus::Active,
            room: 1,
            started_at: 0,
            people,
            rights: Rights {
                speak: true,
                camera: true,
                share: false,
            },
            transcript: None,
            opted_out: false,
            report: false,
        }
    }

    #[test]
    fn only_a_whole_link_has_a_code() {
        let whole = format!("#agu_{}", "0a".repeat(32));
        assert_eq!(code(&whole), Some(&whole[1..]));
        let short = &whole[..whole.len() - 1];
        for bad in ["", "#", "#agu_", &whole[1..], short, "#ags_0a"] {
            assert_eq!(code(bad), None, "{bad}");
        }
    }

    #[test]
    fn half_an_invitation_is_not_the_same_as_none() {
        let whole = format!("#{LINK_PREFIX}{}", "a7".repeat(32));
        assert_eq!(invitation(&whole), Invitation::Whole(&whole[1..]));
        for none in ["", "#", "##"] {
            assert_eq!(invitation(none), Invitation::Missing);
        }
        let short = &whole[..whole.len() - 1];
        let long = format!("{whole}0");
        for broken in [short, long.as_str(), "#agu_", "#a"] {
            assert_eq!(invitation(broken), Invitation::Broken, "{broken}");
        }
    }

    #[test]
    fn a_token_has_every_random_bit() {
        let made = token(std::array::from_fn(|at| u8::try_from(at * 8 + 7).unwrap()));
        assert!(made.starts_with("ags_070f171f") && made.ends_with("f7ff"));
        assert!(well_formed(&made, TOKEN_PREFIX));
    }

    #[test]
    fn the_door_says_when_it_opens() {
        let preview = |open, starts_at, opens_at| Preview {
            title: None,
            open,
            starts_at,
            opens_at,
        };
        let later = Opening::Later {
            starts_at: 20,
            opens_at: 10,
        };
        assert_eq!(
            opening(&preview(true, Some(20), Some(10)), 5),
            Opening::Open
        );
        assert_eq!(opening(&preview(false, Some(20), Some(10)), 5), later);
        // Its time has come, and nobody is there.
        let empty = preview(false, Some(20), Some(10));
        assert_eq!(opening(&empty, 10), Opening::NotStarted);
        assert_eq!(opening(&preview(false, None, None), 5), Opening::NotStarted);
    }

    #[test]
    fn names_are_one_line_of_a_sensible_length() {
        assert_eq!(tidy("  Ada \n  Lovelace "), "Ada Lovelace");
        assert!(name_problem(&tidy(" \n ")).is_some());
        assert_eq!(name_problem(&"ä".repeat(40)), None);
        assert!(name_problem(&"a".repeat(41)).is_some());
        assert_eq!(affiliation_problem(""), None);
        assert!(affiliation_problem(&"a".repeat(61)).is_some());
    }

    #[test]
    fn every_end_has_its_own_words_and_names_nobody() {
        let all = [
            End::NoCode,
            End::Unusable,
            End::Denied,
            End::Removed,
            End::Left,
            End::Displaced,
            End::Expired,
            End::PutOut,
        ];
        for (at, one) in all.iter().enumerate() {
            let others = &all[at + 1..];
            assert!(others.iter().all(|other| other.title() != one.title()));
            assert!(others.iter().all(|other| other.text() != one.text()));
        }
        assert_eq!(end(GuestStatus::Expired, true), Some(End::Left));
        assert_eq!(end(GuestStatus::Expired, false), Some(End::Expired));
        assert_eq!(end(GuestStatus::Pending, false), None);
        assert!(!End::Removed.can_ask_again());
        assert_eq!(end(GuestStatus::PutOut, true), Some(End::PutOut));
        assert!(End::PutOut.can_ask_again());
    }

    #[test]
    fn a_guest_is_in_a_call_like_everybody_else() {
        let people = vec![someone("ana#1", false), someone("g/7", true)];
        let (mut session, effects) = enter(&room(people.clone()), 0);
        let allow = |names: &[&str], line| Effect::Allow {
            line,
            identities: names.iter().map(|&name| name.to_owned()).collect(),
        };
        assert_eq!(effects, [Effect::Connect(1), allow(&["ana#1"], 1)]);
        assert!(session.rights().speak && !session.rights().share);
        session.connected(1, 0);

        // Somebody comes and shares, and the call moves to another room.
        let mut people = people;
        people.push(someone("ben", false));
        people[2].media.sharing = true;
        let moved = GuestRoom {
            room: 2,
            ..room(people)
        };
        let effects = follow(&mut session, &moved, 2, 0);
        assert_eq!(effects[..2], [Effect::Disconnect(1), Effect::Connect(2)]);
        assert_eq!(effects.last(), Some(&allow(&["ana#1", "ben"], 2)));
        let sharer = session.call().and_then(|call| call.sharer.clone());
        assert_eq!(sharer, Some(person("ben")));
        assert_eq!(follow(&mut session, &moved, 3, 0), []);

        // Before anybody hears a guest who enters, they could read the notice.
        let recorded = GuestRoom {
            transcript: Some(id("t")),
            ..room(vec![someone("g", true)])
        };
        let (session, effects) = enter(&recorded, 0);
        assert_eq!(effects.last(), Some(&Effect::Hold(true)));
        assert!(session.is_quiet());
    }
}
