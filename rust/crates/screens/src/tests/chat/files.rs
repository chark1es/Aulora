//! Files in messages, as far as someone sees them.

use aulora_account::Bytes;
use aulora_api::attachments::Variant;
use aulora_conversation::Place;

use super::*;
use crate::{
    drive::Copying,
    files::{Chore, Fetched, Kind as Of, Lost, Picked, Read, WARNING},
    pictures::What,
    playing::{Came, Stage, Track},
};
use aulora_api::attachments::PART;
use aulora_media_kind::{Coming, look_at, samples};

/// Smaller than one part.
const CONTENT: &[u8] = b"sound";

fn about(id: &str, name: &str, mime: &str) -> Value {
    json!({
        "id": id,
        "uploader": "theo",
        "size": 2_400_000,
        "name": name,
        "mime": mime,
        "dimensions": "1280x720",
        "blurhash": null,
        "createdAt": 0,
        "url": format!("/v2/attachments/content/{id}"),
        "thumbnailUrl": null,
    })
}

impl Phone {
    fn attach(&mut self, name: &str) -> u64 {
        let (room, now) = (self.room(), self.now());
        let (file, out) = self.client.attach(&room, name.into(), now);
        self.settle(out);
        file.unwrap()
    }

    fn picked(&mut self, file: u64) {
        let account = self.account;
        let picked = Picked {
            source: "copy1".into(),
            name: "song.mp3".into(),
            mime: "audio/mpeg".into(),
            size: CONTENT.len() as u64,
            modified: None,
            dimensions: None,
            thumbnail_size: None,
        };
        self.call(|client, now| client.picked(account, file, picked, now));
    }

    /// The only part that has to be read now.
    fn reading(&mut self) -> Read {
        let chores = self.client.chores();
        let mut reads = chores.into_iter().filter_map(|chore| match chore {
            Chore::Read { read, .. } => Some(read),
            _ => None,
        });
        let read = reads.next().expect("something to read");
        assert_eq!(reads.next(), None);
        read
    }

    /// The server takes the file, and calls it `id`.
    fn upload(&mut self, id: &str) {
        let start = self.left("attachments.start").pop().unwrap();
        let started = json!({"id": id, "partSize": 4 * 1024 * 1024, "parts": 1});
        self.done(&start, started);
        let (account, read) = (self.account, self.reading());
        assert_eq!((read.source.as_str(), read.bytes.clone()), ("copy1", 0..5));
        assert_eq!(read.variant, Variant::Original);
        self.call(|client, now| client.read(account, &read, Some(Bytes(CONTENT.to_vec())), now));
        let ticket = self.out.iter().find_map(|one| match one {
            Do::Put { ticket, bytes, .. } if bytes.0 == CONTENT => Some(*ticket),
            _ => None,
        });
        let arrived = Event::Replied {
            ticket: ticket.expect("the part leaves"),
            reply: Some(Reply {
                status: 204,
                body: String::new(),
            }),
            refused: None,
        };
        self.call(|client, now| client.handle(arrived, now));
        let finish = self.left("attachments.finish").pop().unwrap();
        self.done(&finish, json!(id));
    }

    /// Answers the last question of this kind.
    fn answered(&mut self, query: &str, answer: Value) {
        let to = format!("/v2/query/{query}");
        let asked = sent(&self.out);
        let found = asked.iter().rev().find(|(_, path, _)| *path == to);
        let ticket = found.expect("a question").0;
        self.call(|client, now| client.handle(reply(ticket, 200, answer), now));
    }

    fn described(&mut self, files: Value) {
        self.answered("attachments.get", files);
    }
}

fn with_files(files: &[&str]) -> Message {
    Message {
        body: Some(String::new()),
        attachments: files.iter().map(|file| id(file)).collect(),
        ..message(1, "theo")
    }
}

