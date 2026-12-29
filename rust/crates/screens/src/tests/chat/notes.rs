//! Notes, from what a screen shows to what leaves for the server.

use std::time::{Duration, Instant};

use aulora_api::notes::{
    Folder, FolderChange, Library, Note, NoteChange, NoteSummary, NoteText, Revision,
    RevisionAction, RevisionEntry, Tag, TagChange,
};
use aulora_client_notes::{Order, Which};
use serde::Serialize;

use super::*;
use crate::{
    notes::{Act, Name, Pane as Screen},
    paper::{Format, Paper, Typing},
    prose::Kind as Look,
};

const ALL: [Permission; 4] = [
    Permission::ViewNotes,
    Permission::CreateNotes,
    Permission::EditNotes,
    Permission::DeleteNotes,
];

fn note(name: &str, revision: i64, body: &str) -> Note {
    let summary = NoteSummary {
        id: id(name),
        folder: None,
        title: format!("Title of {name}"),
        preview: format!("Start of {name}"),
        tags: vec![],
        creator: id("theo"),
        last_editor: id("theo"),
        created_at: NOW.unix,
        updated_at: NOW.unix + revision,
        revision,
        archived: false,
        damaged: false,
    };
    Note {
        summary,
        body: body.into(),
    }
}

/// Two folders, one in the other, a tag, and these notes.
fn library(notes: &[&Note]) -> Library {
    let folder = |name: &str, title: &str, parent: Option<&str>| Folder {
        id: id(name),
        parent: parent.map(id),
        name: title.into(),
        position: 0,
        revision: 1,
    };
    Library {
        folders: vec![
            folder("trips", "Trips", None),
            folder("alps", "Alps", Some("trips")),
        ],
        tags: vec![Tag {
            id: id("soon"),
            name: "Soon".into(),
            color: "#3366cc".into(),
            revision: 1,
        }],
        notes: notes.iter().map(|note| note.summary.clone()).collect(),
        next: None,
    }
}

impl Phone {
    /// Connected and in the library, with all rights.
    fn with_notes(notes: &[&Note]) -> Self {
        let mut this = Self::new();
        this.grant(&ALL);
        this.show(Screen::Home);
        this.library(notes);
        this
    }

    fn library(&mut self, notes: &[&Note]) {
        self.hear(Server::Snapshot {
            stream: "notes".into(),
            head: 10,
            data: json!(library(notes)),
        });
        self.hear(Server::Ready {
            stream: "notes".into(),
            cursor: 10,
        });
    }

    fn grant(&mut self, rights: &[Permission]) {
        let mut data = workspace(&[], &[]);
        data["workspace"]["addons"] = json!(["notes"]);
        let me = &mut data["access"]["me"];
        me["permissions"] = json!(Permissions::of(rights));
        me["sections"] = json!([["notes", "available"]]);
        self.hear(snapshot("workspace", data));
    }

    fn notes(&mut self, act: Act) {
        self.act(&Action::Notes(self.account, act));
    }

    fn show(&mut self, screen: Screen) {
        self.notes(Act::Open(screen));
    }

    /// Answers the last request of this kind.
    fn notes_say(&mut self, query: &str, body: &impl Serialize) {
        let path = format!("/v2/query/notes.{query}");
        let requests = sent(&self.out);
        let last = requests.iter().rfind(|(_, to, _)| *to == path);
        let ticket = last.expect("a request").0;
        let body = json!(body);
        self.call(|client, now| client.handle(reply(ticket, 200, body), now));
    }

    /// Opens a note to read.
    fn read(&mut self, note: &Note) {
        self.show(Screen::Note(note.summary.id.clone()));
        self.notes_say("note", note);
    }

    /// The same, and goes to its fields.
    fn begin(&mut self, note: &Note) {
        self.read(note);
        self.notes(Act::Write(note.summary.id.clone()));
        self.fills(&Paper::Note(note.summary.id.clone()));
    }

    fn reports(&mut self, paper: &Paper, field: usize, typing: Typing) {
        let account = self.account;
        self.call(|client, now| client.wrote_page((account, paper, field), typing, now));
    }

    /// Someone typed this, and the caret is at its end.
    fn typed(&mut self, paper: &Paper, field: usize, text: &str) {
        let end = text.encode_utf16().count();
        let typing = Typing {
            text: text.into(),
            chosen: end..end,
            is_composing: false,
        };
        self.reports(paper, field, typing);
    }

    /// Puts into the fields what they need, as an app does after every call.
    fn fills(&mut self, paper: &Paper) -> Vec<Option<String>> {
        let page = self.sheet(paper);
        let mut all = vec![];
        for (at, field) in page.fields.into_iter().enumerate() {
            let text = field.fill.as_ref().map(|fill| fill.text.clone());
            if let Some(fill) = field.fill {
                let end = fill.text.encode_utf16().count();
                let typing = Typing {
                    text: fill.text,
                    chosen: fill.chosen.unwrap_or(end..end),
                    is_composing: false,
                };
                self.reports(paper, at, typing);
            }
            all.push(text);
        }
        assert!(
            self.sheet(paper)
                .fields
                .iter()
                .all(|own| own.fill.is_none())
        );
        all
    }

    /// Somebody else saved this.
    fn saved(&mut self, seq: i64, note: &Note) {
        self.note_changed(seq, &note.summary.id, Some(note.summary.clone()));
    }

    fn note_changed(&mut self, seq: i64, note: &Id, summary: Option<NoteSummary>) {
        let change = NoteChange {
            id: note.clone(),
            note: summary,
        };
        self.library_changed(seq, "note", &change);
    }

    fn library_changed(&mut self, seq: i64, kind: &str, change: &impl Serialize) {
        self.hear(Server::Event {
            stream: "notes".into(),
            seq,
            kind: kind.into(),
            data: Some(json!(change)),
        });
    }

    /// Somebody did something with a folder, and it is like this now.
    fn folder_is(
        &mut self,
        seq: i64,
        name: &str,
        title: &str,
        parent: Option<&str>,
        revision: i64,
    ) {
        let folder = Folder {
            id: id(name),
            parent: parent.map(id),
            name: title.into(),
            position: 0,
            revision,
        };
        let change = FolderChange {
            id: id(name),
            folder: Some(folder),
        };
        self.library_changed(seq, "folder", &change);
    }

    /// The same with the tag.
    fn tag_is(&mut self, seq: i64, name: &str, color: &str, revision: i64) {
        let tag = Tag {
            id: id("soon"),
            name: name.into(),
            color: color.into(),
            revision,
        };
        let change = TagChange {
            id: id("soon"),
            tag: Some(tag),
        };
        self.library_changed(seq, "tag", &change);
    }

