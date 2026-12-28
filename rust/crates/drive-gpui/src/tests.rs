//! The model behind the screens, with an account whose server is the test.

use aulora_api::files::Shelf;
use aulora_drive::{Change, Fresh, Say};
use aulora_feature::{
    Access, account,
    fixtures::{Played, SERVER, id},
};
use gpui::{Context, Entity, TestAppContext};
use serde_json::{Value, json};

use crate::model::{Files, Heard, files};

struct Stage {
    server: Entity<Played>,
    access: Access,
    files: Entity<Files>,
}

fn file(name: &str) -> Value {
    json!({
        "id": name, "name": format!("{name}.txt"), "format": "text",
        "place": {"kind": "private"}, "owner": "mira", "people": [],
        "revision": 1, "size": 3, "savedBy": "mira", "savedAt": 100, "createdAt": 1,
        "canEdit": true, "canManage": true, "conflicts": 0, "lost": false, "deletedAt": null,
    })
}

impl Stage {
    fn new(cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        cx.run_until_parked();
        let access = cx.update(|cx| account(SERVER, cx).unwrap());
        let files = cx.update(|cx| files(&access, cx));
        cx.run_until_parked();
        Self {
            server,
            access,
            files,
        }
    }

    fn play(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Played, &mut Context<Played>)) {
        self.server.update(cx, act);
        cx.run_until_parked();
    }

    fn open_mine(&self, cx: &mut TestAppContext) {
        self.files.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.open_list(&Shelf::Mine, now));
        });
        cx.run_until_parked();
    }

    fn names(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.files.read_with(cx, |files, cx| {
            let list = files.drive(cx).and_then(|drive| drive.list(&Shelf::Mine));
            let files = list.map(|list| list.files()).unwrap_or_default();
            files.iter().map(|file| file.id.to_string()).collect()
        })
    }
}

#[gpui::test]
fn files_opened_after_the_connection_know_that_it_is_there(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let online = |cx: &mut TestAppContext| {
        stage.files.read_with(cx, |files, cx| {
            files.drive(cx).is_some_and(|drive| drive.is_online())
        })
    };
    assert!(online(cx));
    stage.play(cx, Played::cut);
    assert!(!online(cx));
    stage.play(cx, Played::reconnect);
    assert!(online(cx));
}

#[gpui::test]
fn all_tabs_share_the_files_of_an_account(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let again = cx.update(|cx| files(&stage.access, cx));
    assert_eq!(again.entity_id(), stage.files.entity_id());
    stage.open_mine(cx);
    let page = json!({"files": [file("a")], "next": null});
    stage.play(cx, |server, cx| {
        server.snapshot("files:user:mira", 1, page, cx);
    });
    assert_eq!(stage.names(cx), ["a"]);
    // Offline it stays, and says how old it is.
    stage.play(cx, Played::cut);
    stage.files.read_with(cx, |files, cx| {
        let list = files.drive(cx).unwrap().list(&Shelf::Mine).unwrap();
        assert!(matches!(list.fresh(), Fresh::Old(_)));
    });
    // Nothing of it is left once nobody is signed in.
    stage.play(cx, Played::sign_out);
    assert!(stage.names(cx).is_empty());
}

#[gpui::test]
fn a_refusal_reaches_the_view(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open_mine(cx);
    let page = json!({"files": [file("a")], "next": null});
    stage.play(cx, |server, cx| {
        server.snapshot("files:user:mira", 1, page, cx);
    });
    let heard = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let writes = heard.clone();
    let _hears = cx.update(|cx| {
        cx.subscribe(&stage.files, move |_, heard: &Heard, _| {
            writes.borrow_mut().push(heard.0.clone());
        })
    });
    let act = stage.files.update(cx, |files, cx| {
        files.with(cx, |drive, now| drive.change(&id("a"), Change::Delete, now))
    });
    cx.run_until_parked();
    let why = aulora_feature::fixtures::refusal(aulora_api::Code::Denied, "Not yours.");
    stage.play(cx, |server, cx| server.failed("files.delete", why, cx));
    let said = Say::Acted {
        act: act.unwrap(),
        result: Err("Not yours.".into()),
    };
    assert!(heard.borrow().contains(&said));
    assert_eq!(stage.names(cx), ["a"]);
}
