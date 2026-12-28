//! The model with an account whose server is the test. Whole screens are tested in
//! `apps/desktop`.

use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use aulora_account::Bytes;
use aulora_api::{
    Code, Id,
    access::{Permission, Permissions},
    attachments::Variant,
};
use aulora_boards::{BoardSpot, FileInfo, Fresh, Picked, Say};
use aulora_client_board::{Filter, Step};
use aulora_feature::{
    account,
    fixtures::{Played, SERVER, id, refusal, workspace},
};
use gpui::{App, Entity, TestAppContext};
use serde_json::{Value, json};

use crate::model::{Disk, Model, Said, Save, Saving};

/// Files that are only in memory.
#[derive(Clone, Default)]
struct Shelf(Arc<Mutex<Vec<u8>>>);

struct Written(Shelf, Vec<u8>);

impl Disk for Shelf {
    fn pick(&self, _: &Path) -> Result<Picked, String> {
        Err("This file can’t be read.".into())
    }
    fn read(&self, _: &str, _: Variant, _: &Range<u64>) -> Option<Bytes> {
        None
    }
    fn save(&self, _: PathBuf) -> io::Result<Box<dyn Save>> {
        Ok(Box::new(Written(self.clone(), vec![])))
    }
}

impl Save for Written {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.1.extend_from_slice(bytes);
        Ok(())
    }
    fn finish(self: Box<Self>) -> io::Result<()> {
        *self.0.0.lock().unwrap() = self.1;
        Ok(())
    }
}

fn card(name: &str, column: &str) -> Value {
    json!({
        "id": name, "column": column, "title": format!("Card {name}"), "priority": "none",
        "labels": [], "assignees": [], "startAt": null, "dueAt": null, "estimateMinutes": null,
        "hasNotes": false, "checklistDone": 0, "checklistTotal": 0, "links": 0, "files": 0,
        "timer": {"trackedMs": 0, "running": null}, "archived": false, "creator": "mira",
        "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false,
    })
}

fn board(cards: &[Value]) -> Value {
    json!({
        "board": {
            "id": "b1", "name": "Trail", "description": "",
            "columns": [{"id": "todo", "name": "To do"}, {"id": "done", "name": "Done"}],
            "labels": [], "private": false, "members": [], "creator": "mira",
            "archived": false, "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false,
        },
        "cards": cards,
    })
}

struct Stage {
    server: Entity<Played>,
    model: Entity<Model>,
    shelf: Shelf,
    says: Arc<Mutex<Vec<Say>>>,
}

impl Stage {
    /// Mira is online for a while already when someone opens the first board.
    fn new(cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        let rights = Permissions::of(&[Permission::ViewKanban, Permission::EditKanban]);
        let mut here = workspace(&[], &[]);
        here["access"]["me"]["permissions"] = json!(rights);
        server.update(cx, |server, cx| server.snapshot("workspace", 2, here, cx));
        cx.run_until_parked();
        let shelf = Shelf::default();
        let disk: Arc<dyn Disk> = Arc::new(shelf.clone());
        let model = cx.update(|cx| Model::of(&account(SERVER, cx).unwrap(), &disk, cx));
        let says: Arc<Mutex<Vec<Say>>> = Arc::default();
        let heard = says.clone();
        cx.update(|cx| {
            cx.subscribe(&model, move |_, said: &Said, _| {
                heard.lock().unwrap().push(said.0.clone());
            })
            .detach();
        });
        cx.run_until_parked();
        Self {
            server,
            model,
            shelf,
            says,
        }
    }

    fn open(&self, cx: &mut TestAppContext) {
        self.with(cx, |boards, now| boards.open(&id("b1"), now));
        let cards = [card("c1", "todo"), card("c2", "todo")];
        self.server.update(cx, |server, cx| {
            server.snapshot("board:b1", 1, board(&cards), cx);
        });
        cx.run_until_parked();
    }

    fn with(
        &self,
        cx: &mut TestAppContext,
        call: impl FnOnce(&mut aulora_boards::Boards, aulora_boards::Now) -> aulora_boards::Out,
    ) {
        self.model.update(cx, |model, cx| model.with(cx, call));
        cx.run_until_parked();
    }

    fn count(&self, column: &str, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| {
            let boards = self.model.read(cx).boards(cx).unwrap();
            let open = boards.board(&id("b1")).unwrap();
            open.rows(column, &Filter::default()).len()
        })
    }
}

fn sent(server: &Entity<Played>, name: &str, cx: &mut TestAppContext) -> usize {
    cx.update(|cx: &mut App| server.read(cx).left(name).len())
}