    /// What stands under the only field, and the buttons below it.
    fn name_says(&self, paper: &Paper) -> (Option<String>, Vec<String>) {
        let page = self.sheet(paper);
        let state = page.fields[0].state.clone();
        let labels = page.buttons.into_iter().map(|button| button.label);
        (state.map(|(words, _)| words), labels.collect())
    }

    /// Someone begins to rename the folder "Trips".
    fn renames(&mut self) -> Paper {
        self.show(Screen::Menu(Which::Folder(id("trips"))));
        self.tap("Rename");
        let paper = Paper::NoteName(Name::Rename(id("trips")));
        self.fills(&paper);
        paper
    }

    /// And to change the tag "Soon".
    fn retags(&mut self) -> Paper {
        self.show(Screen::Menu(Which::Tag(id("soon"))));
        self.tap("Change its name or color");
        let paper = Paper::NoteName(Name::EditTag(id("soon")));
        self.fills(&paper);
        paper
    }

    /// Taps the row with this title.
    pub(super) fn tap(&mut self, title: &str) {
        let rows = view(&mut self.client).rows;
        let row = rows.iter().find(|row| row.title == title);
        let row = row.unwrap_or_else(|| panic!("no {title}: {rows:?}"));
        let (action, _) = row.tap.clone().expect("something to tap");
        self.act(&action);
    }

    pub(super) fn labels(&mut self) -> Vec<String> {
        let buttons = view(&mut self.client).shape.buttons;
        buttons.into_iter().map(|button| button.label).collect()
    }

    fn heading(&mut self) -> String {
        view(&mut self.client).shape.title
    }

    /// What the note says, a row at a time.
    fn lines(&mut self) -> Vec<String> {
        let rows = view(&mut self.client).rows.into_iter();
        let lines = rows.filter(|row| row.prose.is_some());
        lines.map(|row| row.detail).collect()
    }

    /// The app ends and starts again on the same phone. It isn't connected then.
    fn restart(self) -> Self {
        let place = serde_json::to_string(&self.client.place()).unwrap();
        let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
        client.resume(serde_json::from_str::<Option<_>>(&place).unwrap().unwrap());
        client.shown(true, NOW);
        let saved = Saved {
            accounts: vec![kept("mira")],
            visit: None,
        };
        let out = client.handle(Event::Recalled(Ok(saved)), NOW);
        let account = client.accounts.all()[0].number;
        let stores = self.stores.into_values();
        let stores = stores.map(|(store, _)| (account, (store, Hands::default())));
        let mut this = Self::before(client, &out, stores.collect());
        this.settle(out);
        this
    }
}

fn paper(note: &str) -> Paper {
    Paper::Note(id(note))
}

#[test]
fn the_library_has_its_folders_and_tags_and_opens_from_the_workspace() {
    let mut inside = note("a", 1, "");
    inside.summary.folder = Some(id("alps"));
    inside.summary.tags = vec![id("soon")];
    let other = note("b", 2, "");
    let mut phone = Phone::with_notes(&[&inside, &other]);
    phone.act(&Action::Back);
    phone.tap("Notes");
    let shown = view(&mut phone.client);
    assert_eq!((shown.shape.title.as_str(), shown.status), ("Notes", None));
    let rows: Vec<(&str, &str, u8)> = shown
        .rows
        .iter()
        .map(|row| (row.title.as_str(), row.detail.as_str(), row.depth))
        .collect();
    let wanted = [
        ("All notes", "2 notes", 0),
        ("Without a folder", "1 note", 0),
        ("Archive", "0 notes", 0),
        ("Folders", "", 0),
        ("Trips", "0 notes", 0),
        ("Alps", "1 note", 1),
        ("New folder", "", 0),
        ("Tags", "", 0),
        ("Soon", "1 note", 0),
        ("New tag", "", 0),
    ];
    assert_eq!(rows, wanted);
    assert_eq!(shown.rows[8].color.as_deref(), Some("#3366cc"));
    // A folder has those inside it, and then its notes.
    phone.tap("Trips");
    phone.tap("Alps");
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.title, "Alps");
    assert_eq!(shown.rows[0].title, "Title of a");
    assert_eq!(shown.rows[0].detail, "Soon · Start of a");
    assert_eq!(shown.rows[0].at, Some(NOW.unix + 1));
}

/// In every list, also after another start: see the test of the notebook.
#[test]
fn a_list_of_notes_goes_by_what_someone_chose() {
    let mut maps = note("a", 1, "");
    maps.summary.title = "maps".into();
    maps.summary.created_at = NOW.unix - 5;
    let mut rope = note("b", 2, "");
    rope.summary.title = "Rope".into();
    rope.summary.created_at = NOW.unix - 9;
    let mut phone = Phone::with_notes(&[&maps, &rope]);
    phone.show(Screen::List(Which::All));
    let titles = |phone: &mut Phone| -> Vec<(String, Option<i64>)> {
        let rows = view(&mut phone.client).rows.into_iter();
        let notes = rows.filter(|row| row.title != "Sort by");
        notes.map(|row| (row.title, row.at)).collect()
    };
    let line = |title: &str, at| (title.to_owned(), Some(at));
    let changed = [line("Rope", NOW.unix + 2), line("maps", NOW.unix + 1)];
    assert_eq!(titles(&mut phone), changed);
    assert_eq!(phone.row("Sort by").detail, "Recently updated");

    phone.tap("Sort by");
    let shown = view(&mut phone.client);
    let choices: Vec<(&str, Option<bool>)> = shown
        .rows
        .iter()
        .map(|row| (row.title.as_str(), row.check))
        .collect();
    let wanted = [
        ("Recently updated", Some(true)),
        ("Recently created", Some(false)),
        ("Title (A–Z)", Some(false)),
    ];
    assert_eq!(choices, wanted);
    phone.tap("Recently created");
    // The times are those that the list goes by.
    let made = [line("maps", NOW.unix - 5), line("Rope", NOW.unix - 9)];
    assert_eq!(titles(&mut phone), made);
    assert_eq!(phone.row("Sort by").detail, "Recently created");

    phone.notes(Act::Sort(Order::Title));
    assert_eq!(titles(&mut phone)[0].0, "maps");
    // One note has no order.
    phone.show(Screen::List(Which::Archived));
    assert!(titles(&mut phone).is_empty());
    let rows = view(&mut phone.client).rows;
    assert!(rows.iter().all(|row| row.title != "Sort by"));
}

