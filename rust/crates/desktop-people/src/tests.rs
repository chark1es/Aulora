//! The model of an account's people, with a server that is the test. Whole pages are tested in
//! `apps/desktop`.

use std::{cell::RefCell, rc::Rc, sync::atomic::Ordering::Relaxed, time::Duration};

use aulora_feature::{
    Access, account,
    fixtures::{Played, SERVER, id, person, refusal},
};
use gpui::{App, AppContext as _, Context, Entity, TestAppContext};
use serde_json::{Value, json};

use crate::model::Model;

struct Stage {
    server: Entity<Played>,
    /// Words that were offered for copying.
    rescued: Rc<RefCell<Vec<String>>>,
}

impl Stage {
    fn new(cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        let rescued: Rc<RefCell<Vec<String>>> = Rc::default();
        let words = rescued.clone();
        cx.update(|cx| {
            let rescue = move |_, own, _: &mut App| words.borrow_mut().extend::<Vec<String>>(own);
            aulora_feature::on_rescue(rescue, cx);
        });
        cx.run_until_parked();
        Self { server, rescued }
    }

    fn model(&self, cx: &mut TestAppContext) -> Entity<Model> {
        let access = cx.update(|cx| account(SERVER, cx).unwrap());
        let model = cx.update(|cx| Model::of(&access, cx));
        cx.run_until_parked();
        model
    }

    /// Look-ups gather for a moment, on the clocks of the accounts and of the window.
    fn later(&self, cx: &mut TestAppContext) {
        self.server.update(cx, |server, _| server.pass(200));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
    }

    fn play(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Played, &mut Context<Played>)) {
        self.server.update(cx, act);
        cx.run_until_parked();
    }
}

fn png() -> Vec<u8> {
    let mut bytes = vec![];
    let to = &mut std::io::Cursor::new(&mut bytes);
    let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 8, 7, 255]));
    picture.write_to(to, image::ImageFormat::Png).unwrap();
    bytes
}

fn with_picture(user: &str, file: &str) -> Value {
    let mut person = person(user, user, None);
    person["avatar"] = file.into();
    person
}

fn about(file: &str, mime: &str, size: u64) -> Value {
    json!([{"id": file, "uploader": "theo", "size": size, "name": "me", "mime": mime,
        "dimensions": null, "blurhash": null, "createdAt": 0, "url": format!("/v2/{file}"),
        "thumbnailUrl": null}])
}

