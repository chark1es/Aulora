//! The model behind the screens, with an account whose server is the test.

use std::{fs, path::PathBuf, time::Duration};

use aulora_api::{
    attachments::PART,
    files::{FilePlace, Format, Shelf},
};
use aulora_drive::{Change, Fresh, Say, Take};
use aulora_feature::{
    Access, account,
    fixtures::{self, Played, SERVER, id},
};
use gpui::{Context, Entity, TestAppContext};
use serde_json::{Value, json};

use aulora_ui_gpui::features::Feature as _;

use crate::{
    DriveFeature,
    adding::Adding,
    model::{Came, Files, Heard, files},
};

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
fn the_files_of_a_channel_go_once_it_is_certain_that_it_is_gone(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let trail = Shelf::Channel(id("trail"));
    let there = |cx: &mut TestAppContext| {
        stage.files.read_with(cx, |files, cx| {
            let list = files.drive(cx).and_then(|drive| drive.list(&trail));
            list.map_or(0, |list| list.files().len())
        })
    };
    let channels = |names: &[&str]| {
        let all = names.iter().map(|name| fixtures::channel(name, "text", 0));
        all.collect::<Vec<_>>()
    };
    let workspace = |all: &[Value], more: bool| {
        let mut workspace = fixtures::workspace(&[], all);
        workspace["access"] = fixtures::access(all, more);
        workspace
    };
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 1, fixtures::user(true, &[], false), cx);
        server.snapshot("workspace", 1, workspace(&channels(&["trail"]), false), cx);
    });
    stage.files.update(cx, |files, cx| {
        files.call(cx, |drive, now| drive.open_list(&trail, now));
    });
    cx.run_until_parked();
    let page = json!({"files": [file("a")], "next": null});
    stage.play(cx, |server, cx| {
        server.snapshot("files:channel:trail", 1, page, cx);
    });
    assert_eq!(there(cx), 1);
    // A long list comes in pages, and the channel can be on the next one.
    stage.play(cx, |server, cx| {
        server.snapshot("workspace", 2, workspace(&channels(&["lake"]), true), cx);
    });
    assert_eq!(there(cx), 1);
    // It was the last one that this person had.
    stage.play(cx, |server, cx| {
        server.snapshot("workspace", 3, workspace(&[], false), cx);
    });
    assert_eq!(there(cx), 0);
}

#[gpui::test]
fn nothing_stays_of_whoever_is_not_in_the_workspace_any_more(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.open_mine(cx);
    let page = json!({"files": [file("a")], "next": null});
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 1, fixtures::user(true, &[], false), cx);
        server.snapshot("files:user:mira", 1, page, cx);
    });
    assert_eq!(stage.names(cx), ["a"]);
    // No stream ends: after a pause without a connection only this says so.
    stage.play(cx, |server, cx| {
        server.snapshot("user:mira", 2, fixtures::user(false, &[], false), cx);
    });
    assert!(stage.names(cx).is_empty());
}

#[gpui::test]
fn jump_has_the_recent_files_only_while_somebody_uses_it(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let offers = |cx: &mut TestAppContext| {
        let all = cx.update(|cx| DriveFeature.destinations(SERVER, cx));
        cx.run_until_parked();
        let names = all.into_iter().map(|(name, _)| name.to_string());
        names.collect::<Vec<_>>()
    };
    assert_eq!(offers(cx), ["Search files"]);
    let page = json!({"files": [file("a")], "next": null});
    stage.play(cx, |server, cx| server.answer("files.list", &page, cx));
    assert_eq!(offers(cx), ["Search files", "a.txt"]);
    let is_open = |cx: &mut TestAppContext| {
        stage.files.read_with(cx, |files, cx| {
            let drive = files.drive(cx).unwrap();
            drive.list(&Shelf::Recent).is_some()
        })
    };
    assert!(is_open(cx));
    // While it is open, the server is asked for it once a minute.
    cx.executor().advance_clock(Duration::from_secs(121));
    cx.run_until_parked();
    assert!(!is_open(cx));
}