#[test]
fn a_file_goes_with_a_message_that_was_sent_before_it_was_there() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    assert!(phone.board().field.may_attach);
    let file = phone.attach("song.mp3");
    let detail = |phone: &mut Phone| phone.board().field.files[0].detail.clone();
    assert_eq!(detail(&mut phone), "Preparing");
    let fetched = Fetched {
        size: None,
        done: Some(40),
    };
    phone.client.fetching(phone.account, file, fetched);
    assert_eq!(detail(&mut phone), "Preparing, 40%");

    // It needs no words.
    phone.send();
    assert!(phone.board().field.files.is_empty());
    let waiting = phone.rows().pop().unwrap();
    assert_eq!(waiting.state, State::Sending);
    assert_eq!(
        waiting.spoken(None),
        "You: song.mp3, Preparing, 40%. Sending"
    );
    assert!(phone.left("chat.send").is_empty());
    let before = phone.board().keys.pop().unwrap();
    phone.picked(file);
    let after = phone.board().keys.pop().unwrap();
    // The same row, and it looks different.
    assert_eq!(before.0, after.0);
    assert_ne!(before.1, after.1);
    assert!(phone.client.is_busy());

    phone.upload("a1");
    let call = phone.left("chat.send").pop().unwrap();
    assert_eq!(call["args"]["attachments"], json!(["a1"]));
    let owner = phone.client.owner(phone.account).unwrap().to_owned();
    let free = Chore::Free {
        owner,
        source: "copy1".into(),
    };
    // Until the server has the message, it can still need the file once more.
    assert!(!phone.client.chores().contains(&free));
    phone.done(&call, json!({"id": "m9", "seq": 9, "at": 0}));
    assert!(phone.client.chores().contains(&free));
}

#[test]
fn a_file_that_nobody_can_read_is_said_and_can_be_left_out() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.attach("song.mp3"));
    phone.call(|client, now| client.lost(account, file, Lost::Unreadable, now));
    let own = phone.board().field.files.remove(0);
    assert!(own.is_stuck && !own.can_retry);
    phone.write("listen");
    phone.send();
    let waiting = phone.rows().pop().unwrap();
    assert!(matches!(waiting.state, State::Failed(_)));
    phone.does(waiting.message.as_str(), Does::Choose);
    let title = "Send without song.mp3".to_owned();
    assert!(titles(&mut phone.client).contains(&title));
    phone.does(waiting.message.as_str(), Does::Without(file));
    let call = phone.left("chat.send").pop().unwrap();
    assert_eq!(call["args"]["body"], "listen");

    // One that is still in the field just goes.
    let file = phone.attach("song.mp3");
    phone.call(|client, now| client.take_out(account, file, now));
    assert!(phone.board().field.files.is_empty());
}

/// A photo from which the place couldn't be taken out.
fn raw() -> Picked {
    Picked {
        source: "copy1".into(),
        name: "Lake.dng".into(),
        mime: "image/x-adobe-dng".into(),
        size: CONTENT.len() as u64,
        modified: None,
        dimensions: None,
        thumbnail_size: None,
    }
}

impl Phone {
    /// A photo with a question, and that nothing of it has left.
    fn asks(&mut self) -> u64 {
        let file = self.attach("Lake.dng");
        self.client.ask_about(self.account, file, raw());
        let own = self.board().field.files.pop().unwrap();
        assert_eq!(own.question, Some(WARNING));
        assert!(!own.is_stuck && own.spoken().ends_with(WARNING));
        self.client.hints();
        file
    }

    fn frees_the_copy(&mut self) -> bool {
        let frees =
            |chore: &Chore| matches!(chore, Chore::Free { source, .. } if source == "copy1");
        self.client.chores().iter().any(frees)
    }
}

#[test]
fn a_photo_that_may_give_a_place_away_waits_for_an_answer() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.asks());
    phone.write("the lake");
    phone.send();
    // It is still in the field, and the question gets the focus.
    assert_eq!(phone.client.hints(), [Hint::Ask(phone.room(), file)]);
    assert_eq!(phone.board().field.files.len(), 1);
    assert!(phone.left("attachments.start").is_empty());
    phone.call(|client, now| client.send_anyway(account, file, now));
    // Now both go, without another tap.
    assert!(phone.board().field.files.is_empty());
    phone.upload("a1");
    let call = phone.left("chat.send").pop().unwrap();
    assert_eq!(call["args"]["attachments"], json!(["a1"]));
    assert_eq!(call["args"]["body"], "the lake");
}

#[test]
fn without_the_photo_the_message_goes_if_something_is_left() {
    for (text, sent) in [("the lake", 1), ("", 0)] {
        let mut phone = Phone::with(vec![message(1, "theo")]);
        let (account, file) = (phone.account, phone.asks());
        phone.write(text);
        phone.send();
        assert!(!phone.frees_the_copy());
        phone.call(|client, now| client.take_out(account, file, now));
        assert_eq!(phone.left("chat.send").len(), sent, "{text:?}");
        assert!(phone.frees_the_copy());
        assert!(phone.left("attachments.start").is_empty());
    }
}

