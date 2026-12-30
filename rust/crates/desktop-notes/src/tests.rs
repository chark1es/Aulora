//! The model of an account's notes, with a server that is the test. The whole pages are
//! tested in `apps/desktop`.

use std::{cell::RefCell, rc::Rc, sync::atomic::Ordering::Relaxed};

use aulora_api::{
    access::{Permission, Permissions},
    notes::{Note, NoteSummary},
};
use aulora_feature::{
    Access, account,
    fixtures::{Played, SERVER, id, workspace},
};
use aulora_notebook::{Notebook, State};
use gpui::{App, Context, Entity, TestAppContext};
use serde_json::json;

use crate::{
    attend,
    list::rows,
    model::{Model, Rescue},
};
use aulora_client_notes::{Order, Which};

struct Stage {
    server: Entity<Played>,
    access: Access,
    model: Entity<Model>,
    /// Words that were offered for copying.
    rescued: Rc<RefCell<Vec<String>>>,
}

fn summary(name: &str, revision: i64) -> NoteSummary {
    NoteSummary {
        id: id(name),
        folder: None,
        title: format!("Title of {name}"),
        preview: format!("First line of {name}"),
        tags: vec![id("soon")],
        creator: id("theo"),
        last_editor: id("theo"),
        created_at: 0,
        updated_at: revision,
        revision,
        archived: false,
        damaged: false,
    }
}

