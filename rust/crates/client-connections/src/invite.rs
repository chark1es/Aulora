//! Answering an invitation, and which times of a series a change is for.

use aulora_api::{
    calendar::{Answer, Event, Guest, MAX_NOTE, Reach, When},
    connections::Access,
};

/// What someone can say.
pub const ANSWERS: [(Answer, &str); 3] = [
    (Answer::Accepted, "Yes"),
    (Answer::Tentative, "Maybe"),
    (Answer::Declined, "No"),
];
/// Beside a change that moves more than one time.
pub const RESETS: &str = "Times that were changed on their own go back to the series.";
/// Beside a change of a whole series that moves nothing.
pub const STAY: &str = "Times that were changed on their own stay as they are.";
/// Beside a change of this and all later ones, if there are guests.
pub const ASKS_AGAIN: &str = "Google asks the guests again whether they come.";
pub const TELL_ORGANIZER: &str = "Let Google mail the organizer";
pub const TELL_GUESTS: &str = "Let Google mail the guests";
pub const NOTE_TOO_LONG: &str = "The note can have at most 1,000 characters.";

/// Whether someone can answer here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invite {
    /// They aren't asked.
    No,
    /// First the person allows Aulora to make changes.
    Allow,
    Yes,
}

impl Invite {
    pub fn of(event: &Event, access: Option<Access>) -> Self {
        if !event.invited {
            Self::No
        } else if access == Some(Access::Write) {
            Self::Yes
        } else {
            Self::Allow
        }
    }
}

/// The person themselves among the guests.
pub fn own(event: &Event) -> Option<&Guest> {
    event.guests.iter().find(|guest| guest.own)
}

/// Whether anybody else would hear of a change.
pub fn has_guests(event: &Event) -> bool {
    event.guests.iter().any(|guest| !guest.own)
}

/// One guest in a line, such as "Liv, organizer: Coming. “I bring bread”".
pub fn guest(guest: &Guest) -> String {
    let name = guest.name.as_ref().unwrap_or(&guest.email);
    let you = if guest.own { " (you)" } else { "" };
    let organizer = if guest.organizer { ", organizer" } else { "" };
    let answer = crate::calendar::answer(guest.answer);
    let note = guest.note.as_deref().unwrap_or_default().trim();
    let note = match note {
        "" => String::new(),
        note => format!(". “{note}”"),
    };
    format!("{name}{you}{organizer}: {answer}{note}")
}

/// Which times of a series.
pub fn reach(reach: Reach) -> &'static str {
    match reach {
        Reach::One => "Only this one",
        Reach::Later => "This and all later ones",
        Reach::All => "All of them",
    }
}

/// What else happens with a change for these times.
pub fn besides(reach: Reach, moves: bool, guests: bool) -> Option<String> {
    match reach {
        Reach::One => None,
        Reach::Later if guests => Some(format!("{RESETS} {ASKS_AGAIN}")),
        Reach::Later => Some(RESETS.into()),
        Reach::All if moves => Some(RESETS.into()),
        Reach::All => Some(STAY.into()),
    }
}

/// What an answer can be for. Nothing to choose for a single event.
pub fn answerable(event: &Event) -> &'static [Reach] {
    if event.series.is_some() {
        &[Reach::One, Reach::All]
    } else {
        &[]
    }
}

/// Names the time of a series that someone looks at, for the server.
pub fn at(event: &Event) -> Option<When> {
    event.series.is_some().then(|| event.start.clone())
}

/// A note as it is sent, or nothing if it is too long.
pub fn note(text: &str) -> Option<String> {
    let text = text.trim();
    (text.chars().count() <= MAX_NOTE).then(|| text.to_owned())
}

/// The question before something is deleted.
pub fn delete(reach: Option<Reach>) -> &'static str {
    match reach {
        None => "Delete this event from Google Calendar?",
        Some(Reach::One) => "Delete only this one from Google Calendar?",
        Some(Reach::Later) => "Delete this and all later ones from Google Calendar?",
        Some(Reach::All) => "Delete the whole series from Google Calendar?",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::tests::{at as moment, timed};

    fn liv() -> Guest {
        Guest {
            email: "liv@example.org".into(),
            name: Some("Liv".into()),
            answer: Answer::Accepted,
            note: Some(" I bring bread ".into()),
            own: false,
            organizer: true,
        }
    }

    #[test]
    fn a_guest_is_one_line() {
        let mut one = liv();
        assert_eq!(guest(&one), "Liv, organizer: Coming. “I bring bread”");
        one.note = None;
        one.name = None;
        one.organizer = false;
        one.own = true;
        one.answer = Answer::NeedsAction;
        assert_eq!(guest(&one), "liv@example.org (you): Hasn’t answered");
    }

    #[test]
    fn only_someone_who_is_asked_answers() {
        let from = moment("2027-06-24", 600);
        let mut event = timed("Dinner", from, from + 1);
        assert_eq!(Invite::of(&event, Some(Access::Write)), Invite::No);
        event.invited = true;
        assert_eq!(Invite::of(&event, Some(Access::Write)), Invite::Yes);
        assert_eq!(Invite::of(&event, Some(Access::Read)), Invite::Allow);
        assert!(answerable(&event).is_empty() && at(&event).is_none());
        event.series = Some("dinner".into());
        assert_eq!(answerable(&event), [Reach::One, Reach::All]);
        assert_eq!(at(&event), Some(event.start.clone()));
    }

    #[test]
    fn a_change_of_more_than_one_time_says_what_else_happens() {
        assert_eq!(besides(Reach::One, true, true), None);
        let later = besides(Reach::Later, false, true).unwrap();
        assert!(later.contains(RESETS) && later.contains("asks the guests"));
        assert_eq!(besides(Reach::All, false, true).as_deref(), Some(STAY));
        assert_eq!(besides(Reach::All, true, false).as_deref(), Some(RESETS));
    }

    #[test]
    fn a_long_note_is_noticed_before_it_is_sent() {
        assert_eq!(note(" Yes \n").as_deref(), Some("Yes"));
        assert_eq!(
            note(&"ä".repeat(MAX_NOTE)).map(|note| note.len()),
            Some(2 * MAX_NOTE)
        );
        assert_eq!(note(&"a".repeat(MAX_NOTE + 1)), None);
    }
}