#[test]
fn whoever_goes_on_writing_sends_again_themselves() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.asks());
    phone.write("the lake");
    phone.send();
    phone.write("the lake at");
    phone.call(|client, now| client.send_anyway(account, file, now));
    assert_eq!(phone.board().field.files.len(), 1);
    assert_eq!(phone.board().field.files[0].question, None);
    assert!(phone.left("chat.send").is_empty());
}

/// They look for a link in another app before they answer about the photo.
#[test]
fn what_another_app_shares_meanwhile_goes_only_after_another_send() {
    for sends_photo in [true, false] {
        let mut phone = Phone::with(vec![message(1, "theo")]);
        let (account, file) = (phone.account, phone.asks());
        phone.write("the lake");
        phone.send();
        let link = Some("https://a.example/lake".to_owned());
        phone.call(|client, now| client.share(link, 0, now));
        phone.act(&Action::ShareIn(account, id("general")));
        // Every app says that the field has it now, so this is no change by hand.
        let text = phone.board().field.fill.unwrap();
        assert_eq!(text, "the lake\nhttps://a.example/lake");
        phone.write(&text);
        phone.call(|client, now| {
            if sends_photo {
                client.send_anyway(account, file, now)
            } else {
                client.take_out(account, file, now)
            }
        });
        assert!(phone.left("chat.send").is_empty(), "{sends_photo}");
        let talk = phone.client.talk(&phone.room()).unwrap();
        assert!(talk.unsent(&Place::Channel).next().is_none());
        assert_eq!(talk.draft(&Slot::Channel), text);

        // Now they have seen all of it.
        phone.send();
        if sends_photo {
            phone.upload("a1");
        }
        let call = phone.left("chat.send").pop().unwrap();
        assert_eq!(call["args"]["body"], json!(text));
    }
}

#[test]
fn another_reply_target_or_an_edit_takes_the_wish_to_send_back() {
    /// What somebody does while the question is open, and whether the message still goes then.
    type Meanwhile = (&'static str, bool, fn(&mut Phone));
    let cases: [Meanwhile; 5] = [
        ("nothing", true, |_| {}),
        ("a reply to another", false, |phone| {
            phone.does("m3", Does::Reply);
        }),
        ("no reply any more", false, |phone| {
            let room = phone.room();
            phone.call(|client, now| client.cancel(&room, now));
        }),
        ("an edit", false, |phone| phone.does("m2", Does::Edit)),
        ("an edit that they gave up", false, |phone| {
            phone.does("m2", Does::Edit);
            let room = phone.room();
            phone.call(|client, now| client.cancel(&room, now));
        }),
    ];
    for (what, goes, meanwhile) in cases {
        let messages = vec![message(1, "theo"), message(2, "mira"), message(3, "theo")];
        let mut phone = Phone::with(messages);
        phone.does("m1", Does::Reply);
        let (account, file) = (phone.account, phone.asks());
        phone.write("the lake");
        phone.send();
        meanwhile(&mut phone);
        phone.call(|client, now| client.take_out(account, file, now));
        let sent = phone.left("chat.send");
        assert_eq!(sent.len(), usize::from(goes), "{what}");
        assert!(sent.iter().all(|call| call["args"]["replyTo"] == "m1"));
        // Nor does it save a message that they have only begun to change.
        assert!(phone.left("chat.edit").is_empty(), "{what}");
        let talk = phone.client.talk(&phone.room()).unwrap();
        let draft = if goes { "" } else { "the lake" };
        assert_eq!(talk.draft(&Slot::Channel), draft, "{what}");
    }
}

#[test]
fn a_reply_goes_to_the_channel_too_only_if_that_was_chosen_before_send() {
    for turns in [false, true] {
        let mut phone = Phone::with(vec![message(1, "theo")]);
        phone.does("m1", Does::Thread);
        let thread = Room {
            thread: Some(id("m1")),
            ..phone.room()
        };
        let (account, now) = (phone.account, phone.now());
        let (file, out) = phone.client.attach(&thread, "Lake.dng".into(), now);
        phone.settle(out);
        let file = file.unwrap();
        phone.client.ask_about(account, file, raw());
        phone.call(|client, now| client.write(&thread, "the lake".into(), now));
        phone.call(|client, now| client.send(&thread, now));
        if turns {
            phone.client.also(&thread, true);
        }
        phone.call(|client, now| client.take_out(account, file, now));
        let count = phone.client.rooms.talks(account).unwrap().unsent().len();
        assert_eq!(count, usize::from(!turns));
        if turns {
            phone.call(|client, now| client.send(&thread, now));
            let waits = phone.client.rooms.talks(account).unwrap().unsent();
            assert!(waits[0].copy.is_some());
        }
    }
}

#[test]
fn a_photo_that_waits_for_an_answer_goes_when_its_session_is_replaced() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.asks());
    // The app still makes a copy of this one.
    let second = phone.attach("Hut.dng");
    phone.client.chores();
    let owner = phone.client.owner(account).unwrap().to_owned();
    phone.signs_in_again();
    assert!(!phone.client.has(account));
    let free = |source: &str| Chore::Free {
        owner: owner.clone(),
        source: source.into(),
    };
    assert!(phone.client.chores().contains(&free("copy1")));
    for asks in [true, false] {
        let source = format!("late {asks}");
        let late = Picked {
            source: source.clone(),
            ..raw()
        };
        if asks {
            phone.client.ask_about(account, second, late);
        } else {
            phone.call(|client, now| client.picked(account, file, late, now));
        }
        assert_eq!(phone.client.chores(), [free(&source)]);
    }
    assert!(phone.client.coming.asking.is_empty());
}

