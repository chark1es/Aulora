//! What the server says, as far as the rules use it.
//!
//! The types of `aulora-api` have everything. A client reads them for its views, but for a notice
//! about a card only the title counts, and in a browser every field is code that is loaded.
//! The names are those of the API, and the tests here hold each type to the whole one.
//! Messages aren't here: every client reads those anyway.

use aulora_api::{
    Id,
    access::Cursor,
    board::CardTitle,
    calls::{CallKind, CallStatus},
    chat::{Followed, LooseReplies, Message, ThreadCursor, ThreadPage, ThreadView, Window},
    connections::{Service, State},
    github,
    meetings::{MeetingStatus, WaitingKind, WaitingState},
    notifications::{
        ChannelPreference, Deed, Dnd, ForYou, GoneNotice, Level, Mute, NoticeKind, Preference,
        Preferences, SeenForYou, Waits, WaitsChange, Woken,
    },
    people,
};
use serde_json::{Map, Value};

/// Reads a value of ours out of JSON.
///
/// serde writes 2 to 3 kB of code for each type, because it takes the fields of a struct from a
/// list as well, and an enum with a tag from any format at all. For the thirty types that the
/// rules read, that was a fifth of everything that a browser loads for notices. The tests hold
/// each of these to what serde reads.
pub(crate) trait Read: Sized {
    fn of(data: &Value) -> Option<Self>;

    /// What it is if its field isn't there.
    fn missing() -> Option<Self> {
        None
    }
}

pub(crate) fn parse<T: Read>(data: Option<&Value>) -> Option<T> {
    T::of(data?)
}

/// Reads JSON, always through [`Value`]. News arrive as values already.
pub(crate) fn read<T: Read>(text: &str) -> Option<T> {
    let value: Value = serde_json::from_str(text).ok()?;
    T::of(&value)
}

pub(crate) fn field<T: Read>(data: &Map<String, Value>, name: &str) -> Option<T> {
    data.get(name).map_or_else(T::missing, T::of)
}

/// `Type { field: "itsName", .. }` for a struct. With `or`, a field can be missing. After
/// `default`, all of them can, and then they are those of `Type::default()`.
macro_rules! object {
    (@ $data:ident $name:literal) => {
        $crate::short::field($data, $name)?
    };
    (@ $data:ident $name:literal $missing:expr) => {
        match $data.get($name) {
            Some(found) => $crate::short::Read::of(found)?,
            None => $missing,
        }
    };
    ($type:ident default { $($field:ident: $name:literal),* $(,)? }) => {
        impl $crate::short::Read for $type {
            fn of(data: &serde_json::Value) -> Option<Self> {
                let (data, usual) = (data.as_object()?, Self::default());
                Some(Self { $($field: object!(@ data $name usual.$field),)* })
            }
        }
    };
    ($type:ident { $($field:ident: $name:literal $(or $missing:expr)?),* $(,)? }) => {
        impl $crate::short::Read for $type {
            fn of(data: &serde_json::Value) -> Option<Self> {
                let data = data.as_object()?;
                Some(Self { $($field: object!(@ data $name $($missing)?),)* })
            }
        }
    };
}
pub(crate) use object;

/// Enums whose variants are only words.
macro_rules! words {
    ($($type:ty),* $(,)?) => {$(
        impl $crate::short::Read for $type {
            fn of(data: &serde_json::Value) -> Option<Self> {
                aulora_api::read(data)
            }
        }
    )*};
}
pub(crate) use words;

/// What every client reads anyway, so its code is there already.
macro_rules! whole {
    ($($type:ty),*) => {$(
        impl Read for $type {
            fn of(data: &Value) -> Option<Self> {
                aulora_api::read(data)
            }
        }
    )*};
}

macro_rules! numbers {
    ($($type:ty: $as:ident),*) => {$(
        impl Read for $type {
            fn of(data: &Value) -> Option<Self> {
                data.$as()?.try_into().ok()
            }
        }
    )*};
}
numbers!(i64: as_i64, u64: as_u64, u32: as_u64, u16: as_u64, u8: as_u64);

impl Read for bool {
    fn of(data: &Value) -> Option<Self> {
        data.as_bool()
    }
}

impl Read for String {
    fn of(data: &Value) -> Option<Self> {
        data.as_str().map(str::to_owned)
    }
}

impl Read for Id {
    fn of(data: &Value) -> Option<Self> {
        Self::new(data.as_str()?)
    }
}

