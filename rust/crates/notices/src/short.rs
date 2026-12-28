//! What the server says, as far as the rules use it.
//!
//! The types of `aulora-api` have everything. A client reads them for its views, but for a notice
//! about a card only the title counts, and in a browser every field is code that is loaded.
//! The names are those of the API, and the tests here hold each type to the whole one.
//! Messages aren't here: every client reads those anyway.

use aulora_api::{
    Id,
    calls::{CallKind, CallStatus},
    connections::{Service, State},
    github,
    meetings::{MeetingStatus, WaitingKind, WaitingState},
    people,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

pub(crate) fn parse<T: DeserializeOwned>(data: Option<&Value>) -> Option<T> {
    T::deserialize(data?).ok()
}

/// Reads JSON, always through [`Value`]. The compiler writes the reader of each type again for
/// each kind of input. News arrive as values already, so with this, one is enough.
pub(crate) fn read<T: DeserializeOwned>(text: &str) -> Option<T> {
    let value: Value = serde_json::from_str(text).ok()?;
    parse(Some(&value))
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Call {
    pub id: Id,
    pub channel: Option<Id>,
    pub kind: CallKind,
    pub status: CallStatus,
    pub initiator: Id,
    pub version: i64,
    pub ringing: Vec<Id>,
    pub participants: Vec<Participant>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Participant {
    pub user: Id,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Calls {
    pub calls: Vec<Call>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CallChange {
    pub id: Id,
    pub call: Option<Call>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Meeting {
    pub id: Id,
    pub title: String,
    pub starts_at: i64,
    pub opens_at: i64,
    pub created_by: Id,
    pub status: MeetingStatus,
    pub call: Option<Id>,
    pub invited: bool,
}

/// At the door of a meeting.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Waiting {
    pub meeting: Id,
    pub user: Id,
    pub kind: WaitingKind,
    pub state: WaitingState,
    pub requested_at: i64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Meetings {
    pub meetings: Vec<Meeting>,
    pub waiting: Vec<Waiting>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MeetingChange {
    pub id: Id,
    pub meeting: Option<Meeting>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WaitingChange {
    pub meeting: Id,
    pub waiting: Vec<Waiting>,
}

/// Something on GitHub that waits for this person.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Queued {
    pub reason: github::Reason,
    pub item: Item,
    /// What the list "For you" calls it.
    pub entry: Option<Id>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Item {
    pub repository: String,
    pub number: u64,
    pub title: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Queue {
    pub items: Vec<Queued>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Connection {
    pub service: Service,
    pub state: State,
    pub id: Option<Id>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Card {
    pub board: Id,
    pub summary: Titled,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Titled {
    pub title: String,
}

/// Somebody did something on a card.
#[derive(Debug, Deserialize)]
pub(crate) struct OnCard {
    pub board: Id,
    pub card: Id,
    pub actor: Id,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct FileNotice {
    pub id: String,
    /// The same for this.
    pub entry: Option<Id>,
    pub file: Id,
    pub lines: Vec<String>,
    pub at: i64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Status {
    pub choice: people::Choice,
}

#[cfg(test)]
mod tests {
    use aulora_api::{Query, board, calls, connections, files, meetings};
    use serde::Serialize;
    use serde_json::json;

    use super::*;
    use crate::tests::world;

    /// Reads it as the whole type, writes that again as a server does, and reads the short one.
    fn both<W: Serialize + DeserializeOwned, S: DeserializeOwned>(data: Value) -> (W, S) {
        let whole: W = serde_json::from_value(data).expect("the API's type");
        let text = serde_json::to_string(&whole).unwrap();
        let short = read(&text).expect("the short one");
        (whole, short)
    }

    #[test]
    fn a_call_is_the_same_in_short() {
        let data = world::call("k", "general", 3, &["mira"], &["theo", "nina"]);
        let all = json!({"available": true, "calls": [data.clone()]});
        let (whole, short) = both::<calls::Calls, Calls>(all);
        let (whole, short) = (&whole.calls[0], &short.calls[0]);
        assert_eq!((&whole.id, &whole.channel), (&short.id, &short.channel));
        assert_eq!((whole.kind, whole.status), (short.kind, short.status));
        assert_eq!(whole.initiator, short.initiator);
        assert_eq!(whole.version, short.version);
        assert_eq!((&whole.ringing, short.ringing.len()), (&short.ringing, 1));
        let there = whole.participants.iter().map(|one| &one.user);
        assert!(there.eq(short.participants.iter().map(|one| &one.user)));
        assert_eq!(short.participants.len(), 2);
        let (_, one) = both::<<calls::GetCall as Query>::Output, Call>(data.clone());
        assert_eq!(one.id, whole.id);
        for call in [data, Value::Null] {
            let change = json!({"id": "k", "call": call});
            let (whole, short) = both::<calls::CallChange, CallChange>(change);
            assert_eq!(whole.id, short.id);
            assert_eq!(whole.call.is_some(), short.call.is_some());
        }
    }

    #[test]
    fn a_meeting_and_its_door_are_the_same_in_short() {
        let mut data = world::meeting("t", 1_800_000, "scheduled");
        data["call"] = json!("k");
        let waiting = json!({"meeting": "t", "user": "nina", "kind": "knock", "state": "waiting",
            "requestedAt": 7, "expiresAt": 9});
        let all = json!({"meetings": [data.clone()], "own": [], "waiting": [waiting.clone()]});
        let (whole, short) = both::<meetings::Meetings, Meetings>(all);
        let (door, own) = (&whole.waiting[0], &short.waiting[0]);
        assert_eq!((&door.meeting, &door.user), (&own.meeting, &own.user));
        assert_eq!((door.kind, door.state), (own.kind, own.state));
        assert_eq!(door.requested_at, own.requested_at);
        let (whole, short) = (&whole.meetings[0], &short.meetings[0]);
        assert_eq!((&whole.id, &whole.title), (&short.id, &short.title));
        assert_eq!(whole.starts_at, short.starts_at);
        assert_eq!(whole.opens_at, short.opens_at);
        assert_eq!((whole.status, whole.invited), (short.status, short.invited));
        assert_eq!(whole.created_by, short.created_by);
        assert_eq!((&whole.call, short.call.is_some()), (&short.call, true));
        let (_, one) = both::<<meetings::GetMeeting as Query>::Output, Meeting>(data.clone());
        assert_eq!(one.id, whole.id);
        let change = json!({"id": "t", "meeting": data});
        let (whole, short) = both::<meetings::MeetingChange, MeetingChange>(change);
        assert_eq!(whole.id, short.id);
        assert!(short.meeting.is_some());
        let change = json!({"meeting": "t", "own": null, "waiting": [waiting]});
        let (whole, short) = both::<meetings::WaitingChange, WaitingChange>(change);
        assert_eq!((whole.meeting, 1), (short.meeting, short.waiting.len()));
    }

    #[test]
    fn what_waits_on_github_and_a_connection_are_the_same_in_short() {
        let mut review = world::review(7);
        review["entry"] = json!("e7");
        let all = json!({"items": [review], "syncedAt": 1});
        let (whole, short) = both::<<github::GetQueue as Query>::Output, Queue>(all);
        let (whole, short) = (&whole.items[0], &short.items[0]);
        assert_eq!(whole.reason, short.reason);
        assert_eq!(whole.item.repository, short.item.repository);
        assert_eq!(whole.item.number, short.item.number);
        assert_eq!(whole.item.title, short.item.title);
        assert_eq!((&whole.entry, short.entry.is_some()), (&short.entry, true));
        type Entry = <github::GetWaiting as Query>::Output;
        let (_, one) = both::<Entry, Option<Queued>>(world::review(7));
        assert!(one.is_some());
        let (_, none) = both::<Entry, Option<Queued>>(Value::Null);
        assert!(none.is_none());

        let all = json!([world::connection("lost")]);
        type All = <connections::Connections as Query>::Output;
        let (whole, short) = both::<All, Vec<Connection>>(all);
        let (whole, short) = (&whole[0], &short[0]);
        assert_eq!((whole.service, whole.state), (short.service, short.state));
        assert_eq!((&whole.id, short.id.is_some()), (&short.id, true));
    }

    #[test]
    fn a_card_a_file_and_a_status_are_the_same_in_short() {
        let data = world::card("k1", "Paint the signs");
        let (whole, short) = both::<<board::GetCard as Query>::Output, Card>(data);
        assert_eq!(
            (&whole.board, whole.summary.title),
            (&short.board, short.summary.title)
        );
        let data = json!({"board": "b1", "card": "k1", "comment": null, "actor": "theo"});
        let (whole, short) = both::<board::Notice, OnCard>(data);
        assert_eq!((whole.board, whole.card), (short.board, short.card));
        assert_eq!(whole.actor, short.actor);

        let data = json!([{"id": "n1", "entry": "e1", "kind": "gap", "file": "f1",
            "lines": ["One", "Two"], "at": 5}]);
        type All = <files::GetNotices as Query>::Output;
        let (whole, short) = both::<All, Vec<FileNotice>>(data);
        let (whole, short) = (&whole[0], &short[0]);
        assert_eq!((&whole.id, &whole.file), (&short.id, &short.file));
        assert_eq!((&whole.entry, short.entry.is_some()), (&short.entry, true));
        assert_eq!((&whole.lines, whole.at), (&short.lines, short.at));

        let presence = json!({"user": "mira", "status": "dnd", "text": null, "version": 1});
        let data = json!({"choice": "dnd", "presence": presence});
        type Own = <people::GetStatus as Query>::Output;
        let (whole, short) = both::<Own, Status>(data);
        assert_eq!(whole.choice, short.choice);
    }
}