#[test]
fn a_question_that_comes_after_the_message_is_answered_there() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.attach("Lake.dng"));
    phone.write("the lake");
    phone.send();
    phone.client.ask_about(account, file, raw());
    let waiting = phone.rows().pop().unwrap();
    assert_eq!(waiting.going[0].question, Some(WARNING));
    let message = waiting.message.as_str().to_owned();
    phone.does(&message, Does::Choose);
    let shown = titles(&mut phone.client);
    for title in ["Send Lake.dng anyway", "Send without Lake.dng"] {
        assert!(shown.contains(&title.to_owned()), "{shown:?}");
    }
    assert_eq!(status(&mut phone.client), WARNING);
    phone.does(&message, Does::Anyway(file));
    phone.upload("a1");
    assert_eq!(phone.left("chat.send").len(), 1);
    // Someone took this one out before the app was done with it.
    let file = phone.attach("Lake.dng");
    phone.call(|client, now| client.take_out(account, file, now));
    phone.client.chores();
    phone.client.hints();
    phone.client.ask_about(account, file, raw());
    assert!(phone.frees_the_copy());
    assert!(phone.client.hints().is_empty());
}

/// Picked, pasted and dropped files all come this way.
#[test]
fn nothing_of_a_photo_leaves_while_the_app_still_reads_it() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, file) = (phone.account, phone.attach("Lake.dng"));
    phone.write("the lake");
    phone.send();
    let waits = |phone: &mut Phone| {
        for _ in 0..5 {
            phone.pass(2_000);
        }
        assert!(phone.left("attachments.start").is_empty());
        assert!(phone.left("chat.send").is_empty());
    };
    waits(&mut phone);
    // The place couldn't be taken out, and nobody answers for a while.
    phone.client.ask_about(account, file, raw());
    waits(&mut phone);
    let message = phone.rows().pop().unwrap().message.as_str().to_owned();
    phone.does(&message, Does::Anyway(file));
    phone.upload("a1");
    assert_eq!(phone.left("chat.send").len(), 1);
}

#[test]
fn a_file_that_is_too_large_says_how_large_one_can_be() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let account = phone.account;
    let refused = |phone: &mut Phone| {
        let file = phone.attach("film.mov");
        phone.call(|client, now| client.lost(account, file, Lost::TooLarge, now));
        let own = phone.board().field.files.pop().unwrap();
        assert!(own.is_stuck && !own.can_retry);
        own.detail
    };
    // Nobody knows the limit yet, so an app copies the file all the same.
    phone.call(|client, now| client.choosing(account, now));
    assert_eq!(phone.client.largest(account), None);
    assert_eq!(refused(&mut phone), "This file is too large.");
    let limits = |megabytes: u64| {
        json!({"maxBytes": megabytes * 1024 * 1024, "partSize": 4 * 1024 * 1024,
            "maxThumbnail": 1024})
    };
    phone.answered("attachments.limits", limits(25));
    assert_eq!(phone.client.largest(account), Some(25 * 1024 * 1024));
    let words = "This file is too large. The server takes up to 25 MB.";
    assert_eq!(refused(&mut phone), words);
    // An owner can change it, so it is asked for each time that someone chooses.
    phone.call(|client, now| client.choosing(account, now));
    phone.answered("attachments.limits", limits(50));
    assert!(refused(&mut phone).ends_with("up to 50 MB."));
}