/// Council 9, 506 of seat 4. People are told to rename it, so nothing may take it for a part that went
/// wrong: that would be deleted.
#[test]
fn a_download_that_only_lacks_its_name_is_no_failed_part() {
    use std::io::{Error, ErrorKind};
    let why = "All of it is there as “plan.pdf.1f.aulora-part”.";
    let unnamed = Error::new(ErrorKind::Unsupported, why);
    assert_eq!(Came::of(Err(unnamed)), Came::Unnamed(why.into()));
    for kind in [ErrorKind::StorageFull, ErrorKind::Unsupported] {
        assert!(matches!(Came::of(Err(kind.into())), Came::Part(Err(_))));
    }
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
    // Whoever ends the app now is asked first, and only until there is an answer.
    let busy = |cx: &mut TestAppContext| cx.update(|cx| DriveFeature.busy(SERVER, cx));
    assert!(busy(cx).is_some());
    let why = aulora_feature::fixtures::refusal(aulora_api::Code::Denied, "Not yours.");
    stage.play(cx, |server, cx| server.failed("files.delete", why, cx));
    let said = Say::Acted {
        act: act.unwrap(),
        result: Err("Not yours.".into()),
    };
    assert!(heard.borrow().contains(&said));
    assert_eq!(stage.names(cx), ["a"]);
    assert!(busy(cx).is_none());
}

/// A folder of its own on this computer, which goes with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("aulora-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PLACE: &[u8] = b"the boat house";

/// A picture of one white point, whose camera wrote something into it.
fn photo() -> Vec<u8> {
    let mut all = b"\x89PNG\r\n\x1a\n".to_vec();
    let notes = [b"MM\0*".as_slice(), PLACE].concat();
    for (name, body) in [
        (b"IHDR", b"\0\0\0\x01\0\0\0\x01\x08\0\0\0\0".to_vec()),
        (b"eXIf", notes),
        (
            b"IDAT",
            b"\x78\x01\x01\x02\0\xfd\xff\0\xff\x01\x01\x01\0".to_vec(),
        ),
        (b"IEND", vec![]),
    ] {
        all.extend((body.len() as u32).to_be_bytes());
        all.extend(name);
        all.extend(body);
        // Nobody who takes notes out looks at the checksum.
        all.extend([0; 4]);
    }
    all
}

impl Stage {
    async fn add(
        &self,
        paths: Vec<PathBuf>,
        place: FilePlace,
        cx: &mut TestAppContext,
    ) -> Option<Adding> {
        let files = self.files.clone();
        let adds = files.update(cx, |files, cx| files.add(paths, place, vec![], cx));
        cx.run_until_parked();
        adds.await
    }

    fn answer(&self, mut adding: Adding, take: Take, cx: &mut TestAppContext) -> Option<Adding> {
        adding.answer(take);
        let files = self.files.clone();
        let left = files.update(cx, |files, cx| files.send(adding, cx));
        cx.run_until_parked();
        left
    }

    /// What is on its way, with its size.
    fn uploads(&self, cx: &mut TestAppContext) -> Vec<(String, u64)> {
        self.files.read_with(cx, |files, cx| {
            let all = files.drive(cx).unwrap().uploads();
            all.into_iter().map(|one| (one.name, one.size)).collect()
        })
    }

    /// The server takes the next file and gets its only part.
    fn sent(&self, cx: &mut TestAppContext) -> Vec<u8> {
        let started = json!({"id": "up", "partSize": PART, "parts": 1});
        self.play(cx, |server, cx| {
            server.done("attachments.start", started, cx)
        });
        self.server.update(cx, Played::take_part)
    }
}

fn channel() -> FilePlace {
    FilePlace::Channel(id("general"))
}