#[test]
fn a_note_is_read_first_and_saved_after_a_pause_in_typing() {
    let a = note("a", 1, "# Plan\n\nBring **maps**.\n\n- [ ] rope");
    let mut phone = Phone::with_notes(&[&a]);
    phone.read(&a);
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.paper, None);
    assert_eq!(shown.shape.title, "Title of a");
    assert!(shown.rows[0].detail.contains("Without a folder"));
    assert_eq!(shown.rows[0].at, Some(NOW.unix + 1));
    assert!(shown.rows[1].is_heading);
    assert_eq!(phone.lines(), ["Plan", "Bring maps.", "rope"]);
    assert_eq!(phone.labels(), ["Edit", "Details"]);

    phone.notes(Act::Write(id("a")));
    let shape = view(&mut phone.client).shape;
    let paper = paper("a");
    assert_eq!(shape.paper, Some((phone.account, paper.clone())));
    assert!(shape.buttons.is_empty() && !shape.is_list);
    let filled = phone.fills(&paper);
    assert_eq!(filled, [Some("Title of a".into()), Some(a.body.clone())]);
    let page = phone.sheet(&paper);
    assert!(page.has_marks && !page.fields[1].is_locked);
    assert_eq!(page.starts_in, Some(1));

    phone.typed(&paper, 1, "Bring maps and rope.");
    let state = |phone: &Phone| phone.sheet(&paper).fields[1].state.clone().unwrap();
    assert_eq!(state(&phone), ("Not saved yet…".into(), false));
    // Another shape would be another screen, in the middle of a word.
    assert_eq!(view(&mut phone.client).shape, shape);
    phone.pass(1_500);
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], "Bring maps and rope.");
    assert_eq!(state(&phone).0, "Saving…");
    phone.done(&call, json!(2));
    assert_eq!(state(&phone).0, "Saved");
    phone.notes(Act::Done(id("a")));
    assert_eq!(phone.heading(), "Title of a");
    assert_eq!(phone.lines(), ["Bring maps and rope."]);
}

#[test]
fn a_long_note_is_kept_and_saved_as_soon_as_a_short_one() {
    let body = ["From the hut along the ridge, and down to the lake."; 500].join("\n\n");
    let a = note("a", 1, &body);
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let paper = paper("a");
    let typed = format!("{body} Then home.");
    phone.typed(&paper, 1, &typed);
    assert!(phone.client.sections.is_busy());
    // The phone has it within a second, whatever happens to the app then.
    phone.pass(1_000);
    assert!(!phone.client.sections.is_busy());
    assert!(phone.left("notes.update").is_empty());
    phone.pass(500);
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], typed);
    phone.done(&call, json!(2));
    let state = phone.sheet(&paper).fields[1].state.clone();
    assert_eq!(state, Some(("Saved".into(), false)));
}

#[test]
fn leaving_the_fields_saves_at_once_also_with_a_swipe() {
    let a = note("a", 1, "one");
    for swipes in [false, true] {
        let mut phone = Phone::with_notes(&[&a]);
        phone.begin(&a);
        phone.typed(&paper("a"), 1, "one two");
        if swipes {
            let account = phone.account;
            // The workspace, the library and the note are left.
            phone.call(|client, now| client.settle(account, 3, now));
        } else {
            phone.act(&Action::Back);
        }
        assert_eq!(phone.left("notes.update").len(), 1);
        assert_eq!(phone.lines(), ["one two"]);
    }
}

#[test]
fn a_box_is_ticked_while_someone_only_reads() {
    let a = note("a", 1, "- [ ] rope\n- [x] tent");
    let mut phone = Phone::with_notes(&[&a]);
    phone.read(&a);
    let rows = view(&mut phone.client).rows;
    let checks: Vec<_> = rows.iter().filter_map(|row| row.check).collect();
    assert_eq!(checks, [false, true]);
    let (action, spoken) = rows[1].tap.clone().unwrap();
    assert_eq!(spoken, "Tick");
    phone.act(&action);
    assert_eq!(view(&mut phone.client).rows[1].check, Some(true));
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], "- [x] rope\n- [x] tent");
}

#[test]
fn what_others_write_comes_in_around_the_caret() {
    let a = note("a", 1, "bring maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let (account, paper) = (phone.account, paper("a"));
    // The last word is selected.
    phone.client.chose((account, &paper, 1), 6..10);
    let theirs = note("a", 2, "please bring maps");
    phone.saved(11, &theirs);
    phone.notes_say("note", &theirs);
    let fill = phone.sheet(&paper).fields[1].fill.clone().unwrap();
    assert_eq!(fill.text, "please bring maps");
    assert_eq!(fill.chosen, Some(13..17));
    // Someone was faster than the fill, and nothing of either is lost.
    phone.typed(&paper, 1, "bring maps now");
    let filled = phone.fills(&paper);
    assert_eq!(filled[1].as_deref(), Some("please bring maps now"));
    phone.pass(1_500);
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], "please bring maps now");
    assert_eq!(call["args"]["revision"], 2);
}

/// Something that happens while someone types.
type Happens = fn(&mut Phone);

/// Whatever the server says between any two letters, all of them stay, in their order.
#[test]
fn no_letter_is_lost_whatever_comes_between_two() {
    const TYPED: &str = " and a rope";
    let comes: [(&str, Happens); 6] = [
        ("a pause", |phone| phone.pass(1_500)),
        ("the answer to a save", |phone| {
            phone.pass(1_500);
            if let Some(call) = phone.left("notes.update").pop() {
                phone.done(&call, json!(2));
            }
        }),
        ("another title", |phone| {
            let mut theirs = note("a", 2, "bring maps");
            theirs.summary.title = "Theirs".into();
            phone.saved(11, &theirs);
            phone.notes_say("note", &theirs);
        }),
        ("another text", |phone| {
            let theirs = note("a", 2, "please bring maps");
            phone.saved(11, &theirs);
            phone.notes_say("note", &theirs);
        }),
        ("a change that is announced, and not here yet", |phone| {
            phone.saved(11, &note("a", 2, ""));
        }),
        ("the whole library again", |phone| {
            phone.library(&[&note("a", 1, "")]);
        }),
    ];
    let paper = paper("a");
    for (what, come) in comes {
        for between in 0..=TYPED.len() {
            let a = note("a", 1, "bring maps");
            let mut phone = Phone::with_notes(&[&a]);
            phone.begin(&a);
            // What the field has. The caret is always at its end.
            let mut field = a.body.clone();
            for (at, letter) in TYPED.char_indices() {
                if at == between {
                    come(&mut phone);
                    if let Some(new) = phone.fills(&paper).pop().flatten() {
                        field = new;
                    }
                }
                field.push(letter);
                phone.typed(&paper, 1, &field);
                // Typing never brings another text into the field.
                assert_eq!(phone.fills(&paper)[1], None, "{what} at {between}");
            }
            if between == TYPED.len() {
                come(&mut phone);
                phone.fills(&paper);
            }
            assert!(field.ends_with(&format!("bring maps{TYPED}")), "{field}");
            // It is also what is kept and saved.
            phone.act(&Action::Back);
            assert_eq!(phone.lines(), [field.as_str()], "{what} at {between}");
        }
    }
}