#[test]
fn a_picture_in_a_message_is_opened_and_saved() {
    let mut phone = Phone::with(vec![with_files(&["a1", "a2"])]);
    let row = phone.rows().remove(0);
    assert_eq!(row.files.len(), 2);
    assert_eq!(row.files[0].kind, None);
    let before = phone.board().keys[0];
    let name = "Lake\u{202e}gnp.exe";
    phone.described(json!([about("a1", name, "image/png")]));
    assert_ne!(before.1, phone.board().keys[0].1);
    let files = phone.rows().remove(0).files;
    assert_eq!(files[0].kind, Some(Of::Picture));
    assert_eq!(files[0].spoken(), "Lakegnp.exe, Picture, 2.4 MB");
    // The server didn't name the other one, so it is gone.
    assert_eq!(files[1].name, "This file isn’t here any more.");

    phone.does("m1", Does::Choose);
    let all = titles(&mut phone.client);
    let open: Vec<_> = all
        .iter()
        .filter(|title| title.starts_with("Open L"))
        .collect();
    assert_eq!(open, ["Open Lakegnp.exe"]);
    phone.does("m1", Does::OpenFile(id("a1")));
    let shown = view(&mut phone.client);
    let (account, file) = (phone.account, id("a1"));
    assert_eq!(shown.shape.title, "Lakegnp.exe");
    assert_eq!(shown.shape.picture, Some((account, What::message(&file))));
    phone.client.hints();
    phone.act(&Action::SaveFile(account, file.clone()));
    let save = Hint::Save {
        account,
        file: What::message(&file),
        name: "Lakegnp.exe".into(),
        mime: Some("image/png".into()),
        size: 2_400_000,
    };
    assert_eq!(phone.client.hints(), [save]);
}

#[test]
fn a_film_opens_in_another_app_once_it_is_saved() {
    let mut phone = Phone::with(vec![with_files(&["a1", "a2"])]);
    phone.described(json!([
        about("a1", "trip.mp4", "video/mp4"),
        about("a2", "tool.mp4", "application/octet-stream"),
    ]));
    let (account, film, other) = (phone.account, id("a1"), id("a2"));
    let labels = |phone: &mut Phone| {
        let buttons = view(&mut phone.client).shape.buttons.into_iter();
        buttons.map(|one| one.label).collect::<Vec<_>>()
    };
    phone.does("m1", Does::OpenFile(film.clone()));
    assert_eq!(labels(&mut phone), ["Play", "Save"]);
    phone.client.saved(account, &What::message(&film), "Saved.");
    let shown = view(&mut phone.client);
    assert_eq!(shown.status.as_deref(), Some("Saved."));
    assert_eq!(labels(&mut phone), ["Play", "Open", "Save again"]);
    phone.client.hints();
    phone.press("Open");
    let open = Hint::OpenSaved(account, film.clone());
    assert_eq!(phone.client.hints(), [open]);

    // The small picture of it isn't the film.
    let small = What::Message(film.clone(), Variant::Thumbnail);
    phone.client.saved(account, &small, "Saved.");
    assert_eq!(labels(&mut phone), ["Play", "Save"]);
    // Only the last one is known.
    phone.client.saved(account, &What::message(&film), "Saved.");
    phone
        .client
        .saved(account, &What::message(&other), "Saved.");
    assert_eq!(labels(&mut phone), ["Play", "Save"]);
    // And one that says of itself that it is a film isn't opened for that.
    phone.act(&Action::Back);
    phone.does("m1", Does::OpenFile(other));
    assert_eq!(labels(&mut phone), ["Save"]);
}

#[test]
fn copies_go_with_the_account_and_stay_for_the_next_sign_in() {
    let mut phone = Phone::new();
    let account = phone.account;
    let owner = phone.client.owner(account).unwrap().to_owned();
    let keep = Chore::KeepOnly {
        owner: owner.clone(),
        sources: BTreeSet::new(),
    };
    // Those for messages, and those for Drive.
    let drives = Chore::Copy {
        owner: owner.clone(),
        what: Copying::KeepOnly(BTreeSet::new()),
    };
    assert_eq!(phone.client.chores(), [keep, drives]);
    // This one takes both.
    phone.act(&Action::SignOut(account));
    let clear = || Chore::Clear {
        owner: owner.clone(),
    };
    assert_eq!(phone.client.chores(), [clear()]);

    for (reason, chores) in [
        (Some(SessionOver::Ended), vec![clear()]),
        (Some(SessionOver::PasswordChanged), vec![]),
        (None, vec![]),
    ] {
        let mut phone = Phone::new();
        phone.client.chores();
        phone.hear(Server::SignInRequired { reason });
        assert_eq!(phone.client.chores(), chores, "{reason:?}");
    }
}