#[gpui::test]
async fn nothing_leaves_before_someone_says_whether_others_may_see_the_place(
    cx: &mut TestAppContext,
) {
    let (stage, folder) = (Stage::new(cx), Folder::new("asks"));
    let paths = vec![
        folder.file("lake.png", &photo()),
        folder.file("words.txt", b"tiles"),
    ];
    let asks = stage.add(paths, channel(), cx).await.unwrap();
    assert!(stage.uploads(cx).is_empty());
    stage.server.read_with(cx, |server, _| {
        assert!(server.left("attachments.start").is_empty());
    });
    assert!(stage.answer(asks, Take::Clean, cx).is_none());
    let uploads = stage.uploads(cx);
    let names: Vec<&str> = uploads.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["lake.png", "words.txt"]);
    assert!(uploads[0].1 < photo().len() as u64);
    assert_eq!(uploads[1].1, 5);
    // On this computer it still says so.
    assert_eq!(fs::read(folder.0.join("lake.png")).unwrap(), photo());
}

/// What the server gets of the picture after this answer, and whether it says the place.
async fn sends(take: Take, cx: &mut TestAppContext) -> (Vec<u8>, bool) {
    let (stage, folder) = (Stage::new(cx), Folder::new(&format!("{take:?}")));
    let paths = vec![folder.file("lake.png", &photo())];
    let asks = stage.add(paths, channel(), cx).await.unwrap();
    assert!(stage.answer(asks, take, cx).is_none());
    let sent = stage.sent(cx);
    let says = sent.windows(PLACE.len()).any(|part| part == PLACE);
    (sent, says)
}

#[gpui::test]
async fn a_cleaned_picture_leaves_without_its_place(cx: &mut TestAppContext) {
    let (sent, says) = sends(Take::Clean, cx).await;
    assert!(!says && sent.starts_with(b"\x89PNG") && sent.len() < photo().len());
}

#[gpui::test]
async fn a_picture_leaves_as_it_is_if_someone_wants_that(cx: &mut TestAppContext) {
    let (sent, says) = sends(Take::AsItIs, cx).await;
    assert!(says && sent == photo());
}

#[gpui::test]
async fn ones_own_files_are_added_without_a_question(cx: &mut TestAppContext) {
    let (stage, folder) = (Stage::new(cx), Folder::new("own"));
    let paths = vec![folder.file("lake.png", &photo())];
    assert!(stage.add(paths, FilePlace::Private, cx).await.is_none());
    assert_eq!(stage.sent(cx), photo());
}

#[gpui::test]
async fn a_picture_that_cannot_be_cleaned_can_stay_out(cx: &mut TestAppContext) {
    let (stage, folder) = (Stage::new(cx), Folder::new("damaged"));
    let paths = vec![
        folder.file("cut.png", &photo()[..40]),
        folder.file("words.txt", b"tiles"),
    ];
    let asks = stage.add(paths, channel(), cx).await.unwrap();
    assert!(stage.uploads(cx).is_empty());
    assert!(stage.answer(asks, Take::Leave, cx).is_none());
    assert_eq!(stage.uploads(cx), [("words.txt".to_owned(), 5)]);
}

#[gpui::test]
fn what_the_server_does_not_have_has_a_mark_also_without_a_tab(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    let number = stage.access.number();
    let mark = |cx: &mut TestAppContext| cx.update(|cx| crate::unsaved_mark(number, cx));
    assert_eq!(mark(cx), None);
    stage.play(cx, Played::cut);
    let add = |name: &str, cx: &mut TestAppContext| {
        let place = FilePlace::Private;
        stage.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| {
                drive.new_file(name, Format::Text, &place, &[], now)
            })
        });
    };
    add("one.txt", cx);
    let first = mark(cx);
    assert!(first.is_some());
    add("two.txt", cx);
    assert!(mark(cx).is_some() && mark(cx) != first);
    // Nobody is there with this number, and asking makes nobody.
    assert_eq!(cx.update(|cx| crate::unsaved_mark(number + 1, cx)), None);
    assert!(
        cx.update(|cx| crate::model::known(number + 1, cx))
            .is_none()
    );
}