fn write(model: &Entity<Model>, text: &str, cx: &mut TestAppContext) {
    model.update(cx, |model, cx| {
        model.change(cx, |people| people.write_note(&id("theo"), text.into()));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_note_that_nobody_saved_is_there_at_the_next_start(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    // The last view has gone, and the model with it.
    drop(model);
    cx.run_until_parked();
    let model = stage.model(cx);
    let note = |model: &Entity<Model>, cx: &mut TestAppContext| {
        model.read_with(cx, |model, _| {
            model.people().unwrap().note(&id("theo")).text
        })
    };
    assert_eq!(note(&model, cx), "Knows the boat house");
    // Undone, nothing of it stays.
    model.update(cx, |model, cx| {
        model.change(cx, |people| people.undo_note(&id("theo")));
    });
    cx.run_until_parked();
    drop(model);
    cx.run_until_parked();
    let model = stage.model(cx);
    assert_eq!(note(&model, cx), "");
}

#[gpui::test]
fn a_note_that_the_disk_did_not_take_is_written_down_once_it_has_room(cx: &mut TestAppContext) {
    const FULL: &str = "This computer can’t save your note right now.";
    let stage = Stage::new(cx);
    let is_full = stage.server.update(cx, |server, _| server.gets_a_disk());
    let access = cx.update(|cx| account(SERVER, cx).unwrap());
    let model = stage.model(cx);
    let is_warned = |cx: &mut TestAppContext| {
        let notice = model.read_with(cx, |model, _| model.notice());
        notice.is_some_and(|notice| notice.starts_with(FULL))
    };
    let pass = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
    };
    is_full.store(true, Relaxed);
    write(&model, "Knows the boat house", cx);
    assert!(is_warned(cx));
    assert!(!is_kept(&access, cx));
    pass(cx);
    assert!(!is_kept(&access, cx));
    // Nobody writes anything more.
    is_full.store(false, Relaxed);
    pass(cx);
    assert!(is_kept(&access, cx) && !is_warned(cx));

    // The same for a note that somebody takes back.
    is_full.store(true, Relaxed);
    model.update(cx, |model, cx| {
        model.change(cx, |people| people.undo_note(&id("theo")));
    });
    cx.run_until_parked();
    assert!(is_warned(cx) && is_kept(&access, cx));
    is_full.store(false, Relaxed);
    pass(cx);
    assert!(!is_kept(&access, cx));
}

#[gpui::test]
fn a_note_that_is_not_kept_yet_outlives_the_last_view(cx: &mut TestAppContext) {
    for quits in [false, true] {
        let stage = Stage::new(cx);
        let is_full = stage.server.update(cx, |server, _| server.gets_a_disk());
        let access = cx.update(|cx| account(SERVER, cx).unwrap());
        let model = stage.model(cx);
        is_full.store(true, Relaxed);
        write(&model, "Knows the boat house", cx);
        let left = model.downgrade();
        drop(model);
        cx.run_until_parked();
        // Whoever signs out now is still asked about it.
        let mark = cx.update(|cx| crate::unsaved_mark(access.number(), cx));
        assert!(mark.is_some());
        assert!(!is_kept(&access, cx));
        let notes = cx.update(|cx| crate::unwritten_notes(access.number(), cx));
        assert_eq!(notes, [(id("theo"), "Knows the boat house".to_owned())]);
        // And so is whoever quits.
        assert!(
            cx.update(|cx| crate::unwritten_mark(access.number(), cx))
                .is_some()
        );

        is_full.store(false, Relaxed);
        if quits {
            // Nobody waits for the next try then.
            cx.update(|cx| aulora_feature::rest(cx, |_| {}));
        } else {
            cx.executor().advance_clock(Duration::from_secs(5));
        }
        cx.run_until_parked();
        assert!(is_kept(&access, cx));
        assert!(
            cx.update(|cx| crate::unwritten_mark(access.number(), cx))
                .is_none()
        );
        assert!(left.upgrade().is_none(), "nothing needs it any more");
    }
}

/// The computer was without a connection for so long that nothing on it may be read at the start.
#[gpui::test]
fn an_older_note_stands_beside_the_one_from_before_it_could_be_read(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let lease = stage.server.update(cx, |server, _| server.gets_a_lease());
    let access = cx.update(|cx| account(SERVER, cx).unwrap());
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    drop(model);
    cx.run_until_parked();

    lease.runs_out();
    let model = stage.model(cx);
    write(&model, "Moves in May", cx);
    // Nothing was given to the store, and the last view can go now.
    let view = model.downgrade();
    drop(model);
    cx.update(|cx| aulora_feature::rest(cx, |_| {}));
    cx.run_until_parked();
    assert!(
        cx.update(|cx| crate::unwritten_mark(access.number(), cx))
            .is_some()
    );
    let model = view.upgrade().expect("its words are nowhere else");
    cx.update(|cx| {
        access
            .store(|store| store.authorize().unwrap(), cx)
            .detach()
    });
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    let text = |model: &Entity<Model>, cx: &mut TestAppContext| {
        model.read_with(cx, |model, _| {
            model.people().unwrap().note(&id("theo")).text
        })
    };
    let both = "Knows the boat house Moves in May";
    assert_eq!(text(&model, cx), both);
    assert_eq!(
        cx.update(|cx| crate::unwritten_mark(access.number(), cx)),
        None
    );
    // So it is in the store too.
    drop(model);
    cx.run_until_parked();
    let model = stage.model(cx);
    assert_eq!(text(&model, cx), both);
}

#[gpui::test]
fn a_note_is_offered_for_copying_when_the_account_goes(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    stage.play(cx, Played::sign_out);
    assert_eq!(*stage.rescued.borrow(), ["Knows the boat house"]);
    assert!(model.read_with(cx, |model, _| model.people().is_none()));
}

/// The store has the words of one note, and only whoever it is about counts.
#[gpui::test]
fn the_same_words_about_somebody_else_are_another_note(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let access = cx.update(|cx| account(SERVER, cx).unwrap());
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    let found = Rc::new(RefCell::new(None));
    let finds = found.clone();
    cx.update(|cx| {
        let look = |store: &mut aulora_storage::Store| {
            let has = |about, text| crate::has_note(store, "user:mira", &id(about), text);
            [
                has("theo", "Knows the boat house"),
                has("kai", "Knows the boat house"),
                has("theo", "Knows the boat"),
                // The name of a field, and the ID of whoever it is about.
                has("theo", "text"),
                has("theo", "theo"),
            ]
        };
        let looks = access.store(look, cx);
        cx.spawn(async move |_| {
            let has = looks.await;
            *finds.borrow_mut() = has;
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(found.take(), Some([true, false, false, false, false]));
}

/// Whether the store has notes that nobody has saved.
fn is_kept(access: &Access, cx: &mut TestAppContext) -> bool {
    let kept = Rc::new(RefCell::new(None));
    let found = kept.clone();
    cx.update(|cx| {
        let looks = access.store(|store| crate::has_unsaved(store, "user:mira").unwrap(), cx);
        cx.spawn(async move |_| {
            let has = looks.await;
            *found.borrow_mut() = has;
        })
        .detach();
    });
    cx.run_until_parked();
    kept.take().expect("the store answers")
}

#[gpui::test]
fn a_note_waits_for_whoever_has_to_sign_in_again(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let access = cx.update(|cx| account(SERVER, cx).unwrap());
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    stage.play(cx, Played::lapse);
    assert!(model.read_with(cx, |model, _| model.people().is_none()));
    assert!(stage.rescued.borrow().is_empty(), "nobody may read it now");
    assert!(is_kept(&access, cx));
}

#[gpui::test]
fn nothing_stays_of_a_note_once_its_writer_is_out_of_the_workspace(cx: &mut TestAppContext) {
    let outside = json!({"member": false, "directs": [], "more": false, "preferences": []});
    let stage = Stage::new(cx);
    let access = cx.update(|cx| account(SERVER, cx).unwrap());
    let model = stage.model(cx);
    write(&model, "Knows the boat house", cx);
    assert!(is_kept(&access, cx));
    // It can happen while the app is closed. Then the server says so before the store answers.
    drop(model);
    cx.run_until_parked();
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 2, outside, cx);
    });
    assert!(is_kept(&access, cx), "nobody has looked yet");
    let _model = stage.model(cx);
    assert_eq!(*stage.rescued.borrow(), ["Knows the boat house"]);
    assert!(!is_kept(&access, cx));
}

#[gpui::test]
fn an_uploaded_picture_takes_the_place_of_the_generated_one(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    let view = cx.new(|_| ());
    let users = ["theo", "ana", "sam"].map(id).to_vec();
    model.update(cx, |model, cx| model.look(view.entity_id(), users, cx));
    cx.run_until_parked();
    stage.later(cx);
    let people = json!([
        with_picture("theo", "f1"),
        with_picture("ana", "f2"),
        person("sam", "sam", None)
    ]);
    stage.play(cx, |server, cx| server.answer("people.by_id", &people, cx));
    // Two have one. The last question is answered first.
    let has = |cx: &mut TestAppContext| model.read_with(cx, |model, _| model.faces.here());
    stage.play(cx, |server, cx| {
        server.answer("attachments.get", &about("f1", "image/png", 90), cx);
    });
    // Nothing is loaded that isn't a picture.
    stage.play(cx, |server, cx| {
        server.answer("attachments.get", &about("f2", "text/html", 90), cx);
        assert_eq!(server.fetches.len(), 1);
    });
    assert_eq!(has(cx), 0);
    // The server has no place for it just now, twice.
    for pause in [2, 4] {
        stage.play(cx, |server, cx| {
            server.refuse_part(cx);
            assert!(server.fetches.is_empty(), "not at once");
        });
        cx.executor().advance_clock(Duration::from_secs(pause));
        cx.run_until_parked();
        stage.play(cx, |server, cx| {
            server.answer("attachments.get", &about("f1", "image/png", 90), cx);
        });
        assert_eq!(has(cx), 0);
    }
    stage.play(cx, |server, cx| server.give_part(&png(), cx));
    assert_eq!(has(cx), 1);
    // Neither is asked for again.
    model.update(cx, |model, cx| {
        model.look(view.entity_id(), vec![id("theo"), id("ana")], cx);
    });
    cx.run_until_parked();
    stage.play(cx, |server, _| {
        assert!(!server.is_asked("attachments.get") && server.fetches.is_empty());
    });
    stage.play(cx, Played::sign_out);
    assert_eq!(has(cx), 0);
}

#[gpui::test]
fn whoever_comes_back_into_the_workspace_sees_faces_again(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    let view = cx.new(|_| ());
    let theo = json!([person("theo", "Theo Park", None)]);
    let knows = |cx: &mut TestAppContext| {
        model.read_with(cx, |model, _| {
            model.people().unwrap().person(&id("theo")).is_some()
        })
    };
    model.update(cx, |model, cx| {
        model.look(view.entity_id(), vec![id("theo")], cx);
    });
    stage.later(cx);
    stage.play(cx, |server, cx| server.answer("people.by_id", &theo, cx));
    assert!(knows(cx));
    // Out of the workspace, and nothing about anybody stays.
    let user =
        |member: bool| json!({"member": member, "directs": [], "more": false, "preferences": []});
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 2, user(false), cx);
    });
    assert!(!knows(cx));
    // Back in. The view is the same and says nothing.
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 3, user(true), cx);
    });
    stage.later(cx);
    stage.play(cx, |server, cx| server.answer("people.by_id", &theo, cx));
    assert!(knows(cx));
}