#[test]
fn the_system_hears_when_everything_is_written_down() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.attach("song.mp3");
    phone.client.hints();
    phone.call(Client::pause);
    assert_eq!(phone.client.hints(), [Hint::Rested]);
}

/// A phone where these two are in a message, with the screen of the first one open.
fn at_a_film() -> Phone {
    let mut phone = Phone::with(vec![with_files(&["a1", "a2"])]);
    // What it is called and what the server calls it only decide what is offered.
    let film = about("a1", "Lake.mp4", "video/mp4");
    let sound = about("a2", "Waves.mp3", "audio/mpeg");
    phone.described(json!([film, sound]));
    phone.does("m1", Does::OpenFile(id("a1")));
    phone.client.chores();
    phone
}

fn words(phone: &mut Phone) -> Vec<String> {
    let buttons = view(&mut phone.client).shape.buttons;
    buttons.into_iter().map(|button| button.label).collect()
}

impl Phone {
    /// Presses Play, and returns the number of the load.
    fn play(&mut self, file: &str) -> u64 {
        self.play_it(&What::message(&id(file)))
    }

    /// The same for a file of Drive.
    pub(super) fn play_it(&mut self, file: &What) -> u64 {
        self.act(&Action::Play(self.account, file.clone()));
        let chores = self.client.chores();
        // It comes before the first part, or that would be lost. Another film can go first.
        let fetches = chores.iter().filter_map(|chore| match chore {
            Chore::Fetch { load, account, .. } => Some((*load, *account)),
            _ => None,
        });
        let fetches: Vec<_> = fetches.collect();
        let [(load, account)] = fetches[..] else {
            panic!("{chores:?}")
        };
        assert_eq!(account, self.account);
        load
    }

    /// So much of it is here, and it is a film.
    pub(super) fn arrives(&mut self, load: u64, next: Option<u64>) -> Track {
        let film = samples::film(b"avc1", 1, false);
        let kind = look_at(&mut std::io::Cursor::new(film)).unwrap();
        let place = std::env::temp_dir().join(format!("aulora-films-{}", std::process::id()));
        let coming = Coming::nameless(&place, 10, 4).unwrap();
        let track = Track {
            coming,
            kind,
            is_second: false,
        };
        let came = Came {
            track: Some(track.clone()),
            done: PART,
            next,
        };
        self.came(load, Ok(came));
        track
    }

    pub(super) fn came(&mut self, load: u64, what: Result<Came, String>) {
        let account = self.account;
        self.call(|client, now| client.loaded_track(account, load, what, now));
    }

    /// The part that was asked for, answered.
    pub(super) fn part_comes(&mut self) -> std::ops::Range<u64> {
        let is_one = |one: &Do| matches!(one, Do::Fetch { .. });
        let at = self.out.iter().position(is_one).expect("a part is wanted");
        let Do::Fetch { ticket, range, .. } = self.out.remove(at) else {
            panic!("not a part")
        };
        let range = range.unwrap();
        let bytes = Some(Bytes(vec![0; (range.end - range.start) as usize]));
        let event = Event::Fetched {
            ticket,
            status: 206,
            bytes,
        };
        self.call(|client, now| client.handle(event, now));
        range
    }

    /// How the first film stands in the row of its message, and what the button there does.
    fn in_the_row(&mut self) -> (Stage, Option<&'static str>) {
        let file = self.rows().remove(0).files.remove(0);
        let stage = file.plays.unwrap();
        let label = stage
            .press(self.account, &What::message(&file.id))
            .map(|(_, label)| label);
        (stage, label)
    }
}