#[test]
fn a_word_that_is_being_composed_stays_in_its_field() {
    let a = note("a", 1, "maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let paper = paper("a");
    let composing = Typing {
        text: "Titleち".into(),
        chosen: 6..6,
        is_composing: true,
    };
    phone.reports(&paper, 0, composing);
    // Somebody changes the text, the rights go, and the phone turns.
    let theirs = Note {
        body: "two maps".into(),
        ..note("a", 2, "")
    };
    phone.saved(11, &theirs);
    phone.notes_say("note", &theirs);
    phone.grant(&ALL[..1]);
    let fields = phone.sheet(&paper).fields;
    assert_eq!((&fields[0].fill, fields[0].is_locked), (&None, false));
    assert_eq!(fields[1].fill.as_ref().unwrap().text, "two maps");
    assert!(fields[1].is_locked);
    assert_eq!(phone.sheet(&paper).starts_in, None);
    let account = phone.account;
    assert_eq!(phone.client.mark((account, &paper, 0), Format::Bold), None);
}

#[test]
fn half_a_word_leaves_the_phone_only_once_it_is_done() {
    let a = note("a", 1, "maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let paper = paper("a");
    let typing = |is_composing| Typing {
        text: "maps ち".into(),
        chosen: 6..6,
        is_composing,
    };
    phone.reports(&paper, 1, typing(true));
    phone.pass(10_000);
    assert!(phone.left("notes.update").is_empty());
    // It ends without another letter.
    phone.reports(&paper, 1, typing(false));
    phone.pass(1_500);
    assert_eq!(phone.left("notes.update")[0]["args"]["body"], "maps ち");
}

#[test]
fn a_field_that_was_built_anew_gets_its_text_back() {
    let a = note("a", 1, "bring maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let (account, paper) = (phone.account, paper("a"));
    phone.client.chose((account, &paper, 1), 6..10);
    phone.client.page_is_new(account, &paper);
    let fields = phone.sheet(&paper).fields;
    assert_eq!(fields[0].fill.as_ref().unwrap().text, "Title of a");
    let fill = fields[1].fill.clone().unwrap();
    assert_eq!(
        (fill.text.as_str(), fill.chosen),
        ("bring maps", Some(6..10))
    );
}

#[test]
fn a_mark_is_one_change_of_the_field() {
    let a = note("a", 1, "bring maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let (account, paper) = (phone.account, paper("a"));
    phone.client.chose((account, &paper, 1), 6..10);
    let change = phone.client.mark((account, &paper, 1), Format::Bold);
    let change = change.unwrap();
    assert_eq!((change.place, change.with.as_str()), (6..10, "**maps**"));
    assert_eq!(change.chosen, 8..12);
}

/// Both wrote over the same text.
fn contested() -> Phone {
    let a = note("a", 1, "maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    phone.typed(&paper("a"), 1, "mine");
    let theirs = note("a", 2, "theirs");
    phone.saved(11, &theirs);
    phone.notes_say("note", &theirs);
    phone
}

#[test]
fn a_person_sees_both_versions_before_they_choose() {
    let mut phone = contested();
    let page = phone.sheet(&paper("a"));
    // The field keeps what they wrote.
    assert_eq!(page.fields[1].fill, None);
    let (words, needs) = page.fields[1].state.clone().unwrap();
    assert!(words.contains("someone else has changed") && needs);
    let compare = page.buttons[0].clone();
    assert_eq!(compare.label, "Compare the versions");
    phone.act(&compare.action);
    assert_eq!(phone.heading(), "Two versions");
    let rows = view(&mut phone.client).rows;
    let looks: Vec<_> = rows
        .iter()
        .filter_map(|row| Some((&row.prose.as_ref()?.kind, row.detail.as_str())))
        .collect();
    assert_eq!(looks, [(&Look::Removed, "mine"), (&Look::Added, "theirs")]);
    phone.pass(60_000);
    assert!(phone.left("notes.update").is_empty());
    phone.tap("Keep mine");
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], "mine");
    assert_eq!(call["args"]["revision"], 2);
    // They go on writing.
    assert!(view(&mut phone.client).shape.paper.is_some());
}

#[test]
fn taking_their_version_asks_first() {
    let mut phone = contested();
    phone.show(Screen::Conflict(id("a")));
    phone.tap("Take theirs");
    assert_eq!(phone.heading(), "Take their version?");
    phone.act(&Action::Back);
    assert_eq!(phone.heading(), "Two versions");
    phone.tap("Take theirs");
    phone.act(&Action::Continue);
    let filled = phone.fills(&paper("a"));
    assert_eq!(filled[1].as_deref(), Some("theirs"));
    phone.pass(60_000);
    assert!(phone.left("notes.update").is_empty());
}

#[test]
fn one_of_two_versions_can_become_a_note_of_its_own() {
    let mut phone = contested();
    phone.show(Screen::Conflict(id("a")));
    phone.tap("Make a new note of mine");
    let call = phone.left("notes.create").remove(0);
    assert_eq!(call["args"]["body"], "mine");
    phone.done(&call, json!("b"));
    let b = note("b", 1, "mine");
    phone.saved(12, &b);
    phone.notes_say("note", &b);
    assert_eq!(phone.heading(), "Title of b");
    // The first one has only theirs now.
    phone.act(&Action::Back);
    phone.show(Screen::Note(id("a")));
    assert_eq!(phone.lines(), ["theirs"]);
}

#[test]
fn a_note_that_someone_deletes_keeps_the_words_of_whoever_writes() {
    let a = note("a", 1, "maps");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let paper = paper("a");
    phone.typed(&paper, 1, "maps and rope");
    phone.note_changed(11, &id("a"), None);
    let page = phone.sheet(&paper);
    let labels: Vec<&str> = page.buttons.iter().map(|own| own.label.as_str()).collect();
    assert_eq!(labels, ["Make a new note of it", "Copy", "Discard"]);
    assert!(page.fields[1].is_locked);
    phone.act(&page.buttons[1].action);
    let copied = Hint::Copy("Title of a\n\nmaps and rope".into());
    assert_eq!(phone.client.hints(), [copied]);
    // The library still has a way to them.
    phone.act(&Action::Back);
    phone.act(&Action::Back);
    assert_eq!(view(&mut phone.client).rows[0].title, "Title of a");
    phone.tap("Title of a");
    phone.tap("Discard it");
    phone.act(&Action::Continue);
    assert_eq!(phone.heading(), "Notes");
    assert_eq!(view(&mut phone.client).rows[0].title, "All notes");
}

#[test]
fn an_earlier_version_is_compared_and_comes_back() {
    let a = note("a", 3, "new");
    let mut phone = Phone::with_notes(&[&a]);
    phone.read(&a);
    phone.show(Screen::Details(id("a")));
    phone.tap("History");
    let entry = RevisionEntry {
        number: 2,
        actor: id("mira"),
        action: RevisionAction::Updated,
        at: NOW.unix,
    };
    phone.notes_say("history", &[&entry]);
    let rows = view(&mut phone.client).rows;
    assert_eq!(rows[0].title, "Changed by You");
    assert_eq!(rows[0].at, Some(NOW.unix));
    phone.tap("Changed by You");
    assert!(status(&mut phone.client).contains("Loading"));
    let text = |body: &str| NoteText {
        title: "Title of a".into(),
        body: body.into(),
        folder_id: None,
        tag_ids: vec![],
    };
    let revision = Revision {
        entry,
        before: Some(text("first")),
        after: Some(text("old")),
    };
    phone.notes_say("revision", &revision);
    assert_eq!(phone.heading(), "What this change did");
    assert_eq!(phone.lines(), ["first", "old"]);
    phone.tap("Compare with the note now");
    assert_eq!(phone.heading(), "From this version to now");
    assert_eq!(phone.lines(), ["old", "new"]);
    phone.tap("Bring this version back");
    assert!(phone.left("notes.update").is_empty());
    phone.act(&Action::Continue);
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["body"], "old");
    phone.client.hints();
    phone.done(&call, json!(4));
    // The history is closed, and a screen reader hears why.
    assert_eq!(phone.heading(), "Details");
    assert!(matches!(phone.client.hints()[..], [Hint::Say(_)]));
}

#[test]
fn a_new_note_gets_its_name_and_then_its_text() {
    let mut phone = Phone::with_notes(&[]);
    phone.show(Screen::List(Which::Folder(id("trips"))));
    let new = view(&mut phone.client).shape.buttons[0].action.clone();
    phone.act(&new);
    let name = Name::Note(Which::Folder(id("trips")));
    let paper = Paper::NoteName(name);
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.paper, Some((phone.account, paper.clone())));
    phone.fills(&paper);
    phone.notes(Act::Make);
    let state = phone.sheet(&paper).fields[0].state.clone();
    assert_eq!(state, Some(("Give it a name first.".into(), true)));
    phone.typed(&paper, 0, "Pack\ning");
    assert_eq!(phone.fills(&paper), [Some("Pack ing".into())]);
    phone.typed(&paper, 0, "Packing");
    assert_eq!(phone.sheet(&paper).fields[0].state, None);
    assert_eq!(phone.sheet(&paper).starts_in, Some(0));
    phone.notes(Act::Make);
    // The second of two quick taps.
    phone.notes(Act::Make);
    let calls = phone.left("notes.create");
    let [call] = &calls[..] else {
        panic!("{calls:?}")
    };
    assert_eq!(call["args"]["title"], "Packing");
    assert_eq!(call["args"]["folder"], "trips");
    phone.done(call, json!("n"));
    let mut made = note("n", 1, "");
    made.summary.title = "Packing".into();
    phone.saved(11, &made);
    phone.notes_say("note", &made);
    let paper = Paper::Note(id("n"));
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.paper, Some((phone.account, paper.clone())));
    assert_eq!(phone.fills(&paper)[0].as_deref(), Some("Packing"));
    phone.act(&Action::Back);
    phone.act(&Action::Back);
    assert_eq!(phone.heading(), "Trips");
}

