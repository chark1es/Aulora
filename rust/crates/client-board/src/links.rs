//! The titles of what a card links to. The target's own feature is asked, which
//! answers only for what the reader may see.
//!
//! Only the title is read out of an answer. In a browser, code that reads whole
//! meetings, notes and files would be an eighth of what a card weighs.
use aulora_api::{
    Id, Query,
    board::{GetCard, Link, LinkKind},
    files,
    meetings::GetMeeting,
    notes::GetNote,
};
use serde_json::Value;

/// The name of the query and its arguments. `None` for a channel, which the
/// client knows, and for a message, which has no title.
pub fn question(link: &Link) -> Option<(&'static str, String)> {
    fn asked<Q: Query>(query: &Q) -> Option<(&'static str, String)> {
        Some((Q::NAME, serde_json::to_string(query).ok()?))
    }
    let id = link.id.clone();
    match link.kind {
        LinkKind::Note => asked(&GetNote { note: id }),
        LinkKind::Meeting => asked(&GetMeeting { meeting: id }),
        LinkKind::Card => asked(&GetCard { card: id }),
        LinkKind::Drive => asked(&files::Open { file: id }),
        LinkKind::Channel | LinkKind::Message => None,
    }
}

/// The title in the answer. `None` if there is none, also because what is stored
/// can't be read any more.
pub fn title(kind: LinkKind, answer: &Value) -> Option<String> {
    let place = match kind {
        LinkKind::Note | LinkKind::Card => "/summary/title",
        LinkKind::Meeting => "/title",
        LinkKind::Drive => "/file/name",
        LinkKind::Channel | LinkKind::Message => return None,
    };
    let title = answer.pointer(place)?.as_str()?;
    (!title.is_empty()).then(|| title.to_owned())
}

/// The board of a linked card, which its address needs.
pub fn board(answer: &Value) -> Option<Id> {
    Id::new(answer.get("board")?.as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{
        board::{Card, CardSummary, Priority, Timer},
        meetings::{Meeting, MeetingStatus},
        notes::{Note, NoteSummary},
    };
    use serde_json::{json, to_value};

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn note(title: &str) -> Value {
        let summary = NoteSummary {
            id: id("n"),
            folder: None,
            title: title.into(),
            preview: String::new(),
            tags: vec![],
            creator: id("u"),
            last_editor: id("u"),
            created_at: 1,
            updated_at: 1,
            revision: 1,
            archived: false,
            damaged: false,
        };
        let body = String::new();
        to_value(Note { summary, body }).unwrap()
    }

    /// Whoever renames a field in one of these types hears of it here.
    #[test]
    fn a_title_is_where_the_types_have_it() {
        assert_eq!(title(LinkKind::Note, &note("Tar")), Some("Tar".into()));
        // One that can't be read.
        assert_eq!(title(LinkKind::Note, &note("")), None);

        let meeting = Meeting {
            id: id("m"),
            title: "Trail day".into(),
            description: String::new(),
            starts_at: 1,
            duration_minutes: None,
            lead_minutes: 0,
            opens_at: 1,
            ends_at: 2,
            channel: None,
            invite_only: true,
            people: vec![],
            roles: vec![],
            created_by: id("u"),
            status: MeetingStatus::Scheduled,
            locked: false,
            call: None,
            invited: true,
            hosts: false,
            early: false,
            copied: false,
            note: None,
        };
        let answer = to_value(meeting).unwrap();
        assert_eq!(title(LinkKind::Meeting, &answer), Some("Trail day".into()));

        let summary = CardSummary {
            id: id("c"),
            column: "todo".into(),
            title: "Order shingles".into(),
            priority: Priority::None,
            labels: vec![],
            assignees: vec![],
            start_at: None,
            due_at: None,
            estimate_minutes: None,
            has_notes: false,
            checklist_done: 0,
            checklist_total: 0,
            links: 0,
            files: 0,
            timer: Timer {
                tracked_ms: 0,
                running: None,
            },
            archived: false,
            creator: id("u"),
            created_at: 1,
            updated_at: 1,
            revision: 1,
            changes: 0,
            damaged: false,
        };
        let card = Card {
            board: id("b"),
            summary,
            notes: String::new(),
            checklist: vec![],
            github_links: vec![],
            links: vec![],
            files: vec![],
        };
        let answer = to_value(card).unwrap();
        let found = title(LinkKind::Card, &answer);
        assert_eq!(found, Some("Order shingles".into()));
        assert_eq!(board(&answer), Some(id("b")));

        // It has to be a whole answer, so that the place of the name is checked too.
        let opened = json!({
            "file": {
                "id": "f", "name": "Roof.pdf", "format": "pdf", "place": {"kind": "private"},
                "owner": "u", "people": [], "revision": 1, "size": 1, "savedBy": "u",
                "savedAt": 1, "createdAt": 1, "canEdit": false, "canManage": false,
                "conflicts": 0, "lost": false, "deletedAt": null,
            },
            "way": "view", "reason": null, "url": null, "links": [], "copyOf": null,
        });
        let opened: files::Opened = serde_json::from_value(opened).unwrap();
        let mut answer = to_value(opened).unwrap();
        assert_eq!(title(LinkKind::Drive, &answer), Some("Roof.pdf".into()));
        answer["file"]["name"] = Value::Null;
        assert_eq!(title(LinkKind::Drive, &answer), None);
    }

    #[test]
    fn each_kind_asks_its_own_feature() {
        let ask = |kind| {
            question(&Link {
                kind,
                id: id("x"),
                within: None,
            })
        };
        for (kind, name, args) in [
            (LinkKind::Note, "notes.note", r#"{"note":"x"}"#),
            (LinkKind::Meeting, "meetings.get", r#"{"meeting":"x"}"#),
            (LinkKind::Card, "board.card", r#"{"card":"x"}"#),
            (LinkKind::Drive, "files.open", r#"{"file":"x"}"#),
        ] {
            assert_eq!(ask(kind), Some((name, args.into())));
        }
        assert_eq!(ask(LinkKind::Channel), None);
        assert_eq!(ask(LinkKind::Message), None);
    }
}