#[test]
fn a_film_is_loaded_when_someone_presses_play_and_goes_with_its_screen() {
    let mut phone = at_a_film();
    assert_eq!(words(&mut phone), ["Play", "Save"]);
    assert_eq!(view(&mut phone.client).shape.plays, None);
    assert!(!phone.client.may_play());
    let load = phone.play("a1");
    assert_eq!(status(&mut phone.client), "Loading, 0% of 2.4 MB");
    assert_eq!(words(&mut phone), ["Stop", "Save"]);
    let track = phone.arrives(load, None);
    let shape = view(&mut phone.client).shape;
    let film = What::message(&id("a1"));
    assert_eq!(shape.plays, Some((phone.account, film)));
    assert_eq!(phone.client.track(), Some(&track));
    assert!(phone.client.may_play());
    // Another app is in front, and it doesn't go on by itself behind that.
    phone.call(|client, now| client.shown(false, now));
    assert!(!phone.client.may_play() && phone.client.track().is_some());
    phone.call(|client, now| client.shown(true, now));
    // Somebody adds a workspace on top of it.
    phone.act(&Action::AddWorkspace);
    assert!(!phone.client.may_play());
    phone.act(&Action::Back);

    phone.client.chores();
    phone.act(&Action::Back);
    assert!(phone.client.track().is_none());
    // All of it was here, so nothing has to be stopped.
    assert_eq!(phone.client.chores(), []);
}

#[test]
fn it_plays_in_the_row_of_its_message() {
    let mut phone = at_a_film();
    phone.act(&Action::Back);
    let before = phone.board().keys;
    assert_eq!(phone.in_the_row(), (Stage::Idle, Some("Play")));
    let load = phone.play("a1");
    let loading = Stage::Loading("Loading, 0% of 2.4 MB".into());
    assert_eq!(phone.in_the_row(), (loading, Some("Stop")));
    // The list draws the row again, and only for that.
    let after = phone.board().keys;
    assert!(before[0].0 == after[0].0 && before[0].1 != after[0].1);
    phone.arrives(load, Some(0));
    assert_eq!(phone.in_the_row(), (Stage::There, None));
    assert!(phone.client.may_play());
    // It goes on on the file's own screen, and as large as the window.
    phone.does("m1", Does::OpenFile(id("a1")));
    assert!(phone.client.may_play());
    phone.act(&Action::Watch(phone.account, What::message(&id("a1"))));
    let shape = view(&mut phone.client).shape;
    assert!(shape.is_film && shape.buttons.is_empty() && phone.client.may_play());
    phone.act(&Action::Back);
    phone.act(&Action::Back);
    assert!(phone.client.may_play());
    // Another screen covers it, and then the conversation is closed.
    phone.does("m1", Does::OpenFile(id("a2")));
    assert!(!phone.client.may_play() && phone.client.track().is_some());
    phone.act(&Action::Back);
    phone.client.chores();
    phone.act(&Action::Back);
    assert!(phone.client.track().is_none());
    let account = phone.account;
    assert!(
        phone
            .client
            .chores()
            .contains(&Chore::Drop { account, load })
    );
}

#[test]
fn the_part_that_the_player_waits_for_comes_next() {
    const ALL: u64 = 10_000_000;
    let mut phone = Phone::with(vec![with_files(&["a1"])]);
    let mut film = about("a1", "Lake.mp4", "video/mp4");
    film["size"] = json!(ALL);
    phone.described(json!([film]));
    phone.out.clear();
    phone.client.chores();
    let load = phone.play("a1");
    assert_eq!(phone.part_comes(), 0..PART);
    let chores = phone.client.chores();
    assert!(matches!(&chores[..], [Chore::Part { part, .. }] if part.load == load));
    // What describes this film stands at its end.
    let came = |done, next| Came {
        track: None,
        done,
        next,
    };
    phone.came(load, Ok(came(PART, Some(2 * PART))));
    let loading = Stage::Loading("Loading, 40% of 10 MB".into());
    assert_eq!(phone.in_the_row().0, loading);
    assert_eq!(phone.part_comes(), 2 * PART..ALL);
    phone.arrives(load, Some(PART));
    assert!(phone.client.may_play());
    assert_eq!(phone.part_comes(), PART..2 * PART);
    phone.arrives(load, None);
    phone.out.clear();
    phone.client.chores();
    assert!(phone.client.may_play() && !phone.client.is_busy());
    // It is all here, so whatever still comes for this number means nothing.
    phone.came(load, Err("Too late.".into()));
    assert!(phone.client.track().is_some());
    phone.act(&Action::StopPlaying);
    assert_eq!(phone.client.chores(), []);
    // The rest of another one never comes, and the player that waits for it ends.
    let load = phone.play("a1");
    phone.arrives(load, Some(PART));
    phone.came(load, Err("The server is gone.".into()));
    assert!(phone.client.track().is_none());
    let failed = Stage::Failed("The server is gone.".into());
    assert_eq!(phone.in_the_row(), (failed, Some("Try again")));
    // A screen reader hears it, wherever it is in the list.
    assert_eq!(status(&mut phone.client), "The server is gone.");
}