#[test]
fn a_name_that_the_server_refuses_stays_with_the_reason() {
    let mut phone = Phone::with_notes(&[]);
    phone.show(Screen::Menu(Which::Tag(id("soon"))));
    phone.tap("Change its name or color");
    let paper = Paper::NoteName(Name::EditTag(id("soon")));
    assert_eq!(phone.fills(&paper)[0].as_deref(), Some("Soon"));
    // Its color isn't one of those on offer, and stays.
    let rows = view(&mut phone.client).rows;
    let chosen: Vec<_> = rows.iter().filter(|row| row.check == Some(true)).collect();
    assert_eq!(chosen[0].title, "As it is");
    phone.tap("Red");
    phone.typed(&paper, 0, "Later");
    phone.notes(Act::Make);
    let call = phone.left("notes.update_tag").remove(0);
    assert_eq!(call["args"]["color"], "#be123c");
    let error = Failure {
        code: Code::Invalid,
        message: "There is a tag with this name.".into(),
        retry_after_ms: None,
    };
    let op = id(call["op"].as_str().unwrap());
    phone.hear(Server::Failed { op, error });
    let page = phone.sheet(&paper);
    let state = page.fields[0].state.clone().unwrap();
    assert_eq!(state, ("There is a tag with this name.".into(), true));
    assert_eq!((&page.fields[0].fill, page.buttons.len()), (&None, 1));
}

#[test]
fn two_people_who_rename_one_folder_are_asked_before_a_name_goes() {
    let mut phone = Phone::with_notes(&[]);
    let paper = phone.renames();
    phone.typed(&paper, 0, "Walks");
    // The server has heard of the other one first, and this phone hasn't yet.
    phone.notes(Act::Make);
    let call = phone.left("notes.rename_folder").remove(0);
    assert_eq!(call["args"]["revision"], 1);
    phone.refuse("notes.rename_folder", Code::Conflict);
    assert_eq!(phone.name_says(&paper).1, ["Save"]);
    phone.folder_is(11, "trips", "Journeys", None, 2);
    let (words, labels) = phone.name_says(&paper);
    let wanted = "Someone else has renamed this folder to “Journeys” meanwhile.";
    assert_eq!(words.as_deref(), Some(wanted));
    assert_eq!(labels, ["Use mine", "Use theirs"]);
    // The keyboard has no button to press, and what was typed stays.
    let page = phone.sheet(&paper);
    assert!(page.buttons.iter().all(|button| !button.main));
    assert_eq!(page.fields[0].fill, None);
    phone.notes(Act::Make);
    assert_eq!(phone.left("notes.rename_folder").len(), 1);
    phone.button(&paper, "Use mine");
    let call = phone.left("notes.rename_folder").remove(1);
    assert_eq!(call["args"]["revision"], 2);
    assert_eq!(call["args"]["name"], "Walks");
    // Its event comes before its answer, and that is nobody else's name.
    phone.folder_is(12, "trips", "Walks", None, 3);
    assert_eq!(phone.name_says(&paper).0.as_deref(), Some("Saving…"));
    phone.done(&call, json!(3));
    assert_eq!(phone.heading(), "Notes");

    let paper = phone.renames();
    phone.typed(&paper, 0, "Hikes");
    phone.folder_is(13, "trips", "Tours", None, 4);
    phone.button(&paper, "Use theirs");
    assert_eq!(phone.left("notes.rename_folder").len(), 2);
    assert_eq!(phone.heading(), "Notes");
    assert!(titles(&mut phone.client).contains(&"Tours".to_owned()));
}