impl Stage {
    /// Mira may do everything with these notes, and has written nothing yet.
    fn new(notes: &[NoteSummary], cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        let rescued: Rc<RefCell<Vec<String>>> = Rc::default();
        let words = rescued.clone();
        cx.update(|cx| {
            let rescue = move |own: Vec<String>, _: &mut App| words.borrow_mut().extend(own);
            cx.set_global(Rescue(Rc::new(rescue)));
        });
        let access = cx.update(|cx| account(SERVER, cx).unwrap());
        let mut place = workspace(&[], &[]);
        place["workspace"]["addons"] = json!(["notes"]);
        place["access"]["me"]["permissions"] = json!(Permissions::of(&[
            Permission::ViewNotes,
            Permission::CreateNotes,
            Permission::EditNotes,
            Permission::DeleteNotes,
        ]));
        cx.update(|cx| {
            server.update(cx, |server, cx| {
                server.snapshot("workspace", 2, place, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|cx| attend(SERVER, cx));
        cx.run_until_parked();
        let model = cx.update(|cx| Model::known(&access, cx).unwrap());
        // Nothing is unsaved, so nothing was asked for.
        cx.update(|cx| {
            let server = server.read(cx);
            let mut frames = server.frames.iter();
            assert!(!frames.any(|frame| frame["stream"] == "notes"));
            assert!(!server.is_asked("notes.note"));
        });
        cx.update(|cx| model.update(cx, |model, cx| model.with(cx, Notebook::open_library)));
        cx.run_until_parked();
        let this = Self {
            server,
            access,
            model,
            rescued,
        };
        let soon = json!([{"id": "soon", "name": "Soon", "color": "#3366cc"}]);
        let library = json!({"folders": [], "tags": soon, "notes": notes, "next": null});
        this.play(cx, |server, cx| server.snapshot("notes", 10, library, cx));
        this
    }

    fn play(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Played, &mut Context<Played>)) {
        cx.update(|cx| self.server.update(cx, act));
        cx.run_until_parked();
    }

    fn model(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Model, &mut Context<Model>)) {
        cx.update(|cx| self.model.update(cx, act));
        cx.run_until_parked();
    }

    /// Mira has a note open, and wrote this in it.
    fn writes(&self, note: &str, before: &str, after: &str, cx: &mut TestAppContext) {
        let own = id(note);
        self.model(cx, |model, cx| {
            model.with(cx, |book, now| book.open(&own, now))
        });
        let found = Note {
            summary: summary(note, 1),
            body: before.into(),
        };
        self.play(cx, |server, cx| {
            server.answer("notes.note", &json!(found), cx);
        });
        self.model(cx, |model, cx| {
            model.with(cx, |book, now| book.typed_body(&own, after.into(), now));
        });
    }

    fn unsaved(&self, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| {
            self.model
                .read(cx)
                .book()
                .map_or(0, |book| book.unsaved().count())
        })
    }
}

#[gpui::test]
fn what_is_written_is_saved_after_its_tab_is_gone(cx: &mut TestAppContext) {
    let stage = Stage::new(&[summary("a", 1)], cx);
    stage.writes("a", "maps", "maps and rope", cx);
    assert_eq!(stage.unsaved(cx), 1);
    let own = id("a");
    stage.model(cx, |model, cx| {
        model.with(cx, |book, now| book.close(&own, now))
    });
    stage.play(cx, |server, cx| {
        let left = server.left("notes.update");
        assert_eq!(left[0]["args"]["body"], "maps and rope");
        server.done("notes.update", json!(2), cx);
    });
    assert_eq!(stage.unsaved(cx), 0);
}

#[gpui::test]
fn whoever_quits_hears_of_a_closed_note_that_the_disk_did_not_take(cx: &mut TestAppContext) {
    let stage = Stage::new(&[summary("a", 1)], cx);
    let is_full = stage.server.update(cx, |server, _| server.gets_a_disk());
    is_full.store(true, Relaxed);
    stage.writes("a", "maps", "maps and rope", cx);
    // As the app does it before it ends.
    let asks = |cx: &mut TestAppContext| {
        cx.update(|cx| aulora_feature::rest(cx, |_| {}));
        cx.run_until_parked();
        cx.update(|cx| {
            let book = stage.model.read(cx).book();
            book.is_some_and(|book| book.unwritten_mark().is_some())
        })
    };
    assert!(asks(cx));
    let own = id("a");
    stage.model(cx, |model, cx| {
        model.with(cx, |book, now| book.close(&own, now))
    });
    assert!(asks(cx), "its tab is gone, and it isn't");
    is_full.store(false, Relaxed);
    assert!(!asks(cx), "it is there again after the start");
    assert_eq!(stage.unsaved(cx), 1);
}

#[gpui::test]
fn an_account_that_goes_leaves_only_its_owners_words(cx: &mut TestAppContext) {
    let stage = Stage::new(&[summary("a", 1)], cx);
    stage.writes("a", "maps", "maps\nmy own line", cx);
    stage.play(cx, Played::sign_out);
    assert_eq!(*stage.rescued.borrow(), ["my own line"]);
    cx.update(|cx| {
        assert!(stage.model.read(cx).book().is_none());
        assert!(Model::known(&stage.access, cx).is_none());
    });
}

#[gpui::test]
fn access_that_ends_empties_the_list_at_once(cx: &mut TestAppContext) {
    let stage = Stage::new(&[summary("a", 1)], cx);
    stage.writes("a", "maps", "maps\nmy own line", cx);
    stage.play(cx, |server, cx| server.close("notes", cx));
    assert_eq!(*stage.rescued.borrow(), ["my own line"]);
    cx.update(|cx| {
        let book = stage.model.read(cx).book().unwrap();
        assert_eq!(book.state(), State::Hidden);
        assert!(rows(book, &Which::All).is_empty());
    });
}

#[gpui::test]
fn a_row_says_everything_that_it_shows(cx: &mut TestAppContext) {
    let stage = Stage::new(&[summary("a", 1), summary("b", 2)], cx);
    stage.writes("a", "maps", "rope", cx);
    cx.update(|cx| {
        let rows = rows(stage.model.read(cx).book().unwrap(), &Which::All);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].id, id("a"));
        assert_eq!(
            rows[1].spoken(),
            "Title of a, Not saved, tags: Soon. First line of a"
        );
    });
}

#[gpui::test]
fn every_list_goes_by_what_someone_chose(cx: &mut TestAppContext) {
    let mut maps = summary("a", 1);
    (maps.title, maps.created_at) = ("maps".into(), 5);
    let mut rope = summary("b", 2);
    (rope.title, rope.created_at) = ("Rope".into(), 3);
    let stage = Stage::new(&[maps, rope], cx);
    for (order, first) in [
        (Order::Created, "a"),
        (Order::Updated, "b"),
        (Order::Title, "a"),
    ] {
        stage.model(cx, |model, cx| {
            model.with(cx, |book, now| book.sort_by(order, now))
        });
        cx.update(|cx| {
            let rows = rows(stage.model.read(cx).book().unwrap(), &Which::All);
            assert_eq!(rows[0].id, id(first), "{order:?}");
            // The time says what it is if it isn't that of the last change.
            let says_created = rows[0].spoken().contains(", Created ");
            assert_eq!(says_created, order == Order::Created);
        });
    }
}