#[test]
fn only_one_of_them_plays() {
    let mut phone = at_a_film();
    let load = phone.play("a1");
    let first = phone.arrives(load, Some(0));
    phone.does("m1", Does::OpenFile(id("a2")));
    // The other one is still open below, and waits.
    assert!(!phone.client.may_play());
    phone.act(&Action::Play(phone.account, What::message(&id("a2"))));
    let chores = phone.client.chores();
    let account = phone.account;
    assert!(
        chores.contains(&Chore::Drop { account, load }),
        "{chores:?}"
    );
    assert!(phone.client.track().is_none());
    let load = chores.iter().find_map(|chore| match chore {
        Chore::Fetch { load, .. } => Some(*load),
        _ => None,
    });
    // Someone would rather not wait. What comes after that finds nobody.
    phone.act(&Action::StopPlaying);
    let load = load.unwrap();
    assert_eq!(phone.client.chores(), [Chore::Drop { account, load }]);
    let late = phone.arrives(load, None);
    assert!(phone.client.track().is_none() && late != first);
    assert_eq!(phone.client.chores(), []);
}

#[test]
fn what_can_not_be_played_says_why_and_can_be_saved() {
    let mut phone = at_a_film();
    let load = phone.play("a1");
    let why = "Aulora can’t play this kind of file.";
    phone.came(load, Err(why.into()));
    assert_eq!(status(&mut phone.client), why);
    assert_eq!(words(&mut phone), ["Try again", "Save"]);
    // This phone's own player doesn't know what is in it.
    let load = phone.play("a1");
    phone.arrives(load, None);
    phone.client.cannot_play();
    assert!(status(&mut phone.client).contains("H.264 video and AAC sound"));
    assert!(phone.client.track().is_none());
}

#[test]
fn a_film_that_the_system_has_no_player_for_stops_loading() {
    let mut phone = at_a_film();
    let load = phone.play("a1");
    phone.arrives(load, Some(0));
    phone.client.no_player();
    assert!(phone.client.track().is_none());
    assert!(status(&mut phone.client).contains("nothing that plays"));
    let account = phone.account;
    assert_eq!(phone.client.chores(), [Chore::Drop { account, load }]);
}

#[test]
fn a_player_gets_a_film_once_more_when_all_of_it_is_here() {
    let mut phone = at_a_film();
    let load = phone.play("a1");
    phone.arrives(load, Some(0));
    assert!(!phone.client.track().unwrap().is_second);
    phone.client.cannot_play();
    // It goes on loading, and nobody hears of the player.
    assert!(phone.client.track().is_none());
    assert_eq!(phone.client.chores(), []);
    assert!(!status(&mut phone.client).contains("damaged"));
    phone.arrives(load, Some(0));
    assert!(phone.client.track().is_none());
    let whole = phone.arrives(load, None);
    let second = Track {
        is_second: true,
        ..whole
    };
    assert_eq!(phone.client.track(), Some(&second));
    // It had everything now.
    phone.client.cannot_play();
    assert!(phone.client.track().is_none());
    assert!(status(&mut phone.client).contains("damaged"));

    // The last part can be faster than the player.
    let load = phone.play("a1");
    let first = phone.arrives(load, Some(0));
    phone.arrives(load, None);
    assert_eq!(phone.client.track(), Some(&first));
    phone.client.cannot_play();
    assert!(phone.client.track().unwrap().is_second);
    phone.client.cannot_play();
    assert!(phone.client.track().is_none());
}

#[test]
fn a_film_goes_with_the_right_to_see_it() {
    let mut phone = at_a_film();
    let load = phone.play("a1");
    phone.arrives(load, Some(0));
    phone.hear(Server::Closed {
        stream: "chat:general".into(),
        error: Failure {
            code: Code::Denied,
            message: "No.".into(),
            retry_after_ms: None,
        },
    });
    assert!(phone.client.track().is_none());
    let account = phone.account;
    assert!(
        phone
            .client
            .chores()
            .contains(&Chore::Drop { account, load })
    );
}