#[test]
fn a_folder_that_somebody_moved_is_renamed_without_a_question() {
    let mut phone = Phone::with_notes(&[]);
    phone.show(Screen::Menu(Which::Folder(id("alps"))));
    phone.tap("Rename");
    let paper = Paper::NoteName(Name::Rename(id("alps")));
    phone.fills(&paper);
    phone.typed(&paper, 0, "Andes");
    phone.folder_is(11, "alps", "Alps", None, 2);
    assert_eq!(phone.name_says(&paper), (None, vec!["Save".into()]));
    phone.notes(Act::Make);
    let call = phone.left("notes.rename_folder").remove(0);
    assert_eq!(call["args"]["revision"], 2);
}

#[test]
fn whoever_moves_a_folder_hears_that_somebody_moved_it() {
    let mut phone = Phone::with_notes(&[]);
    phone.show(Screen::Menu(Which::Folder(id("alps"))));
    phone.tap("Move");
    let shown = view(&mut phone.client);
    assert_eq!(shown.status, None);
    let (early, _) = shown.rows[1].tap.clone().unwrap();
    phone.folder_is(11, "alps", "Alps", None, 2);
    let shown = view(&mut phone.client);
    assert!(
        shown
            .status
            .is_some_and(|words| words.contains("has moved this folder"))
    );
    let checks: Vec<_> = shown.rows.iter().map(|row| row.check).collect();
    assert_eq!(checks, [Some(true), Some(false)]);
    // A tap that was on its way goes with what the person saw then, and the server refuses.
    phone.act(&early);
    let call = phone.left("notes.move_folder").remove(0);
    assert_eq!(call["args"]["revision"], 1);
    phone.refuse("notes.move_folder", Code::Conflict);
    assert_eq!(phone.heading(), "Move “Alps”");
    phone.tap("Trips");
    // The second of two quick taps.
    phone.tap("Trips");
    let calls = phone.left("notes.move_folder");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1]["args"]["revision"], 2);
    assert_eq!(calls[1]["args"]["parent"], "trips");
    phone.folder_is(12, "alps", "Alps", Some("trips"), 3);
    assert_eq!(view(&mut phone.client).status, None);
    phone.done(&calls[1], json!(3));
    assert_eq!(phone.heading(), "Notes");
}

#[test]
fn two_people_who_change_one_tag_are_asked_only_about_the_same_thing() {
    let mut phone = Phone::with_notes(&[]);
    // One changes the name and the other one the color. Both stay.
    let paper = phone.retags();
    phone.typed(&paper, 0, "Later");
    phone.tag_is(11, "Soon", "#15803d", 2);
    assert_eq!(phone.name_says(&paper), (None, vec!["Save".into()]));
    phone.notes(Act::Make);
    let call = phone.left("notes.update_tag").remove(0);
    assert_eq!(call["args"]["revision"], 2);
    assert_eq!(call["args"]["name"], "Later");
    assert!(call["args"]["color"].is_null());
    phone.done(&call, json!(3));
    phone.tag_is(12, "Later", "#15803d", 3);

    // Both change the color.
    let paper = phone.retags();
    phone.tap("Red");
    phone.tag_is(13, "Later", "#1d4ed8", 4);
    let (words, labels) = phone.name_says(&paper);
    let words = words.unwrap();
    assert!(
        words.contains("“Later”") && words.contains("Blue"),
        "{words}"
    );
    assert_eq!(labels, ["Use mine", "Use theirs"]);
    phone.notes(Act::Make);
    assert_eq!(phone.left("notes.update_tag").len(), 1);
    phone.button(&paper, "Use mine");
    let call = phone.left("notes.update_tag").remove(1);
    assert_eq!(call["args"]["revision"], 4);
    assert_eq!(call["args"]["color"], "#be123c");
    assert!(call["args"]["name"].is_null());
}

#[test]
fn a_folder_and_tags_are_set_on_a_note() {
    let a = note("a", 1, "");
    let mut phone = Phone::with_notes(&[&a]);
    phone.read(&a);
    phone.show(Screen::Details(id("a")));
    phone.tap("Folder");
    let rows = view(&mut phone.client).rows;
    let checks: Vec<_> = rows.iter().map(|row| (row.check, row.depth)).collect();
    assert_eq!(
        checks,
        [(Some(true), 0), (Some(false), 0), (Some(false), 1)]
    );
    phone.tap("Alps");
    let call = phone.left("notes.update").remove(0);
    assert_eq!(call["args"]["folder"], "alps");
    phone.done(&call, json!(2));
    assert_eq!(phone.heading(), "Details");
    let mut moved = note("a", 2, "");
    moved.summary.folder = Some(id("alps"));
    phone.saved(11, &moved);
    phone.notes_say("note", &moved);
    assert_eq!(view(&mut phone.client).rows[0].detail, "Alps");
    phone.tap("Tags");
    phone.tap("Soon");
    let call = phone.left("notes.update").remove(1);
    assert_eq!(call["args"]["tags"], json!(["soon"]));
}

#[test]
fn only_an_empty_folder_can_go_and_only_after_a_question() {
    let mut inside = note("a", 1, "");
    inside.summary.folder = Some(id("alps"));
    let mut phone = Phone::with_notes(&[&inside]);
    phone.show(Screen::List(Which::Folder(id("alps"))));
    phone.show(Screen::Menu(Which::Folder(id("alps"))));
    let rows = view(&mut phone.client).rows;
    assert!(rows.last().is_some_and(|row| row.tap.is_none()));
    // Into nothing that is inside it, and not into itself.
    phone.show(Screen::Into(id("trips")));
    assert_eq!(titles(&mut phone.client), ["Not in another folder"]);
    phone.act(&Action::Back);
    let mut out = note("a", 2, "");
    out.summary.folder = None;
    phone.saved(11, &out);
    phone.show(Screen::Menu(Which::Folder(id("alps"))));
    phone.tap("Delete");
    assert_eq!(phone.heading(), "Delete “Alps”?");
    phone.act(&Action::Continue);
    assert_eq!(phone.left("notes.delete_folder").len(), 1);
    assert_eq!(phone.heading(), "Notes");
}

#[test]
fn whoever_may_only_read_sees_why() {
    let a = note("a", 1, "- [ ] rope");
    let mut phone = Phone::with_notes(&[&a]);
    phone.grant(&ALL[..1]);
    phone.read(&a);
    assert_eq!(phone.labels(), ["Details"]);
    let rows = view(&mut phone.client).rows;
    assert_eq!((rows[1].check, &rows[1].tap), (Some(false), &None));
    phone.show(Screen::Details(id("a")));
    assert_eq!(status(&mut phone.client), "Your roles don’t allow this.");
    assert!(view(&mut phone.client).rows[0].tap.is_none());
    // A tap from before the rights went.
    phone.act(&Action::Back);
    phone.notes(Act::Write(id("a")));
    assert_eq!(phone.heading(), "Title of a");
    assert!(status(&mut phone.client).contains("Your roles don’t allow this."));
}