impl<T: Read> Read for Option<T> {
    fn of(data: &Value) -> Option<Self> {
        if data.is_null() {
            return Some(None);
        }
        T::of(data).map(Some)
    }

    fn missing() -> Option<Self> {
        Some(None)
    }
}

impl<T: Read> Read for Vec<T> {
    fn of(data: &Value) -> Option<Self> {
        let mut all = vec![];
        for one in data.as_array()? {
            all.push(T::of(one)?);
        }
        Some(all)
    }
}

impl<A: Read, B: Read> Read for (A, B) {
    fn of(data: &Value) -> Option<Self> {
        match data.as_array()?.as_slice() {
            [a, b] => Some((A::of(a)?, B::of(b)?)),
            _ => None,
        }
    }
}

whole!(Message, Window);
words!(
    CallKind,
    CallStatus,
    MeetingStatus,
    WaitingKind,
    WaitingState,
    Service,
    State,
    github::Reason,
    people::Choice,
    Deed,
    Dnd,
    Level,
    NoticeKind,
);

// These are whole, because the rules use all of them.

object!(Cursor { at: "at", id: "id" });
object!(ThreadCursor {
    mentioned: "mentioned",
    last: "last",
});
object!(Followed {
    root: "root",
    mentioned: "mentioned",
    replied: "replied",
});
object!(ThreadPage {
    items: "items",
    next: "next",
});
object!(ThreadView {
    root: "root",
    replies: "replies",
    following: "following",
});
object!(LooseReplies {
    messages: "messages",
    seq: "seq",
});
object!(CardTitle {
    card: "card",
    board: "board",
    title: "title",
});
object!(Preference default {
    level: "level",
    mute: "mute",
    no_broadcasts: "noBroadcasts",
});
object!(ChannelPreference {
    channel: "channel",
    preference: "preference",
});
object!(Preferences {
    workspace: "workspace",
    dnd: "dnd",
    no_reviews: "noReviews",
    no_connections: "noConnections",
    channels: "channels",
    next: "next",
});
object!(Woken {
    wake: "wake",
    kind: "kind",
    subject: "subject",
    channel: "channel",
    at: "at",
});
object!(GoneNotice {
    kind: "kind",
    subject: "subject",
});
object!(Waits {
    id: "id",
    kind: "kind",
    subject: "subject",
    channel: "channel",
    deed: "deed",
    by: "by",
    at: "at",
    seen: "seen",
    count: "count" or 1,
});
object!(ForYou { entries: "entries" });
object!(WaitsChange {
    id: "id",
    entry: "entry",
});
object!(SeenForYou {
    entries: "entries",
    until: "until",
});

