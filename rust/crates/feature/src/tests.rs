//! A feature's model against an account whose server is the test.

use std::{cell::RefCell, rc::Rc};

use aulora_api::attachments::{Discard, Finish, GetLimits, Place};
use aulora_storage::DraftSave;
use gpui::TestAppContext;
use serde_json::json;

use super::{
    fixtures::{Played, SERVER, id, refusal},
    *,
};

/// What everyone who waits got, in order.
type Got = Rc<RefCell<Vec<String>>>;

struct Stage {
    server: Entity<Played>,
    access: Access,
    got: Got,
}

/// The model of an object that several tabs show.
struct Board {
    heard: Vec<String>,
    _follows: Option<Subscription>,
}

impl Board {
    fn new(access: &Access, cx: &mut Context<Self>) -> Self {
        let follows = access.follow("board:b1", None, cx, |this, news, _| {
            let heard = match news {
                News::Snapshot { head, .. } => format!("all up to {head}"),
                News::Event { seq, data, .. } => format!("{seq}, {}", data.is_some()),
                News::Ready { .. } => "ready".into(),
                News::Closed { .. } => {
                    this.heard.clear();
                    "gone".into()
                }
                other => panic!("{other:?}"),
            };
            this.heard.push(heard);
        });
        Self {
            heard: vec![],
            _follows: follows,
        }
    }
}

impl Stage {
    fn new(cx: &mut TestAppContext) -> Self {
        let server = cx.update(Played::start);
        cx.run_until_parked();
        Self {
            server,
            access: cx.update(|cx| account(SERVER, cx).unwrap()),
            got: Got::default(),
        }
    }

    /// Keeps the task, and writes down what comes of it.
    fn wait<T: std::fmt::Debug + 'static>(&self, task: Task<T>, cx: &mut TestAppContext) {
        let got = self.got.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                let result = task.await;
                got.borrow_mut().push(format!("{result:?}"));
            })
            .detach();
        });
    }

    fn play(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Played, &mut Context<Played>)) {
        self.server.update(cx, act);
        cx.run_until_parked();
    }

    fn got(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.run_until_parked();
        self.got.take()
    }

    fn sent(&self, command: &str, cx: &mut TestAppContext) -> usize {
        cx.run_until_parked();
        self.server
            .read_with(cx, |server, _| server.left(command).len())
    }

    fn posted(&self, cx: &mut TestAppContext) -> Vec<Option<String>> {
        cx.run_until_parked();
        cx.update(|cx| {
            let posted = self.access.posted(cx).iter();
            posted.map(|one| one.failed.clone()).collect()
        })
    }
}

fn limits() -> Value {
    json!({"maxBytes": 7, "partSize": 4, "maxThumbnail": 1})
}

#[gpui::test]
fn a_question_gets_a_typed_answer_or_the_reason(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let ask = |cx: &mut TestAppContext| {
        let task = cx.update(|cx| stage.access.ask(&GetLimits {}, cx));
        stage.wait(task, cx);
    };
    ask(cx);
    assert!(stage.got(cx).is_empty());
    stage.play(cx, |server, cx| {
        server.answer("attachments.limits", &limits(), cx)
    });
    assert!(stage.got(cx)[0].contains("max_bytes: 7"));
    ask(cx);
    let refused = refusal(Code::Denied, "Not for you.");
    stage.play(cx, |server, cx| {
        server.refuse("attachments.limits", &refused, cx)
    });
    assert!(stage.got(cx)[0].contains("Not for you."));
    // A newer server says something else.
    ask(cx);
    stage.play(cx, |server, cx| {
        server.answer("attachments.limits", &json!("many"), cx)
    });
    assert!(stage.got(cx)[0].contains("Update it"));
}

#[gpui::test]
fn a_change_waits_for_the_connection(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.play(cx, Played::cut);
    assert!(!cx.update(|cx| stage.access.is_online(cx)));
    let finish = Finish { id: id("a1") };
    let task = cx.update(|cx| stage.access.change(&finish, cx));
    stage.wait(task, cx);
    assert_eq!(stage.sent("attachments.finish", cx), 0);
    assert!(
        stage.got(cx).is_empty(),
        "it is pending, and has not failed"
    );
    stage.play(cx, Played::reconnect);
    assert!(cx.update(|cx| stage.access.is_online(cx)));
    assert_eq!(stage.sent("attachments.finish", cx), 1);
    stage.play(cx, |server, cx| {
        server.done("attachments.finish", json!("a1"), cx)
    });
    assert!(stage.got(cx)[0].starts_with("Ok("));
    let task = cx.update(|cx| stage.access.change(&finish, cx));
    stage.wait(task, cx);
    let refused = refusal(Code::Conflict, "Somebody was faster.");
    stage.play(cx, |server, cx| {
        server.failed("attachments.finish", refused, cx)
    });
    assert!(stage.got(cx)[0].contains("Somebody was faster."));
}