#[gpui::test]
fn messages_of_a_channel_wake_nobody_here(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    let heard = Rc::new(RefCell::new(0));
    let count = heard.clone();
    cx.update(|cx| cx.observe(&model, move |_, _| *count.borrow_mut() += 1))
        .detach();
    stage.play(cx, |server, cx| {
        server.snapshot("chat:general", 1, json!({}), cx);
        server.event("chat:general", 2, "message", Some(json!({})), cx);
    });
    assert_eq!(*heard.borrow(), 0);
}

#[gpui::test]
fn why_something_failed_stays_until_somebody_does_something_else(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let model = stage.model(cx);
    let mut who = aulora_people::Choosing::default();
    who.toggle(id("theo"));
    model.update(cx, |model, cx| {
        model.drive(cx, |people, accounts, now| {
            people.talk_to(accounts, &who, now)
        });
    });
    cx.run_until_parked();
    let error = refusal(aulora_api::Code::Denied, "Not in a timeout.");
    stage.play(cx, |server, cx| {
        server.failed("access.open_direct", error, cx);
    });
    let notice = |cx: &mut TestAppContext| model.read_with(cx, |model, _| model.notice());
    assert_eq!(notice(cx).as_deref(), Some("Not in a timeout."));
    write(&model, "Another try", cx);
    assert_eq!(notice(cx), None);
}