#[test]
fn lost_access_removes_everything_but_the_persons_own_words() {
    let a = note("a", 1, "their text");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    phone.typed(&paper("a"), 1, "their text\nmy thought");
    phone.hear(Server::Closed {
        stream: "notes".into(),
        error: Failure {
            code: Code::Denied,
            message: "No.".into(),
            retry_after_ms: None,
        },
    });
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.title, "What you wrote");
    let text = shown.shape.text.unwrap();
    assert!(text.ends_with("my thought") && !text.contains("their text"));
    phone.act(&Action::CopyRescued);
    assert_eq!(phone.client.hints(), [Hint::Copy("my thought".into())]);
    phone.act(&Action::Back);
    assert!(phone.client.panes.open(&phone.account).is_empty());
    assert!(phone.client.page(phone.account, &paper("a"), NOW).is_none());
    // Nothing of it is on the phone either.
    let mut phone = phone.restart();
    phone.show(Screen::Home);
    assert!(view(&mut phone.client).rows.is_empty());
}

#[test]
fn a_draft_survives_the_end_of_the_app_and_leaves_with_the_connection() {
    let a = note("a", 1, "one");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let paper = paper("a");
    let socket = phone.socket;
    phone.call(|client, now| {
        let closed = Event::Closed {
            socket,
            refused: None,
        };
        client.handle(closed, now)
    });
    phone.typed(&paper, 1, "one two");
    let state = phone.sheet(&paper).fields[1].state.clone().unwrap();
    assert!(state.0.contains("offline"), "{state:?}");
    // They go to another app, and Android ends this one without a word.
    phone.is_left();

    let mut phone = phone.restart();
    // The same screen, with the same text.
    let shown = view(&mut phone.client);
    assert_eq!(shown.shape.paper, Some((phone.account, paper.clone())));
    assert_eq!(phone.fills(&paper)[1].as_deref(), Some("one two"));
    phone.typed(&paper, 1, "one two three");
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    phone.grant(&ALL);
    phone.library(&[&a]);
    phone.pass(1_500);
    let calls = phone.left("notes.update");
    assert_eq!(calls.last().unwrap()["args"]["body"], "one two three");
}

/// A long note is written down less often while someone types.
#[test]
fn the_newest_words_of_a_long_note_are_there_after_leaving_the_app() {
    let body = ["From the hut along the ridge, and down to the lake."; 500].join("\n\n");
    let a = note("a", 1, &body);
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    let socket = phone.socket;
    phone.call(|client, now| {
        let closed = Event::Closed {
            socket,
            refused: None,
        };
        client.handle(closed, now)
    });
    let paper = paper("a");
    phone.typed(&paper, 1, &format!("{body}First"));
    phone.is_left();
    // They come back, write on, and leave once more.
    phone.call(|client, now| client.shown(true, now));
    let newest = format!("{body}First and last");
    phone.typed(&paper, 1, &newest);
    phone.is_left();
    let mut phone = phone.restart();
    assert_eq!(phone.fills(&paper)[1].as_deref(), Some(&newest[..]));
}

/// The iPhone says it before it stops the app, and waits for the answer.
#[test]
fn a_pause_says_when_a_note_is_written_down() {
    let a = note("a", 1, "one");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    phone.typed(&paper("a"), 1, "one two");
    phone.is_left();
    phone.client.hints();
    phone.call(Client::pause);
    assert!(phone.client.hints().contains(&Hint::Rested));
}

/// What the questions before signing out and before deleting the account begin with.
fn leaving(phone: &mut Phone) -> [String; 2] {
    phone.act(&Action::OpenAccount(phone.account));
    ["Sign out", "Delete account"].map(|words| {
        phone.press(words);
        let text = view(&mut phone.client).shape.text.unwrap();
        phone.press("Cancel");
        text
    })
}

#[test]
fn whoever_leaves_reads_first_that_a_note_is_not_saved() {
    const LOST: &str = "Changes to notes that aren’t saved yet will be lost.";
    let a = note("a", 1, "one");
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    for text in leaving(&mut phone) {
        assert!(!text.contains("lost"), "{text}");
    }
    // Its fields are open below.
    phone.act(&Action::Back);
    phone.typed(&paper("a"), 1, "one two");
    for text in leaving(&mut phone) {
        assert!(text.starts_with(LOST), "{text}");
    }

    // They go back to the library, and the server hasn't answered yet.
    let mut phone = Phone::with_notes(&[&a]);
    phone.begin(&a);
    phone.typed(&paper("a"), 1, "one two");
    phone.act(&Action::Back);
    phone.act(&Action::Back);
    assert_eq!(phone.heading(), "Notes");
    for text in leaving(&mut phone) {
        assert!(text.starts_with(LOST), "{text}");
    }
    let call = phone.left("notes.update").remove(0);
    phone.done(&call, json!(2));
    for text in leaving(&mut phone) {
        assert!(!text.contains("lost"), "{text}");
    }
}

#[test]
fn a_note_that_an_earlier_run_left_unsaved_counts_too() {
    let a = note("a", 1, "one");
    let left = || {
        let mut phone = Phone::with_notes(&[&a]);
        phone.begin(&a);
        phone.typed(&paper("a"), 1, "one two");
        // Nobody opens notes in the next run.
        for _ in 0..3 {
            phone.act(&Action::Back);
        }
        assert_eq!(phone.heading(), "Ridgeline");
        phone.call(Client::pause);
        phone
    };
    // Without a connection the phone says no more than it knows.
    let perhaps = "Whatever you haven’t sent or saved yet will be lost.";
    let mut phone = left().restart();
    for text in leaving(&mut phone) {
        assert!(text.starts_with(perhaps), "{text}");
    }
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    phone.grant(&ALL);
    for text in leaving(&mut phone) {
        let words = "Changes to notes that aren’t saved yet will be lost.";
        assert!(text.starts_with(words), "{text}");
    }

    // Notes have been switched off since. The words wait to be copied, and are nowhere else.
    let mut phone = left().again();
    assert_eq!(phone.heading(), "What you wrote");
    for text in leaving(&mut phone) {
        assert!(text.starts_with(perhaps), "{text}");
    }
}