#[gpui::test]
fn two_tabs_share_one_model_and_its_stream(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let open = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let access = stage.access.clone();
            stage
                .access
                .share("b1", cx, move |cx| Board::new(&access, cx))
        })
    };
    let (one, other) = (open(cx), open(cx));
    assert_eq!(one, other);
    stage.play(cx, |server, cx| {
        server.snapshot("board:b1", 7, json!({}), cx);
        server.event("board:b1", 8, "card", Some(json!({})), cx);
        // Somebody may not see everything.
        server.event("board:b1", 9, "card", None, cx);
        server.event("board:b2", 1, "card", Some(json!({})), cx);
    });
    let heard = |board: &Entity<Board>, cx: &mut TestAppContext| {
        board.read_with(cx, |board, _| board.heard.clone())
    };
    assert_eq!(
        heard(&one, cx),
        ["all up to 7", "ready", "8, true", "9, false"]
    );
    stage.play(cx, |server, cx| server.close("board:b1", cx));
    assert_eq!(heard(&other, cx), ["gone"]);
    // The model goes with its last tab, and another one begins anew.
    cx.update(|_| drop(one));
    assert_eq!(heard(&open(cx), cx), ["gone"]);
    cx.update(|_| drop(other));
    assert!(heard(&open(cx), cx).is_empty());
}

#[gpui::test]
fn a_posted_command_is_stored_first_and_can_be_tried_again(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    // Only the stream says that access has ended.
    let board = cx.update(|cx| {
        let access = stage.access.clone();
        cx.new(|cx| Board::new(&access, cx))
    });
    let saves = stage
        .access
        .store_draft("board:b1", "card", "a thought", cx);
    stage.play(cx, Played::cut);
    let post = |draft: Option<(String, u64)>, cx: &mut TestAppContext| {
        let discard = Discard { id: id("a1") };
        let task = cx.update(|cx| stage.access.post("board:b1", &discard, draft, cx));
        stage.wait(task, cx);
    };
    post(Some(("card".into(), saves)), cx);
    // This device has it, and nothing left without a connection.
    assert!(stage.got(cx)[0].starts_with("Ok("));
    assert_eq!(stage.posted(cx), [None]);
    assert_eq!(stage.sent("attachments.discard", cx), 0);
    assert_eq!(stage.access.stored_draft("board:b1", "card", cx), "");
    stage.play(cx, Played::reconnect);
    assert_eq!(stage.sent("attachments.discard", cx), 1);
    // The next one of the same stream waits for the answer.
    post(None, cx);
    assert_eq!(stage.sent("attachments.discard", cx), 1);
    let refused = refusal(Code::Invalid, "No such card.");
    stage.play(cx, |server, cx| {
        server.failed("attachments.discard", refused, cx)
    });
    assert_eq!(stage.posted(cx), [Some("No such card.".into()), None]);
    assert_eq!(stage.sent("attachments.discard", cx), 2);
    stage.play(cx, |server, cx| {
        server.done("attachments.discard", Value::Null, cx)
    });
    assert_eq!(stage.posted(cx).len(), 1);
    let failed = cx.update(|cx| stage.access.posted(cx)[0].id.clone());
    cx.update(|cx| stage.access.try_again(failed, cx));
    assert_eq!(stage.posted(cx), [None]);
    assert_eq!(stage.sent("attachments.discard", cx), 3);
    // Nobody may see the board any more, so nothing for it leaves either.
    stage.play(cx, |server, cx| server.close("board:b1", cx));
    assert!(stage.posted(cx).is_empty());
    cx.update(|_| drop(board));
}

#[gpui::test]
fn a_shared_crate_can_bring_its_own_command(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let posting = Posting {
        id: id("own-1"),
        stream: "github:r1".into(),
        name: "github.merge".into(),
        args: json!({"number": 7}),
        draft: None,
        words: None,
        keeps: None,
    };
    let task = cx.update(|cx| stage.access.order(posting, cx));
    stage.wait(task, cx);
    assert_eq!(stage.got(cx), ["Ok(())"]);
    assert_eq!(stage.sent("github.merge", cx), 1);
    let own = cx.update(|cx| stage.access.posted(cx)[0].id.clone());
    assert_eq!(own, id("own-1"));
    stage.play(cx, |server, cx| {
        let sent = server.left("github.merge")[0]["op"].clone();
        assert_eq!(sent, "own-1");
        server.done("github.merge", Value::Null, cx)
    });
    assert!(stage.posted(cx).is_empty());
}