impl Read for Mute {
    fn of(data: &Value) -> Option<Self> {
        let data = data.as_object()?;
        match data.get("type")?.as_str()? {
            "forever" => Some(Self::Forever),
            "until" => field(data, "at").map(Self::Until),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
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
object!(Call {
    id: "id",
    channel: "channel",
    kind: "kind",
    status: "status",
    initiator: "initiator",
    version: "version",
    ringing: "ringing",
    participants: "participants",
});

#[derive(Clone, Debug)]
pub(crate) struct Participant {
    pub user: Id,
}
object!(Participant { user: "user" });

#[derive(Debug)]
pub(crate) struct Calls {
    pub calls: Vec<Call>,
}
object!(Calls { calls: "calls" });

#[derive(Debug)]
pub(crate) struct CallChange {
    pub id: Id,
    pub call: Option<Call>,
}
object!(CallChange {
    id: "id",
    call: "call",
});

#[derive(Clone, Debug)]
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
object!(Meeting {
    id: "id",
    title: "title",
    starts_at: "startsAt",
    opens_at: "opensAt",
    created_by: "createdBy",
    status: "status",
    call: "call",
    invited: "invited",
});

/// At the door of a meeting.
#[derive(Clone, Debug)]
pub(crate) struct Waiting {
    pub meeting: Id,
    pub user: Id,
    pub kind: WaitingKind,
    pub state: WaitingState,
    pub requested_at: i64,
}
object!(Waiting {
    meeting: "meeting",
    user: "user",
    kind: "kind",
    state: "state",
    requested_at: "requestedAt",
});

#[derive(Debug)]
pub(crate) struct Meetings {
    pub meetings: Vec<Meeting>,
    pub waiting: Vec<Waiting>,
}
object!(Meetings {
    meetings: "meetings",
    waiting: "waiting",
});

#[derive(Debug)]
pub(crate) struct MeetingChange {
    pub id: Id,
    pub meeting: Option<Meeting>,
}
object!(MeetingChange {
    id: "id",
    meeting: "meeting",
});

#[derive(Debug)]
pub(crate) struct WaitingChange {
    pub meeting: Id,
    pub waiting: Vec<Waiting>,
}
object!(WaitingChange {
    meeting: "meeting",
    waiting: "waiting",
});

/// Something on GitHub that waits for this person.
#[derive(Clone, Debug)]
pub(crate) struct Queued {
    pub reason: github::Reason,
    pub item: Item,
    /// What the list "For you" calls it.
    pub entry: Option<Id>,
}
object!(Queued {
    reason: "reason",
    item: "item",
    entry: "entry",
});

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub repository: String,
    pub number: u64,
    pub title: String,
}
object!(Item {
    repository: "repository",
    number: "number",
    title: "title",
});

#[derive(Debug)]
pub(crate) struct Queue {
    pub items: Vec<Queued>,
    /// Nothing before the first time, and then there are no items either.
    pub synced_at: Option<i64>,
}
object!(Queue {
    items: "items",
    synced_at: "syncedAt" or None,
});

#[derive(Clone, Debug)]
pub(crate) struct Connection {
    pub service: Service,
    pub state: State,
    pub id: Option<Id>,
}
object!(Connection {
    service: "service",
    state: "state",
    id: "id",
});

#[derive(Debug)]
pub(crate) struct Card {
    pub board: Id,
    pub summary: Titled,
}
object!(Card {
    board: "board",
    summary: "summary",
});

#[derive(Debug)]
pub(crate) struct Titled {
    pub title: String,
}
object!(Titled { title: "title" });

/// Somebody did something on a card.
#[derive(Debug)]
pub(crate) struct OnCard {
    pub board: Id,
    pub card: Id,
    pub actor: Id,
}
object!(OnCard {
    board: "board",
    card: "card",
    actor: "actor",
});

#[derive(Clone, Debug)]
pub(crate) struct FileNotice {
    pub id: String,
    /// The same for this.
    pub entry: Option<Id>,
    pub file: Id,
    pub lines: Vec<String>,
    pub at: i64,
}
object!(FileNotice {
    id: "id",
    entry: "entry",
    file: "file",
    lines: "lines",
    at: "at",
});

#[derive(Debug)]
pub(crate) struct Status {
    pub choice: people::Choice,
}
object!(Status { choice: "choice" });

#[cfg(test)]
pub(crate) mod tests {
    use aulora_api::{Query, board, calls, chat::Mentions, connections, files, meetings};
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::json;
    use std::fmt::Debug;

    use super::*;
    use crate::{Entry, Place, Settings, book::Book, tests::world, waits::Kept};

    /// Reads it as the whole type, writes that again as a server does, and reads the short one.
    fn both<W: Serialize + DeserializeOwned, S: Read>(data: Value) -> (W, S) {
        let whole: W = serde_json::from_value(data).expect("the API's type");
        let text = serde_json::to_string(&whole).unwrap();
        let short = read(&text).expect("the short one");
        (whole, short)
    }

    /// Each of these, and each with a field less, with one more, and with a field that is null, a
    /// word or a list, is the same for both readers. Returns how many both could read.
    pub(crate) fn agree<T: Read + DeserializeOwned + PartialEq + Debug>(all: &[Value]) -> usize {
        let mut found = 0;
        let mut check = |data: &Value| {
            let own = T::of(data);
            assert_eq!(own, T::deserialize(data).ok(), "{data}");
            found += usize::from(own.is_some());
        };
        for data in all {
            check(data);
            let Some(fields) = data.as_object() else {
                continue;
            };
            let mut more = fields.clone();
            more.insert("another".into(), json!([1]));
            check(&Value::Object(more));
            for name in fields.keys() {
                let mut less = fields.clone();
                less.remove(name);
                check(&Value::Object(less));
                for other in [
                    Value::Null,
                    json!("word"),
                    json!(["word"]),
                    json!(-1),
                    json!(1.5),
                ] {
                    let mut wrong = fields.clone();
                    wrong.insert(name.clone(), other);
                    check(&Value::Object(wrong));
                }
            }
        }
        check(&Value::Null);
        check(&json!("word"));
        found
    }

    #[test]
    fn the_whole_types_are_read_as_serde_reads_them() {
        let id = |text: &str| Id::new(text).unwrap();
        let message = Message {
            id: id("m1"),
            channel: id("general"),
            seq: 7,
            author: id("theo"),
            at: 5,
            body: Some("Hello".into()),
            thread: None,
            reply_to: None,
            attachments: vec![],
            mentions: Mentions::default(),
            mentions_me: false,
            reactions: vec![],
            replies: None,
            edited_at: None,
            deleted_at: None,
            pinned_at: None,
            system: None,
        };
        let last = json!({"at": 5, "id": "m1"});
        let cursor = json!({"mentioned": true, "last": last});
        assert!(agree::<Cursor>(std::slice::from_ref(&last)) > 1);
        assert!(agree::<ThreadCursor>(std::slice::from_ref(&cursor)) > 1);
        let followed = json!({"root": message, "mentioned": false, "replied": true});
        assert!(agree::<Followed>(std::slice::from_ref(&followed)) > 1);
        let page = json!({"items": [followed], "next": cursor});
        assert!(agree::<ThreadPage>(&[page]) > 1);
        let window = json!({"messages": [message], "older": false, "newer": true});
        let view = json!({"root": message, "replies": window, "following": true});
        assert!(agree::<ThreadView>(&[view]) > 1);
        let loose = json!({"messages": [message], "seq": 9});
        assert!(agree::<LooseReplies>(&[loose]) > 1);
        let title = json!({"card": "k1", "board": "b1", "title": "Paint"});
        assert!(agree::<CardTitle>(&[title]) > 1);
    }

    #[test]
    fn a_place_and_the_stored_list_are_read_as_serde_reads_them() {
        let id = |text: &str| Id::new(text).unwrap();
        let places = [
            Place::Channel {
                channel: id("c"),
                message: Some(id("m")),
            },
            Place::Thread {
                channel: id("c"),
                thread: id("t"),
                message: None,
            },
            Place::Call {
                call: id("k"),
                channel: Some(id("c")),
            },
            Place::Meeting { meeting: id("t") },
            Place::Card {
                board: Some(id("b")),
                card: id("k"),
            },
            Place::Review {
                repository: "ridge/maps".into(),
                number: 7,
            },
            Place::Connections,
            Place::File { file: id("f") },
            Place::ForYou,
            Place::Own {
                route: "/settings".into(),
            },
        ];
        for place in places {
            let data = serde_json::to_value(&place).unwrap();
            assert!(agree::<Place>(std::slice::from_ref(&data)) > 1, "{data}");
            assert_eq!(Place::of(&data), Some(place));
        }
        let place = json!({"type": "card", "board": null, "card": "k"});
        let entry = json!({"id": "card:k", "kind": "card", "place": place, "who": "theo",
            "name": "Theo", "title": "Paint", "text": null, "at": 5, "when": null, "count": 1,
            "new": true, "quiet": false, "canBeSeen": true, "mark": ["e1", 5]});
        assert!(agree::<Entry>(std::slice::from_ref(&entry)) > 5);
        let seen = json!({"entries": null, "until": 5});
        let kept = json!({"at": 5, "rows": [entry], "seen": [seen]});
        assert!(agree::<Kept>(&[kept, json!({})]) > 5);
    }

    /// Reads what is stored as this version does, and holds it to serde, which read it before.
    fn stored<T: Read + DeserializeOwned + PartialEq + Debug>(text: &str) -> Option<T> {
        let own = read::<T>(text);
        assert_eq!(own, serde_json::from_str(text).ok(), "{text}");
        own
    }

    /// Word for word what earlier builds of 2.0 wrote, with fields that are gone since.
    #[test]
    fn what_earlier_builds_stored_is_still_read() {
        let first = r#"{"since":100,"cursor":7,"decided":[["message:a",101],["card:k",102]],
            "shown":[{"id":"h/mira/message:a","place":{"type":"channel","channel":"c1",
                "message":"a"},"at":101,"seq":4,"until":null}],
            "items":[{"id":"card:k","kind":"card","place":{"type":"card","board":"b1","card":"k"},
                "who":"theo","deed":"assigned","at":102,"late":false}],
            "seen":[["card:k",103]]}"#;
        let book: Book = stored(first).unwrap();
        assert_eq!((book.since, book.cursor), (100, Some(7)));
        assert!(book.is_decided("message:a", i64::MAX));
        assert_eq!(book.decided.len(), 2);
        assert_eq!((book.shown.len(), book.shown[0].seq), (1, 4));
        // The next one had no `items`. The order of the fields says nothing.
        let next = r#"{"seen":[["card:k",103]],"shown":[{"at":5,"place":{"card":"k","board":null,
            "type":"card"},"id":"x"}],"decided":[],"cursor":null,"since":100}"#;
        let book: Book = stored(next).unwrap();
        assert_eq!((book.shown[0].seq, book.shown[0].until), (0, None));

        // Its rows had no `name`.
        let kept = r#"{"at":500,"rows":[{"id":"card:k","kind":"card","place":{"type":"card",
            "board":"b1","card":"k"},"who":"theo","title":"Paint the signs","text":null,"at":400,
            "when":null,"count":1,"new":true,"quiet":false,"canBeSeen":true,"mark":["e1",400]}],
            "seen":[{"entries":["e1"],"until":450},{"entries":null,"until":460}]}"#;
        let kept: Kept = stored(kept).unwrap();
        assert_eq!((kept.at, kept.seen.len()), (Some(500), 2));
        assert_eq!((kept.rows.len(), &kept.rows[0].name), (1, &None));
        assert!(kept.rows[0].mark.is_some());

        // The sounds of calls came later, and are on.
        let own = r#"{"on":true,"content":"who","sounds":{"message":false,"mention":true,
            "ring":true,"volume":25},"badge":false,"hours":{"on":true,"days":31,"from":1320,
            "to":420},"pausedUntil":null,"callsRing":false}"#;
        let own: Settings = stored(own).unwrap();
        assert!(!own.sounds.message && own.sounds.joined && own.sounds.connected);
        assert_eq!((own.sounds.volume, own.hours.days), (25, 31));
        assert!(!own.badge && !own.calls_ring);
    }

    /// Nothing of ours is written like this. If it were, both would start anew.
    #[test]
    fn a_number_with_a_fraction_is_none_of_ours() {
        assert_eq!(stored::<Book>(r#"{"since":100.0}"#), None);
        assert_eq!(stored::<Kept>(r#"{"at":1e3}"#), None);
        assert_eq!(stored::<Settings>(r#"{"sounds":{"volume":25.0}}"#), None);
        assert_eq!(stored::<Settings>(r#"{"sounds":{"volume":256}}"#), None);
        assert_eq!(stored::<Settings>("{"), None);
        // A newer version can add what this one doesn't know.
        let newer = r#"{"on":false,"later":{"many":[1,2.5,null]}}"#;
        assert!(!stored::<Settings>(newer).unwrap().on);
    }

    #[test]
    fn choices_are_read_as_serde_reads_them() {
        let mutes = [
            json!({"type": "forever"}),
            json!({"type": "until", "at": 5}),
        ];
        assert!(agree::<Mute>(&mutes) > 3);
        let own = json!({"level": "mentions", "mute": mutes[1], "noBroadcasts": true});
        assert!(agree::<Preference>(&[own.clone(), json!({})]) > 5);
        let channel = json!({"channel": "general", "preference": own});
        assert!(agree::<ChannelPreference>(std::slice::from_ref(&channel)) > 1);
        let all = json!({"workspace": own, "dnd": "allButCalls", "noReviews": false,
            "noConnections": true, "channels": [channel], "next": "general"});
        assert!(agree::<Preferences>(&[all]) > 1);
    }

    #[test]
    fn what_waits_is_read_as_serde_reads_it() {
        let one = json!({"id": "e1", "kind": "missedCall", "subject": "k", "channel": "general",
            "deed": "missed", "by": "theo", "at": 5, "seen": false, "count": 2});
        assert!(agree::<Waits>(std::slice::from_ref(&one)) > 3);
        assert_eq!(Waits::of(&one).unwrap().count, 2);
        assert!(agree::<ForYou>(&[json!({"entries": [one]})]) > 1);
        assert!(agree::<WaitsChange>(&[json!({"id": "e1", "entry": one})]) > 1);
        assert!(agree::<SeenForYou>(&[json!({"entries": ["e1"], "until": 5})]) > 1);
        let woken = json!({"wake": "w1", "kind": "ring", "subject": "k", "channel": "general",
            "at": 5});
        assert!(agree::<Woken>(&[woken]) > 1);
        assert!(agree::<GoneNotice>(&[json!({"kind": "ring", "subject": "k"})]) > 1);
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