#[test]
fn notes_are_found_by_their_words() {
    let mut old = note("b", 1, "");
    old.summary.archived = true;
    let mut phone = Phone::with_notes(&[&note("a", 2, ""), &old]);
    phone.show(Screen::Search);
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.fields, [Kind::SearchNotes]);
    phone.call(|client, now| client.search("title", now));
    assert_eq!(phone.client.searched(), "title");
    // Until the server answers, there are titles and first lines.
    assert_eq!(titles(&mut phone.client), ["Title of a", "Title of b"]);
    assert_eq!(status(&mut phone.client), "Searching…");
    phone.pass(PAUSE);
    let page = json!({"hits": [{"id": "b", "title": "Title of b", "snippet": "a title",
        "score": 3, "archived": true, "updatedAt": 5}], "scanned": 300, "next": {"at": 5, "id": "b"}});
    phone.notes_say("search", &page);
    let rows = view(&mut phone.client).rows;
    assert_eq!(rows[0].detail, "Archived · a title");
    assert!(status(&mut phone.client).contains("Older ones haven’t been searched"));
    assert_eq!(rows[1].title, "Search older notes");
    phone.tap("Title of b");
    phone.act(&Action::Back);
    assert_eq!(phone.client.searched(), "title");
    phone.act(&Action::Back);
    phone.show(Screen::Search);
    assert_eq!(phone.client.searched(), "");
}

#[test]
fn links_open_from_the_text_and_from_a_list() {
    let a = note(
        "a",
        1,
        "see https://a.example\n\nhttps://b.example or https://c.example",
    );
    let mut phone = Phone::with_notes(&[&a]);
    phone.read(&a);
    let rows = view(&mut phone.client).rows;
    let (one, spoken) = rows[1].tap.clone().unwrap();
    assert_eq!(spoken, "Open the link");
    phone.client.hints();
    phone.act(&one);
    assert_eq!(
        phone.client.hints(),
        [Hint::Open("https://a.example".into())]
    );
    phone.act(&rows[2].tap.clone().unwrap().0);
    let all = [
        "https://a.example",
        "https://b.example",
        "https://c.example",
    ];
    assert_eq!(titles(&mut phone.client), all);
}

#[test]
fn a_note_that_is_not_here_says_so_and_old_ones_say_how_old() {
    let a = note("a", 1, "one");
    let mut phone = Phone::with_notes(&[&a, &note("b", 2, "")]);
    phone.read(&a);
    let socket = phone.socket;
    phone.ticks += 3 * 60_000;
    phone.call(|client, now| {
        let closed = Event::Closed {
            socket,
            refused: None,
        };
        client.handle(closed, now)
    });
    phone.ticks += 5 * 60_000;
    phone.call(Client::tick);
    assert!(status(&mut phone.client).contains("This is from 5 minutes ago."));
    assert_eq!(phone.lines(), ["one"]);
    // Not before the phone has looked.
    let open = Action::Notes(phone.account, Act::Open(Screen::Note(id("b"))));
    let [first, words] = phone.says(&open);
    assert!(first.contains("Loading…"), "{first}");
    assert!(!first.contains("isn’t on this phone"), "{first}");
    assert!(words.contains("isn’t on this phone"), "{words}");
    assert!(phone.labels().is_empty());
}

impl Phone {
    /// Does what the stores have to do, and says how long their answers hold up the main
    /// thread. The stores themselves have threads of their own.
    fn answers(&mut self) -> Duration {
        let mut spent = Duration::ZERO;
        loop {
            let errands = self.client.errands();
            if errands.is_empty() {
                return spent;
            }
            for errand in errands {
                let stored = match errand {
                    Errand::Run { account, work } => {
                        let (store, hands) = self.stores.get_mut(&account).unwrap();
                        let backs = hands.run(store, work);
                        Some(Stored::Back { account, backs })
                    }
                    Errand::Remember { account, job } => {
                        let (store, _) = self.stores.get_mut(&account).unwrap();
                        job.run(store).map(Stored::Remembered)
                    }
                    _ => panic!("only work for a store: {errand:?}"),
                };
                let Some(stored) = stored else { continue };
                let begun = Instant::now();
                self.client.stored(stored, later(self.ticks));
                spent += begun.elapsed();
            }
        }
    }

    /// How many letters the rows of the note below the fields end with.
    fn read_letters(&mut self) -> usize {
        let (_, screens) = self.client.open().unwrap().stack.unwrap();
        let [.., reading, _] = &screens[..] else {
            panic!("no note below its fields")
        };
        let last = &reading.rows.last().unwrap().detail;
        last.len() - last.trim_end_matches('a').len()
    }
}

/// Prints how long the main thread is busy on the largest library, in microseconds: with each
/// letter, and with each pause after which the text is kept and read again. The app's own field
/// and list come on top. The workflow "Rust typing times" reads that and says what is too much.
#[test]
#[ignore = "a measurement"]
fn how_long_a_key_takes() {
    let words = "Bring **maps**, a rope and the `tent` for two days in the hills. ".repeat(2);
    let long = note("n0", 1, &[words.trim_end(); 500].join("\n\n"));
    let mut all = vec![long.clone()];
    all.extend((1..2_000).map(|at| note(&format!("n{at}"), 1, "")));
    let mut phone = Phone::with_notes(&all.iter().collect::<Vec<_>>());
    phone.show(Screen::List(Which::All));
    phone.begin(&long);
    let (account, paper) = (phone.account, paper("n0"));
    let mut text = long.body.clone();
    let (mut times, mut pauses, mut had) = (vec![], vec![], 0);
    for typed in 0..200 {
        let next = phone.ticks + 100;
        // Timers come between two letters. There are others than that of the notes.
        for _ in 0..4 {
            let Some(at) = phone.client.wake().filter(|at| *at < next) else {
                break;
            };
            phone.ticks = phone.ticks.max(at);
            let now = phone.now();
            let begun = Instant::now();
            phone.client.tick(now);
            let mut spent = begun.elapsed();
            spent += phone.answers();
            let begun = Instant::now();
            assert!(phone.client.open().is_some());
            spent += begun.elapsed();
            // Only if everything that was typed so far was read again just now.
            let read = phone.read_letters();
            if read == typed && read != had {
                pauses.push(spent.as_micros().to_string());
            }
            had = read;
        }
        phone.ticks = next;
        text.push('a');
        let end = text.encode_utf16().count();
        let typing = Typing {
            text: text.clone(),
            chosen: end..end,
            is_composing: false,
        };
        let now = phone.now();
        let begun = Instant::now();
        phone.client.wrote_page((account, &paper, 1), typing, now);
        let page = phone.client.page(account, &paper, now).unwrap();
        assert!(phone.client.open().is_some());
        let spent = begun.elapsed() + phone.answers();
        times.push(spent.as_micros().to_string());
        assert!(page.fields[1].fill.is_none());
    }
    assert!(pauses.len() > 10, "only {} pauses", pauses.len());
    let paragraphs = text.split("\n\n").count();
    let (times, pauses) = (times.join(" "), pauses.join(" "));
    println!("typing: Phones, shared part, a letter | {paragraphs} | {times}");
    println!("typing: Phones, shared part, a pause | {paragraphs} | {pauses}");
}