#[gpui::test]
fn nothing_goes_on_without_the_account(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let board = cx.update(|cx| {
        let access = stage.access.clone();
        cx.new(|cx| Board::new(&access, cx))
    });
    let task = cx.update(|cx| stage.access.ask(&GetLimits {}, cx));
    stage.wait(task, cx);
    stage.play(cx, Played::sign_out);
    assert!(stage.got(cx)[0].contains("SignInRequired"));
    cx.update(|cx| {
        assert!(stage.access.workspace(cx).is_none());
        assert!(account(SERVER, cx).is_none());
    });
    let task = cx.update(|cx| stage.access.ask(&GetLimits {}, cx));
    stage.wait(task, cx);
    let discard = Discard { id: id("a1") };
    let task = cx.update(|cx| stage.access.post("board:b1", &discard, None, cx));
    stage.wait(task, cx);
    let got = stage.got(cx);
    assert!(got.len() == 2 && got.iter().all(|got| got.contains(GONE)));
    cx.update(|_| drop(board));
}

/// What belongs to the app and not to one account.
struct Bell {
    heard: usize,
    _hears: Option<Subscription>,
}

#[gpui::test]
fn the_app_itself_hears_of_every_account(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let number = stage.access.number();
    let bell = cx.update(|cx| {
        cx.new(|cx| Bell {
            heard: 0,
            _hears: hear_all(cx, |bell: &mut Bell, told, _| {
                let left = matches!(told, Told::Left { .. });
                bell.heard += usize::from(left);
            }),
        })
    });
    cx.update(|cx| {
        let own = numbered(number, cx).unwrap();
        assert_eq!(own.server(cx).as_deref(), Some(SERVER));
        assert!(numbered(number + 1, cx).is_none());
        let count = decide(cx, |accounts, _| (accounts.all().len(), vec![]));
        assert_eq!(count, Some(1));
        let all = accounts(cx).unwrap().all();
        assert_eq!(all[0].number, number);
        assert_eq!(now(cx).unwrap().unix, stage.access.now(cx).unix);
    });
    stage.play(cx, Played::sign_out);
    assert_eq!(bell.read_with(cx, |bell, _| bell.heard), 1);
    cx.update(|cx| assert!(numbered(number, cx).is_none()));
}

#[gpui::test]
fn whoever_begins_late_finds_the_connection_at_the_account(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let epoch = |cx: &mut TestAppContext| {
        cx.update(|cx| stage.access.workspace(cx).and_then(Account::epoch))
    };
    let first = epoch(cx).expect("it has been there since the start");
    stage.play(cx, Played::cut);
    assert_eq!(epoch(cx), None);
    stage.play(cx, Played::reconnect);
    assert_eq!(epoch(cx), Some(first + 1));
}

/// A file of six bytes, for a server that takes four at a time.
fn upload(stage: &Stage, cx: &mut TestAppContext) -> Entity<Sending> {
    let start = Start {
        place: Place::Board(id("b1")),
        name: "tiles.txt".into(),
        mime: "text/plain".into(),
        size: 6,
        dimensions: None,
        blurhash: None,
        thumbnail_size: None,
    };
    let read = |_: Variant, range: Range<u64>| {
        let range = usize::try_from(range.start).ok()?..usize::try_from(range.end).ok()?;
        Some(Bytes(b"tiles!".get(range)?.to_vec()))
    };
    let sending = cx.update(|cx| stage.access.upload(start, read, cx));
    let started = json!({"id": "a1", "partSize": 4, "parts": 2});
    stage.play(cx, |server, cx| {
        server.done("attachments.start", started, cx)
    });
    sending
}

#[gpui::test]
fn a_file_goes_in_parts_and_can_be_stopped(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let sending = upload(&stage, cx);
    let state = |sending: &Entity<Sending>, cx: &mut TestAppContext| {
        sending.read_with(cx, |sending, _| (sending.state().clone(), sending.bytes()))
    };
    assert_eq!(state(&sending, cx), (UploadState::Going, (0, 6)));
    // Both are read at once, and either can be the first.
    let first = stage.server.update(cx, Played::take_part);
    cx.run_until_parked();
    let done = first.len() as u64;
    assert_eq!(state(&sending, cx), (UploadState::Going, (done, 6)));
    let mut parts = [first, stage.server.update(cx, Played::take_part)];
    parts.sort();
    assert_eq!(parts, [b"s!".to_vec(), b"tile".to_vec()]);
    assert_eq!(stage.sent("attachments.finish", cx), 1);
    stage.play(cx, |server, cx| {
        server.done("attachments.finish", json!("a1"), cx)
    });
    let there = UploadState::There(id("a1"));
    assert_eq!(state(&sending, cx), (there, (6, 6)));
    // The file is somebody's now.
    cx.update(|_| drop(sending));
    assert_eq!(stage.sent("attachments.discard", cx), 0);

    let sending = upload(&stage, cx);
    cx.update(|_| drop(sending));
    assert_eq!(stage.sent("attachments.discard", cx), 1);
}