#[gpui::test]
fn the_first_view_knows_what_was_said_before_it_was_there(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open(cx);
    let online = cx.update(|cx| stage.model.read(cx).boards(cx).unwrap().is_online());
    assert!(online);
    stage.with(cx, |boards, now| boards.step(&id("c1"), Step::Right, now));
    assert_eq!(sent(&stage.server, "board.move_card", cx), 1);
    assert_eq!((stage.count("todo", cx), stage.count("done", cx)), (1, 1));
    assert!(cx.update(|cx| stage.model.read(cx).busy(cx)));

    stage.server.update(cx, |server, cx| {
        let why = refusal(Code::Conflict, "That column is full.");
        server.failed("board.move_card", why, cx);
    });
    cx.run_until_parked();
    assert_eq!((stage.count("todo", cx), stage.count("done", cx)), (2, 0));
    let told = Say::Tell("That column is full.".into());
    assert!(stage.says.lock().unwrap().contains(&told));
    assert!(!cx.update(|cx| stage.model.read(cx).busy(cx)));
}

#[gpui::test]
fn words_that_have_no_place_any_more_stay_until_someone_let_go(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open(cx);
    let spot = BoardSpot::NewCard("todo".into());
    stage.with(cx, |boards, now| {
        boards.write_board(&id("b1"), &spot, "Paint the hut".into(), now)
    });
    stage
        .server
        .update(cx, |server, cx| server.close("board:b1", cx));
    cx.run_until_parked();
    let words = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let rescued = stage.model.read(cx).rescued().iter();
            rescued.map(|one| one.text.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(words(cx), ["Paint the hut"]);
    assert_eq!(stage.count("todo", cx), 0);
    stage.model.update(cx, |model, cx| model.forget_rescued(cx));
    assert!(words(cx).is_empty());
}

#[gpui::test]
fn whoever_signs_out_leaves_nothing_in_the_model(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open(cx);
    stage.server.update(cx, |server, cx| server.sign_out(cx));
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(stage.model.read(cx).boards(cx).is_none());
        assert_eq!(&*stage.model.read(cx).name(&id("theo"), cx), "…");
    });
}

#[gpui::test]
fn without_a_connection_a_board_says_how_old_it_is(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open(cx);
    stage.server.update(cx, |server, cx| server.cut(cx));
    cx.run_until_parked();
    let fresh = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let boards = stage.model.read(cx).boards(cx).unwrap();
            boards.board(&id("b1")).unwrap().fresh().clone()
        })
    };
    assert!(matches!(fresh(cx), Fresh::Old(_)));
    // A move waits, and leaves once there is a connection again.
    stage.with(cx, |boards, now| boards.step(&id("c1"), Step::Right, now));
    assert_eq!(stage.count("done", cx), 1);
    assert_eq!(sent(&stage.server, "board.move_card", cx), 0);
    stage.server.update(cx, |server, cx| server.reconnect(cx));
    cx.run_until_parked();
    assert_eq!(sent(&stage.server, "board.move_card", cx), 1);
}

#[gpui::test]
fn a_file_is_saved_part_by_part(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let file = FileInfo {
        id: id("f1"),
        name: Some("plan.pdf".into()),
        mime: None,
        size: 4,
        uploader: id("theo"),
        at: 1,
        has_preview: false,
    };
    stage.model.update(cx, |model, cx| {
        model.save(&file, PathBuf::from("plan.pdf"), cx);
    });
    cx.run_until_parked();
    let about = json!([{
        "id": "f1", "uploader": "theo", "size": 4, "name": "plan.pdf", "mime": null,
        "dimensions": null, "blurhash": null, "createdAt": 1,
        "url": "/v2/attachments/content?t=x", "thumbnailUrl": null,
    }]);
    stage.server.update(cx, |server, cx| {
        server.answer("attachments.get", &about, cx);
    });
    cx.run_until_parked();
    // Only a part arrives at first.
    for part in [&b"pl"[..], b"an"] {
        stage
            .server
            .update(cx, |server, cx| server.give_part(part, cx));
        cx.run_until_parked();
    }
    let how = cx.update(|cx| stage.model.read(cx).saving(&id("f1")).cloned());
    assert_eq!(how, Some(Saving::Done));
    assert_eq!(*stage.shelf.0.lock().unwrap(), b"plan");
}

#[test]
fn a_route_needs_an_id_that_can_be_one() {
    let id = Id::new("0198-a_b").unwrap();
    let route = crate::route("card", &id).unwrap();
    assert_eq!(route.to_string(), "board/card/0198-a_b");
    assert_eq!(crate::home().unwrap().to_string(), "board");
}