/// Where the app hears what features have to say.
struct Shade {
    said: Vec<Notice>,
    _hears: [Option<Subscription>; 2],
}

#[gpui::test]
fn a_notice_reaches_the_app_until_someone_signs_out(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let shade = cx.new(|cx| Shade {
        said: vec![],
        _hears: [
            hear_notices(cx, |this: &mut Shade, notice, _| {
                this.said.push(notice.clone());
            }),
            hear_taken_back(cx, |this: &mut Shade, taken, _| {
                let own = |one: &Notice| one.number == taken.number && one.route == taken.route;
                this.said.retain(|one| !own(one));
            }),
        ],
    });
    let route = Route::object("mail", "letter", "l1").unwrap();
    let say = |cx: &mut TestAppContext| {
        let route = route.clone();
        cx.update(|cx| stage.access.notify("Theo", "The tiles are here", route, cx));
        cx.run_until_parked();
        shade.read_with(cx, |shade, _| shade.said.clone())
    };
    let notice = Notice {
        number: stage.access.number(),
        title: "Theo".into(),
        words: "The tiles are here".into(),
        route: route.clone(),
    };
    assert_eq!(say(cx), std::slice::from_ref(&notice));
    // Another place has nothing to do with it.
    for (route, left) in [(Route::home("mail").unwrap(), 1), (route.clone(), 0)] {
        cx.update(|cx| stage.access.take_back(route, cx));
        cx.run_until_parked();
        assert_eq!(shade.read_with(cx, |shade, _| shade.said.len()), left);
    }
    assert_eq!(say(cx), std::slice::from_ref(&notice));
    stage.play(cx, Played::sign_out);
    assert_eq!(say(cx), [notice]);
}

impl Access {
    /// Returns the revision that it has then.
    fn store_draft(&self, stream: &str, slot: &str, text: &str, cx: &mut TestAppContext) -> u64 {
        let (stream, slot, text) = (stream.to_owned(), slot.to_owned(), text.to_owned());
        self.stored(cx, move |store| {
            match store.save_draft(&stream, &slot, 0, &text).unwrap() {
                DraftSave::Saved(revision) => revision,
                DraftSave::Conflict(other) => panic!("{other:?} was there"),
            }
        })
    }

    fn stored_draft(&self, stream: &str, slot: &str, cx: &mut TestAppContext) -> String {
        let (stream, slot) = (stream.to_owned(), slot.to_owned());
        self.stored(cx, move |store| store.draft(&stream, &slot).unwrap().text)
    }

    fn stored<R: Send + 'static>(
        &self,
        cx: &mut TestAppContext,
        work: impl FnOnce(&mut Store) -> R + Send + 'static,
    ) -> R {
        let task = cx.update(|cx| self.store(work, cx));
        let found = Rc::new(RefCell::new(None));
        let place = found.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                let result = task.await;
                *place.borrow_mut() = result;
            })
            .detach();
        });
        cx.run_until_parked();
        found.take().unwrap()
    }
}

#[gpui::test]
fn what_a_model_writes_when_the_app_rests_comes_before_the_end(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let access = stage.access.clone();
    let writes = access.clone();
    let model = cx.new(|cx| {
        access.on_rest(cx, move |_, cx| {
            let write = |store: &mut Store| store.save_draft("user:mira", "late", 0, "Half");
            writes.store(write, cx).detach();
        })
    });
    let read = |cx: &mut TestAppContext| {
        let (access, got) = (stage.access.clone(), stage.got.clone());
        cx.update(|cx| {
            rest(cx, move |cx| {
                let found = |store: &mut Store| store.draft("user:mira", "late").unwrap().text;
                let found = access.store(found, cx);
                cx.spawn(async move |_| {
                    let found = found.await;
                    got.borrow_mut().push(format!("{found:?}"));
                })
                .detach();
            });
        });
    };
    read(cx);
    assert_eq!(stage.got(cx), ["Some(\"Half\")"]);
    // Whoever has gone isn't asked, and the app ends all the same.
    drop(model);
    read(cx);
    assert_eq!(stage.got(cx).len(), 1);
}
