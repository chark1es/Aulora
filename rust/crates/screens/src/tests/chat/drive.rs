//! Files on the phone, from a tap to the server and back. The server says what the test wants.

use aulora_account::Bytes;
use aulora_api::{
    attachments::PART,
    documents::{CellContent, Content, Grid, Text, TextKind},
    files::FilePlace,
};
use aulora_client_clean::{Kind as Sort, Tells};
use aulora_drive::{Finding, Take};

use super::*;
use crate::{
    drive::{Act, Copied, Copying, Goes, MOST_AT_ONCE, Pane as Of, Place, Text as Field, Way},
    files::{Chore, Lost, Part, Picked},
    paper::Paper,
    pictures::What,
    playing::Came,
};

const MINE: &str = "files:user:mira";
const OPEN: &str = "/v2/query/files.open";
const VIEW: &str = "/v2/files/view";
const PAGES: &str = "/v2/files/pages";
const TELLS: &str = "/v2/files/tells";
const FIND: &str = "/v2/query/files.search";

pub(super) fn file(name: &str, format: &str, owner: &str) -> Value {
    json!({
        "id": name.split('.').next(), "name": name, "format": format,
        "place": {"kind": "private"}, "owner": owner, "people": [], "revision": 4, "size": 3,
        "savedBy": owner, "savedAt": 104, "createdAt": 1, "canEdit": true, "canManage": true,
        "conflicts": 0, "lost": false, "deletedAt": null,
    })
}

fn page(files: &[Value]) -> Value {
    json!({"files": files, "next": null})
}

pub(super) fn opened(file: &Value) -> Value {
    json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []})
}

impl Phone {
    fn drive(&mut self, act: Act) {
        self.act(&Action::Drive(self.account, act));
    }

    /// Opens a file, and the server says what it is.
    fn open_file(&mut self, file: &Value) {
        let id = id(file["id"].as_str().unwrap());
        self.drive(Act::Open(Of::File(id)));
        assert!(self.answer(OPEN, opened(file)));
    }

    /// At the details of this file, which the server has just told about.
    fn about(&mut self, file: &Value) {
        self.open_file(file);
        self.press("Details");
    }

    /// The next part of the open file, which has so many.
    fn holds(&mut self, content: &Content, parts: usize) {
        let part = json!({"revision": 4, "parts": parts, "content": content});
        let asked = sent(&self.out).into_iter().find(|(_, to, _)| *to == VIEW);
        let ticket = asked.expect("a part is asked for").0;
        self.out
            .retain(|one| !matches!(one, Do::Send { ticket: own, .. } if *own == ticket));
        self.call(|client, now| client.handle(reply(ticket, 200, part), now));
    }

    /// The only bytes that are fetched now, by their path.
    fn fetched(&mut self) -> (u64, String) {
        let is_one = |one: &Do| matches!(one, Do::Fetch { .. });
        let at = self.out.iter().position(is_one).expect("bytes are fetched");
        let Do::Fetch { ticket, path, .. } = self.out.remove(at) else {
            panic!("not a fetch")
        };
        assert!(!self.out.iter().any(is_one));
        (ticket, path)
    }

    fn bring(&mut self, ticket: u64, status: u16, bytes: &[u8]) {
        let bytes = Some(Bytes(bytes.to_vec()));
        let event = Event::Fetched {
            ticket,
            status,
            bytes,
        };
        self.call(|client, now| client.handle(event, now));
    }

    fn load(&mut self, what: &What, side: u32) -> u64 {
        let (account, now) = (self.account, self.now());
        let (load, out) = self.client.load(account, what, side, now);
        self.settle(out);
        load.unwrap()
    }

    fn parts(&mut self) -> Vec<Part> {
        let chores = self.client.chores().into_iter();
        let parts = chores.filter_map(|chore| match chore {
            Chore::Part { part, .. } => Some(part),
            _ => None,
        });
        parts.collect()
    }

    fn spoken(&mut self) -> Vec<String> {
        let rows = view(&mut self.client).rows;
        rows.iter().map(Row::spoken).collect()
    }
}

fn text(words: &str) -> Content {
    Content::Text(Text {
        kind: TextKind::Text,
        text: vec![words.into()],
    })
}

#[test]
fn files_are_found_in_their_lists_and_stay_current() {
    let mut phone = Phone::new();
    phone.press("Drive");
    let wanted = [
        "Recent",
        "My files",
        "Shared with me",
        "Deleted files",
        "Channels",
        "general",
    ];
    assert_eq!(titles(&mut phone.client), wanted);

    phone.press("My files");
    assert_eq!(status(&mut phone.client), "Loading…");
    let mut plan = file("plan.txt", "text", "mira");
    let theirs = file("huts.pdf", "pdf", "theo");
    phone.hear(snapshot(MINE, page(&[plan.clone(), theirs])));
    assert_eq!(titles(&mut phone.client), ["plan.txt"]);
    assert_eq!(status(&mut phone.client), "");
    assert_eq!(phone.row("plan.txt").detail, "You, 3 bytes");

    // Someone else gave it another name, and wants a decision.
    plan["name"] = "route.txt".into();
    plan["conflicts"] = 1.into();
    phone.tell(MINE, "file", json!({"file": "plan"}));
    phone.answer(OPEN, opened(&plan));
    let row = phone.row("route.txt");
    let words = "route.txt, Another version waits for a decision, You, 3 bytes";
    assert_eq!(row.spoken(), words);

    // The same list has what others shared.
    phone.act(&Action::Back);
    phone.press("Shared with me");
    phone.hear(snapshot(
        MINE,
        page(&[plan, file("huts.pdf", "pdf", "theo")]),
    ));
    assert_eq!(titles(&mut phone.client), ["huts.pdf"]);
}

#[test]
fn a_file_is_found_by_its_name() {
    let mut phone = Phone::new();
    phone.press("Drive");
    let type_in = |phone: &mut Phone, words: &str| {
        phone.call(|client, now| client.search(words, now));
    };
    type_in(&mut phone, "h");
    type_in(&mut phone, "hu");
    assert_eq!(status(&mut phone.client), "Searching…");
    assert_eq!(phone.client.searched(), "hu");
    assert!(sent(&phone.out).iter().all(|(_, path, _)| *path != FIND));
    phone.pass(PAUSE);
    // Only once, after someone has paused.
    assert_eq!(phone.body(FIND)["text"], "hu");
    phone.answer(FIND, page(&[file("huts.pdf", "pdf", "theo")]));
    assert_eq!(titles(&mut phone.client), ["huts.pdf"]);
    type_in(&mut phone, "hux");
    phone.pass(PAUSE);
    phone.answer(FIND, page(&[]));
    assert_eq!(status(&mut phone.client), "No file has a name like this.");
    // Without words the lists are back.
    type_in(&mut phone, "");
    assert_eq!(titles(&mut phone.client)[0], "Recent");
}

#[test]
fn a_text_is_read_part_by_part_and_goes_with_the_access() {
    let mut phone = Phone::new();
    let plan = file("plan.txt", "text", "mira");
    phone.open_file(&plan);
    assert_eq!(status(&mut phone.client), "Loading…");
    phone.holds(&text("one\ntw"), 2);
    assert_eq!(status(&mut phone.client), "Loading, part 2 of 2");
    phone.holds(&text("o\n\nthree"), 2);
    assert_eq!(status(&mut phone.client), "");
    let details = |phone: &mut Phone| -> Vec<String> {
        let rows = view(&mut phone.client).rows;
        rows.into_iter().map(|row| row.detail).collect()
    };
    let wanted = [
        "Text, 3 bytes, You",
        "You can change this file in the desktop app.",
        "one",
        "two",
        "three",
    ];
    assert_eq!(details(&mut phone), wanted);

    phone.client.hints();
    phone.press("Save");
    let save = Hint::Save {
        account: phone.account,
        file: What::Drive(id("plan"), 4),
        name: "plan.txt".into(),
        mime: None,
        size: 3,
    };
    assert_eq!(phone.client.hints(), [save]);

    phone.hear(Server::Closed {
        stream: "file:plan".into(),
        error: own::failure(Code::Denied),
    });
    assert!(view(&mut phone.client).rows.is_empty());
    assert!(!status(&mut phone.client).is_empty());
    assert!(!format!("{:?}", view(&mut phone.client)).contains("three"));
}

#[test]
fn the_files_close_when_someone_leaves_the_workspace() {
    let mut phone = Phone::new();
    phone.press("Drive");
    phone.open_file(&file("plan.txt", "text", "mira"));
    phone.holds(&text("a secret"), 1);
    phone.hear(snapshot("user:mira", user(false, &[], false)));
    let shown = format!("{:?}", view(&mut phone.client));
    assert!(!shown.contains("plan") && !shown.contains("secret"));
    let rows = view(&mut phone.client).rows;
    assert!(rows.iter().all(|row| row.title != "Drive"));
}

#[test]
fn a_table_shows_a_few_columns_and_a_whole_row() {
    let mut phone = Phone::new();
    phone.open_file(&file("huts.csv", "text", "mira"));
    let row = |cells: [&str; 4]| cells.map(str::to_owned).to_vec();
    let rows = vec![
        row(["Hut", "Beds", "Open", "Price"]),
        row(["Mera", "12", "May", "40"]),
    ];
    phone.holds(&Content::Grid(Grid { rows }), 1);
    let spoken = phone.spoken();
    let last = "Row 2, Column A: Mera, Column B: 12, Column C: May";
    assert_eq!(spoken.last().unwrap(), last);
    // One out of several groups of columns.
    phone.press("Columns");
    assert_eq!(titles(&mut phone.client), ["A to C", "D"]);
    phone.press("D");
    assert_eq!(phone.title(), "huts.csv");
    assert_eq!(phone.spoken().last().unwrap(), "Row 2, Column D: 40");
    // What a tap on the row does.
    phone.drive(Act::Open(Of::Row(id("huts"), 0, 1)));
    assert_eq!(phone.title(), "Row 2");
    assert_eq!(titles(&mut phone.client), ["Mera", "12", "May", "40"]);
    assert_eq!(phone.row("40").detail, "Column D");
}

/// Somebody can choose another region in the settings of the phone while a file is open.
#[test]
fn numbers_in_a_table_are_written_as_in_the_region_of_the_phone() {
    let mut phone = Phone::new();
    phone.client.use_region("de_DE");
    phone.open_file(&file("costs.xlsx", "xlsx", "mira"));
    let book = json!({"kind": "workbook", "holds": {
        "sheets": [{"name": "Costs", "hidden": false, "cells": true, "columns": [], "rows": [],
            "merged": [], "frozen": [0, 0]}],
        "formats": [{}, {"number": "#,##0.00"}],
        "cells": [{"sheet": 0, "cells": [
            {"at": "A1", "holds": CellContent::Number(0.5)},
            {"at": "B1", "holds": CellContent::Number(1234.5), "format": 1},
        ]}],
    }});
    phone.holds(&serde_json::from_value(book).unwrap(), 1);
    let last = |phone: &mut Phone| phone.spoken().last().unwrap().clone();
    assert_eq!(last(&mut phone), "Row 1, Column A: 0,5, Column B: 1.234,50");
    phone.client.use_region("en-US");
    phone.call(|client, now| client.zone(60, now));
    assert_eq!(last(&mut phone), "Row 1, Column A: 0.5, Column B: 1,234.50");
}

#[test]
fn a_picture_comes_in_its_own_bytes() {
    let mut phone = Phone::new();
    phone.open_file(&file("lake.png", "png", "mira"));
    let what = What::Drive(id("lake"), 4);
    let shown = view(&mut phone.client).shape;
    assert_eq!(shown.picture, Some((phone.account, what.clone())));
    let load = phone.load(&what, 0);
    phone.answer("/v2/query/files.content", json!("/v2/files/content/x"));
    let (ticket, path) = phone.fetched();
    assert_eq!(path, "/v2/files/content/x");
    assert!(phone.client.is_busy());
    phone.bring(ticket, 206, b"png");
    let whole = Part {
        load,
        from: 0,
        bytes: Ok(Bytes(b"png".to_vec())),
        is_last: true,
    };
    assert_eq!(phone.parts(), [whole]);
    assert!(!phone.client.is_busy());
}

/// The screen of a film in Drive, which is larger than two parts.
fn at_a_film() -> (Phone, What) {
    let mut film = file("Lake.mp4", "film", "theo");
    film["size"] = json!(10_000_000);
    let mut phone = Phone::new();
    phone.open_file(&film);
    phone.client.chores();
    (phone, What::Drive(id("Lake"), 4))
}

fn buttons(phone: &mut Phone) -> Vec<String> {
    let buttons = view(&mut phone.client).shape.buttons;
    buttons.into_iter().map(|button| button.label).collect()
}

#[test]
fn a_film_of_drive_plays_while_it_loads() {
    let (mut phone, film) = at_a_film();
    assert_eq!(buttons(&mut phone), ["Play", "Save", "Details"]);
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.text.as_deref(), Some("Video, 10 MB"));
    let load = phone.play_it(&film);
    assert_eq!(status(&mut phone.client), "Loading, 0% of 10 MB");
    assert_eq!(buttons(&mut phone), ["Stop", "Save", "Details"]);
    phone.answer("/v2/query/files.content", json!("/v2/files/content/x"));
    assert_eq!(phone.part_comes(), 0..PART);
    let [part] = &phone.parts()[..] else {
        panic!("not one part")
    };
    assert_eq!((part.load, part.is_last), (load, false));
    // What describes this film stands at its end, so that comes next.
    let came = Came {
        track: None,
        done: PART,
        next: Some(2 * PART),
    };
    phone.came(load, Ok(came));
    assert_eq!(status(&mut phone.client), "Loading, 40% of 10 MB");
    assert_eq!(phone.part_comes(), 2 * PART..10_000_000);
    let track = phone.arrives(load, Some(PART));
    let plays = Some((phone.account, film.clone()));
    assert_eq!(view(&mut phone.client).shape.plays, plays);
    assert_eq!(phone.client.track(), Some(&track));
    assert!(phone.client.may_play());

    // As large as the window it is the same player.
    phone.act(&Action::Watch(phone.account, film.clone()));
    let shape = view(&mut phone.client).shape;
    assert!(shape.is_film && shape.buttons.is_empty() && shape.plays == plays);
    assert!(phone.client.may_play());
    phone.act(&Action::Back);
    // Somebody saves another version. What plays goes on, on the same screen.
    let mut newer = file("Lake.mp4", "film", "theo");
    newer["revision"] = json!(5);
    let news = json!({"file": newer, "conflicts": []});
    phone.hear(snapshot("file:Lake", news));
    assert_eq!(view(&mut phone.client).shape.plays, plays);

    assert_eq!(phone.part_comes(), PART..2 * PART);
    phone.arrives(load, None);
    assert!(phone.client.may_play() && phone.client.track() == Some(&track));
    phone.client.chores();
    // It goes with its screen. All of it was here, so nothing has to be stopped.
    phone.act(&Action::Back);
    assert!(phone.client.track().is_none() && phone.parts().is_empty());
}

#[test]
fn a_film_ends_with_the_right_to_see_the_file() {
    let (mut phone, film) = at_a_film();
    let load = phone.play_it(&film);
    phone.answer("/v2/query/files.content", json!("/v2/files/content/x"));
    phone.part_comes();
    phone.arrives(load, Some(PART));
    phone.client.chores();
    phone.hear(Server::Closed {
        stream: "file:Lake".into(),
        error: own::failure(Code::Denied),
    });
    assert!(phone.client.track().is_none() && !phone.client.may_play());
    let account = phone.account;
    // Whatever waits for the rest of it is let go.
    let chores = phone.client.chores();
    assert!(
        chores.contains(&Chore::Drop { account, load }),
        "{chores:?}"
    );
    assert!(view(&mut phone.client).shape.plays.is_none());
}

#[test]
fn any_other_file_has_a_name_and_can_be_saved() {
    let mut phone = Phone::new();
    let mut tool = file("Tool.exe", "hologram", "theo");
    tool["size"] = json!(2_000);
    let mut about = opened(&tool);
    about["way"] = json!("unsupported");
    about["reason"] = json!("Files of this kind have no preview. Save it to open it.");
    phone.drive(Act::Open(Of::File(id("Tool"))));
    assert!(phone.answer(OPEN, about));
    assert_eq!(phone.title(), "Tool.exe");
    assert_eq!(buttons(&mut phone), ["Save", "Details"]);
    let spoken = phone.spoken().join(" ");
    assert!(spoken.contains("File, 2 kB") && spoken.contains("Save it to open it."));
    // Nothing of it is asked for before that.
    assert!(!sent(&phone.out).iter().any(|(_, to, _)| *to == VIEW));
}

#[test]
fn a_long_text_shows_more_when_someone_asks() {
    let mut phone = Phone::new();
    phone.open_file(&file("log.txt", "text", "theo"));
    let words: String = (0..900).map(|at| format!("line {at}\n")).collect();
    phone.holds(&text(&words), 1);
    let has = |phone: &mut Phone, words: &str| phone.spoken().iter().any(|own| own == words);
    assert!(has(&mut phone, "line 399") && !has(&mut phone, "line 400"));
    phone.press("Show more");
    assert!(has(&mut phone, "line 0") && has(&mut phone, "line 799"));
    phone.press("Show more");
    assert!(has(&mut phone, "line 899") && !has(&mut phone, "Show more"));
}

#[test]
fn someone_is_asked_before_a_picture_takes_its_place_along() {
    const LOAD: u64 = (1 << 62) + 9;
    let mut phone = Phone::new();
    let account = phone.account;
    phone.open_file(&file("lake.jpg", "jpeg", "mira"));
    phone.client.chores();
    let asks = |phone: &mut Phone, can_clean: bool| {
        phone.call(|client, now| client.ask_before_handing(account, LOAD, can_clean, now));
        let shape = view(&mut phone.client).shape;
        let buttons = shape.buttons.into_iter().map(|button| button.label);
        let labels: Vec<String> = buttons.collect();
        // The words differ between an iPhone and Android, and both say the same.
        assert!(shape.title == "Before you share it" || shape.title == "Before you save it");
        labels
    };
    let handed = |phone: &mut Phone, take: Take| {
        let hand = Chore::Hand {
            account,
            load: LOAD,
            take,
        };
        assert_eq!(phone.client.chores(), [hand]);
        assert_eq!(phone.title(), "lake.jpg");
    };
    let labels = asks(&mut phone, true);
    assert!(labels[0].ends_with(" without the place") && labels[1].ends_with(" as it is"));
    assert_eq!((labels.len(), labels[2].as_str()), (3, "Cancel"));
    assert!(phone.client.chores().is_empty());
    phone.press(&labels[0]);
    handed(&mut phone, Take::Clean);

    // It didn't work after all, so that isn't offered again.
    let labels = asks(&mut phone, false);
    assert!(labels.len() == 2 && labels[0].ends_with(" as it is"));
    phone.press(&labels[0]);
    handed(&mut phone, Take::AsItIs);

    // Going away means no.
    asks(&mut phone, true);
    phone.act(&Action::Back);
    handed(&mut phone, Take::Leave);
}

#[test]
fn nobody_waits_for_a_picture_that_was_closed() {
    let mut phone = Phone::new();
    phone.open_file(&file("lake.png", "png", "mira"));
    let load = phone.load(&What::Drive(id("lake"), 4), 0);
    phone.answer("/v2/query/files.content", json!("/v2/files/content/x"));
    let (ticket, _) = phone.fetched();
    let account = phone.account;
    phone.call(|client, now| client.stop(account, load, now));
    assert!(!phone.client.is_busy());
    phone.bring(ticket, 206, b"png");
    assert!(phone.parts().is_empty());
}

#[test]
fn pages_of_a_pdf_are_pictures_that_can_be_heard() {
    let mut phone = Phone::new();
    phone.open_file(&file("huts.pdf", "pdf", "mira"));
    let sizes = json!([[600., 800.], [0., 0.], [800., 600.]]);
    let pages = |url: &str| json!({"sizes": sizes, "url": url});
    phone.answer(PAGES, pages("/v2/files/page/one"));
    let rows = view(&mut phone.client).rows;
    let wide: Vec<Option<(u32, u32)>> = rows
        .iter()
        .filter(|row| row.title.starts_with("Page"))
        .map(|row| row.wide.as_ref().map(|wide| wide.shape))
        .collect();
    assert_eq!(wide, [Some((1000, 1333)), None, Some((1000, 750))]);
    assert_eq!(phone.row("Page 2 of 3").detail, "This page can’t be shown.");

    // On a screen that is 1080 pixels wide.
    let page = phone.row("Page 1 of 3").wide.unwrap();
    let key = page.key(1080);
    assert_eq!((key.what.clone(), key.side), (page.what, 1439));
    let load = phone.load(&key.what, key.side.unsigned_abs());
    let (ticket, path) = phone.fetched();
    assert_eq!(path, "/v2/files/page/one/0/1280");
    // Its address has ended, so there is another one.
    phone.bring(ticket, 404, b"");
    assert!(phone.parts().is_empty());
    phone.answer(PAGES, pages("/v2/files/page/two"));
    let (ticket, path) = phone.fetched();
    assert_eq!(path, "/v2/files/page/two/0/1280");
    phone.bring(ticket, 200, b"webp");
    let parts = phone.parts();
    assert_eq!((parts.len(), parts[0].load), (1, load));
    assert!(parts[0].is_last && parts[0].bytes.is_ok());

    let words = json!({"text": " Two huts are open. ", "boxes": [], "complete": true});
    phone.answer("/v2/files/page-text", words);
    let spoken = "Page 1 of 3, Two huts are open.";
    assert_eq!(phone.row("Page 1 of 3").spoken(), spoken);

    // One by itself, which can be made larger.
    phone.press("Page 1 of 3");
    let shown = view(&mut phone.client).shape;
    assert_eq!(shown.title, "Page 1 of 3");
    assert_eq!(shown.picture, Some((phone.account, key.what)));
}

#[test]
fn a_page_that_never_comes_is_given_up() {
    let mut phone = Phone::new();
    phone.open_file(&file("huts.pdf", "pdf", "mira"));
    let pages = json!({"sizes": [[600., 800.]], "url": "/v2/files/page/one"});
    phone.answer(PAGES, pages.clone());
    let page = phone.row("Page 1 of 1").wide.unwrap();
    phone.load(&page.what, 800);
    for status in [404, 500] {
        let (ticket, _) = phone.fetched();
        phone.bring(ticket, status, b"");
        let mut next = pages.clone();
        next["url"] = "/v2/files/page/two".into();
        phone.answer(PAGES, next);
    }
    let parts = phone.parts();
    assert!(parts.len() == 1 && parts[0].bytes.is_err());
    assert!(!phone.client.is_busy());
}

#[test]
fn a_channel_shows_its_files_also_to_whoever_has_not_joined_it() {
    let mut phone = Phone::new();
    let only = |right| json!(Permissions::of(&[right]).bits().to_string());
    let mut ridge = channel("ridge", "text", 1);
    ridge["joined"] = false.into();
    ridge["permissions"] = only(Permission::ViewChannel);
    // Its members see a private channel in any case, and read its files only with that right.
    let mut secret = channel("secret", "text", 2);
    secret["private"] = true.into();
    secret["permissions"] = only(Permission::ReadHistory);
    phone.hear(snapshot(
        "workspace",
        workspace(&[], &[ridge.clone(), secret]),
    ));
    phone.press("Drive");
    assert!(!titles(&mut phone.client).contains(&"secret".to_owned()));
    phone.press("ridge");
    let can_add = |phone: &mut Phone| {
        let buttons = view(&mut phone.client).shape.buttons;
        buttons.iter().any(|button| button.label == "Add")
    };
    // Adding takes a right of its own, and a channel that is still in use.
    assert!(!can_add(&mut phone));
    ridge["permissions"] = json!(Permissions::ALL.bits().to_string());
    phone.tell("workspace", "channel", ridge.clone());
    assert!(can_add(&mut phone));
    ridge["archived"] = true.into();
    phone.tell("workspace", "channel", ridge);
    assert!(!can_add(&mut phone));
}

/// What the phone keeps, apart from what is this person's own.
fn kept_streams(phone: &Phone) -> BTreeSet<String> {
    let own = BTreeSet::from(["user:mira"]);
    let stores = phone.stores.values();
    stores
        .flat_map(|(store, _)| store.unauthorized("", &own))
        .collect()
}

/// A phone that has read a message and a list of files in this private channel, and a file.
fn with_a_secret() -> Phone {
    let mut phone = Phone::new();
    let may = json!(Permissions::ALL.bits().to_string());
    let [mut general, mut secret] =
        [("general", 0), ("secret", 1)].map(|(name, position)| channel(name, "text", position));
    general["permissions"] = may.clone();
    secret["permissions"] = may;
    secret["private"] = true.into();
    phone.hear(snapshot("workspace", workspace(&[], &[general, secret])));
    phone.act(&Action::OpenChannel(phone.account, id("secret")));
    let window = Window {
        messages: vec![Message {
            channel: id("secret"),
            ..message(1, "theo")
        }],
        older: false,
        newer: false,
    };
    let data = serde_json::to_value(ChannelSnapshot { window, read: 0 }).unwrap();
    phone.hear(snapshot("chat:secret", data));
    phone.drive(Act::Open(Of::List(Place::Channel(id("secret")))));
    let mut plan = file("plan.txt", "text", "theo");
    plan["place"] = json!({"kind": "channel", "id": "secret"});
    phone.hear(snapshot(
        "files:channel:secret",
        page(std::slice::from_ref(&plan)),
    ));
    phone.press("plan.txt");
    phone.answer(OPEN, opened(&plan));
    phone.holds(&text("a secret"), 1);
    phone.pass(5_000);
    phone
}

#[test]
fn whoever_was_removed_while_offline_keeps_nothing() {
    let phone = with_a_secret();
    assert!(!kept_streams(&phone).is_empty());
    let mut phone = phone.again_without_network();
    // The first answer says so, and there is no stream of the workspace that could end.
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(false, &[], false)));
    phone.pass(5_000);
    assert_eq!(kept_streams(&phone), BTreeSet::new());
    let mut phone = phone.again_without_network();
    let shown = format!("{:?}", view(&mut phone.client));
    assert!(!shown.contains("secret") && !shown.contains("Ridgeline"));
}

#[test]
fn a_private_channel_that_was_lost_while_offline_goes_with_all_that_was_in_it() {
    let phone = with_a_secret();
    let of_it = |phone: &Phone| {
        let all = kept_streams(phone).into_iter();
        all.filter(|own| own.contains("secret")).count()
    };
    assert!(of_it(&phone) >= 2, "the messages and the list of files");
    let mut phone = phone.again_without_network();
    assert!(titles(&mut phone.client).contains(&"secret".to_owned()));
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    let mut general = channel("general", "text", 0);
    general["permissions"] = json!(Permissions::ALL.bits().to_string());
    phone.hear(snapshot("workspace", workspace(&[], &[general])));
    // One question about all kept files goes out with each connection.
    assert!(phone.answer("/v2/query/files.readable", json!([])));
    phone.pass(5_000);
    let shown = titles(&mut phone.client);
    assert!(shown.contains(&"general".to_owned()) && !shown.contains(&"secret".to_owned()));
    assert_eq!(of_it(&phone), 0);
    let kept = kept_streams(&phone);
    assert!(!kept.iter().any(|own| own.contains("plan")), "{kept:?}");
}

#[test]
fn the_last_channel_that_was_lost_while_offline_takes_its_files_along() {
    let list = "files:channel:secret";
    let phone = with_a_secret();
    assert!(kept_streams(&phone).contains(list));
    let mut phone = phone.again_without_network();
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    phone.hear(snapshot("workspace", workspace(&[], &[])));
    phone.pass(5_000);
    let kept = kept_streams(&phone);
    assert!(!kept.contains(list), "{kept:?}");
}

#[test]
fn a_file_that_was_read_opens_without_a_connection() {
    let mut phone = Phone::new();
    phone.drive(Act::Open(Of::List(Place::Mine)));
    let plan = file("plan.txt", "text", "mira");
    phone.hear(snapshot(MINE, page(std::slice::from_ref(&plan))));
    phone.press("plan.txt");
    phone.answer(OPEN, opened(&plan));
    phone.holds(&text("one"), 1);
    phone.pass(5_000);

    // The next run finds no server. Someone gets there from the lists of the workspace.
    let mut phone = phone.again_without_network();
    phone.press("Drive");
    phone.press("My files");
    assert_eq!(titles(&mut phone.client), ["plan.txt"]);
    let old = "You’re offline, so this can be old.";
    assert_eq!(status(&mut phone.client), old);
    phone.press("plan.txt");
    let last = phone.spoken().pop().unwrap();
    assert_eq!(
        (last.as_str(), status(&mut phone.client).as_str()),
        ("one", old)
    );
}

#[test]
fn a_file_gets_another_name_that_survives_a_restart() {
    let mut phone = Phone::new();
    let plan = file("plan.txt", "text", "mira");
    phone.about(&plan);
    phone.press("Rename");
    let paper = Paper::Drive(Field::Name(id("plan")));
    let field = phone.sheet(&paper).fields.remove(0);
    assert_eq!(field.fill.unwrap().text, "plan.txt");
    phone.put(&paper, 0, "plan.txt");
    assert!(phone.sheet(&paper).buttons.is_empty());
    phone.put(&paper, 0, " ");
    let sheet = phone.sheet(&paper);
    assert_eq!(sheet.fields[0].state, Some(("Enter a name.".into(), true)));
    assert!(sheet.buttons.is_empty());
    phone.put(&paper, 0, "route.txt");
    phone.is_left();

    // The system ends the app, and it opens at the same place.
    let place = phone.client.place().unwrap();
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    client.resume(place);
    client.shown(true, NOW);
    let saved = Saved {
        accounts: vec![kept("mira")],
        visit: None,
    };
    let out = client.handle(Event::Recalled(Ok(saved)), NOW);
    let stores = phone.stores.into_iter();
    let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
    let mut phone = Phone::before(client, &out, stores.collect());
    phone.settle(out);
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    phone.hear(snapshot("workspace", workspace(&[], &[])));
    phone.answer(OPEN, opened(&plan));
    assert_eq!(phone.title(), "Rename");
    let field = phone.sheet(&paper).fields.remove(0);
    assert_eq!(field.fill.unwrap().text, "route.txt");

    phone.button(&paper, "Save");
    let args = phone.args("files.rename");
    assert_eq!(args, json!({"file": "plan", "name": "route.txt"}));
    // Not a second time while it is on its way.
    assert!(phone.sheet(&paper).buttons.is_empty());
    phone.finish("files.rename", Value::Null);
    assert_eq!(phone.title(), "plan.txt");
}

#[test]
fn a_deleted_file_closes_and_can_be_brought_back() {
    let mut phone = Phone::new();
    let mut plan = file("plan.txt", "text", "mira");
    phone.about(&plan);
    phone.press("Delete");
    assert_eq!(phone.title(), "Delete plan.txt?");
    phone.press("Delete");
    assert_eq!(phone.args("files.delete"), json!({"file": "plan"}));
    phone.finish("files.delete", Value::Null);
    assert_eq!(phone.title(), "Ridgeline");
    assert!(status(&mut phone.client).contains("30 days"));

    plan["deletedAt"] = 200.into();
    phone.drive(Act::Open(Of::List(Place::Deleted)));
    phone.answer("/v2/query/files.list", page(&[plan]));
    phone.press("plan.txt");
    phone.press("Bring back");
    assert_eq!(phone.args("files.undelete"), json!({"file": "plan"}));
}

#[test]
fn whoever_may_only_read_a_file_changes_nothing() {
    let mut phone = Phone::new();
    let mut plan = file("plan.txt", "text", "theo");
    plan["canEdit"] = false.into();
    plan["canManage"] = false.into();
    phone.about(&plan);
    let titles = titles(&mut phone.client);
    for title in ["Rename", "Share", "Move", "Delete"] {
        assert!(!titles.contains(&title.to_owned()), "{title}");
    }
    assert!(titles.contains(&"Versions".to_owned()));
}

#[test]
fn nobody_sees_where_a_picture_was_taken_without_a_question() {
    let mut phone = Phone::new();
    phone.about(&file("lake.png", "png", "mira"));
    let says = json!({"revision": 4, "versions": 5, "current": {"place": true}, "older": {}});
    let ask = |phone: &mut Phone| {
        phone.press("Move");
        phone.press("general");
        assert!(phone.left("files.move").is_empty());
        assert!(phone.answer(TELLS, says.clone()));
        assert_eq!(phone.title(), "Before others can see it");
        view(&mut phone.client).shape.buttons
    };
    let buttons = ask(&mut phone);
    // The two answers, and a way out.
    assert_eq!(buttons.len(), 3);
    assert!(buttons.iter().all(|button| !button.main));

    // Going back means no.
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "lake.png");
    phone.pass(100);
    assert!(phone.left("files.move").is_empty());
    assert_eq!(status(&mut phone.client), "");

    let buttons = ask(&mut phone);
    phone.act(&buttons[1].action);
    let place = json!({"kind": "channel", "id": "general"});
    let args = json!({"file": "lake", "place": place, "looked": 5});
    assert_eq!(phone.args("files.move"), args);
    assert_eq!(phone.title(), "lake.png");
}

#[test]
fn an_older_version_becomes_the_current_one() {
    let mut phone = Phone::new();
    phone.about(&file("plan.txt", "text", "mira"));
    phone.press("Versions");
    let version = |revision: i64, author: &str| {
        json!({"revision": revision, "parents": [], "author": author, "at": revision,
            "size": 3, "kept": true, "lost": false})
    };
    let all = json!([version(2, "theo"), version(4, "mira")]);
    phone.answer("/v2/query/files.history", all);
    assert_eq!(titles(&mut phone.client), ["Current version", "Version"]);
    phone.press("Version");
    let is_old = |(_, to, body): &&(u64, &str, Value)| *to == VIEW && body["revision"] == 2;
    let ticket = sent(&phone.out).iter().find(is_old).unwrap().0;
    let part = json!({"revision": 2, "parts": 1, "content": text("before")});
    phone.call(|client, now| client.handle(reply(ticket, 200, part), now));
    assert_eq!(phone.spoken().pop().unwrap(), "before");
    phone.press("Make it the current version");
    phone.press("Make it current");
    let body = phone.body("/v2/files/restore");
    assert_eq!((&body["base"], &body["revision"]), (&json!(4), &json!(2)));
}

const PLACE: Finding = Finding::Tells(
    Sort::Jpeg,
    Tells {
        place: true,
        camera: true,
    },
);

fn general() -> Goes {
    Goes::New(FilePlace::Channel(id("general")))
}

impl Phone {
    /// The app has made a copy of what someone picked.
    fn hand_over(&mut self, goes: &Goes, name: &str) -> Option<u64> {
        let account = self.account;
        let file = self.client.add_file(account, goes, "File".into())?;
        let picked = Picked {
            source: format!("copy of {name}"),
            name: name.into(),
            mime: "image/jpeg".into(),
            size: 5,
            modified: None,
            dimensions: None,
            thumbnail_size: None,
        };
        self.call(|client, now| client.picked(account, file, picked, now));
        Some(file)
    }

    fn copying(&mut self) -> Vec<Copying> {
        let chores = self.client.chores().into_iter();
        let all = chores.filter_map(|chore| match chore {
            Chore::Copy { what, .. } => Some(what),
            _ => None,
        });
        all.collect()
    }

    fn copied(&mut self, what: Copied) {
        let account = self.account;
        self.call(|client, now| client.copied(account, what, now));
    }

    fn looked(&mut self, file: u64, finding: Finding) {
        self.copied(Copied::Looked { file, finding });
    }

    /// The names of what has begun to go to the server.
    fn started(&mut self) -> Vec<String> {
        let all = self.left("attachments.start").into_iter();
        all.map(|call| call["args"]["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

#[test]
fn a_file_for_oneself_goes_without_a_question() {
    let mut phone = Phone::new();
    // What an earlier run left goes, once the store has said what is needed.
    let kept = Copying::KeepOnly(BTreeSet::new());
    assert_eq!(phone.copying(), [kept]);
    phone.press("Drive");
    phone.client.hints();
    phone.press("Add");
    let mine = Goes::New(FilePlace::Private);
    let wanted = Hint::Files(phone.account, mine.clone(), Way::Any);
    assert_eq!(phone.client.hints(), [wanted]);
    phone.hand_over(&mine, "lake.jpg").unwrap();
    assert!(phone.copying().is_empty());
    assert_eq!(phone.started(), ["lake.jpg"]);

    // The server asks for its only part.
    let start = phone.left("attachments.start").pop().unwrap();
    let started = json!({"id": "u1", "partSize": 4 * 1024 * 1024, "parts": 1});
    phone.done(&start, started);
    let reads = phone.copying();
    let [Copying::Read { read, .. }] = &reads[..] else {
        panic!("one part is read: {reads:?}")
    };
    assert_eq!(read.source, "copy of lake.jpg");
    assert!(phone.client.is_busy());
    let row = phone.row("Adding lake.jpg");
    assert_eq!(row.detail, "Sending, 0% of 5 bytes");
    phone.press("Adding lake.jpg");
    phone.press("lake.jpg");
    phone.press("Pause");
    assert!(phone.spoken()[0].starts_with("Paused"));
    phone.press("Go on");
    phone.press("Don’t add it");
    assert_eq!(status(&mut phone.client), "Everything is there.");
}

#[test]
fn others_see_a_picture_only_after_an_answer() {
    let mut phone = Phone::new();
    phone.copying();
    phone.drive(Act::Open(Of::List(Place::Channel(id("general")))));
    let first = phone.hand_over(&general(), "lake.jpg").unwrap();
    let second = phone.hand_over(&general(), "hut.jpg").unwrap();
    assert_eq!(phone.copying().len(), 2);
    phone.looked(first, PLACE);
    // Together they are one question.
    assert_eq!(phone.title(), "general");
    phone.looked(second, Finding::Nothing);
    assert!(phone.title().starts_with("Before others can see"));
    assert!(phone.started().is_empty());
    let buttons = view(&mut phone.client).shape.buttons;
    assert_eq!(buttons.len(), 3);
    phone.act(&buttons[0].action);
    assert_eq!(phone.title(), "general");
    assert_eq!(phone.started(), ["hut.jpg"]);
    let clean = Copying::Clean {
        account: phone.account,
        file: first,
        source: "copy of lake.jpg".into(),
    };
    assert!(phone.copying().contains(&clean));
    phone.copied(Copied::Cleaned {
        file: first,
        size: Some(4),
    });
    let sizes = phone.left("attachments.start").into_iter();
    let sizes: Vec<_> = sizes.map(|call| call["args"]["size"].clone()).collect();
    assert_eq!(sizes, [5, 4]);
}

#[test]
fn nothing_goes_to_others_before_a_picture_was_looked_at() {
    let mut phone = Phone::new();
    phone.copying();
    let mut lake = file("lake.jpg", "jpeg", "mira");
    lake["place"] = json!({"kind": "channel", "id": "general"});
    phone.about(&lake);
    // A new file in a channel, and the next version of one that is there.
    for (before, goes) in [general(), Goes::Version(id("lake"), 4)].iter().enumerate() {
        let file = phone.hand_over(goes, "hut.jpg").unwrap();
        assert!(matches!(phone.copying()[..], [Copying::Look { .. }]));
        // Reading it takes long.
        for _ in 0..5 {
            phone.pass(2_000);
        }
        assert_eq!(phone.started().len(), before);
        assert_ne!(phone.title(), "Before others can see it");
        // And then it can't be read.
        phone.looked(file, Finding::Unsure);
        assert_eq!(phone.title(), "Before others can see it");
        phone.pass(100);
        assert_eq!(phone.started().len(), before);
        // Only the answer lets it go.
        let buttons = view(&mut phone.client).shape.buttons;
        phone.act(&buttons[0].action);
        assert_eq!(phone.started().len(), before + 1);
    }
}

#[test]
fn whoever_goes_back_from_the_question_adds_nothing() {
    let mut phone = Phone::new();
    phone.copying();
    phone.drive(Act::Open(Of::List(Place::Channel(id("general")))));
    let file = phone.hand_over(&general(), "lake.jpg").unwrap();
    phone.copying();
    phone.looked(file, PLACE);
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "general");
    assert_eq!(status(&mut phone.client), "Nothing was added.");
    assert!(phone.started().is_empty());
    let gone = Copying::Free("copy of lake.jpg".into());
    assert_eq!(phone.copying(), [gone]);
    let rows = view(&mut phone.client).rows;
    assert!(rows.iter().all(|row| !row.title.starts_with("Adding")));
}

#[test]
fn whoever_signs_out_hears_of_files_that_are_not_in_drive_yet() {
    const LOST: &str = "Files that aren’t in Drive yet will be lost.";
    let asks = |phone: &mut Phone| {
        phone.act(&Action::OpenAccount(phone.account));
        let text = own::asks(phone, "Sign out");
        phone.act(&Action::Back);
        text
    };
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let mine = Goes::New(FilePlace::Private);
    phone.hand_over(&mine, "lake.jpg").unwrap();
    assert!(asks(&mut phone).starts_with(LOST));
    // With something else beside it, both are meant.
    phone.write("Half a thought");
    assert!(asks(&mut phone).starts_with("Whatever you haven’t sent or saved"));

    // A file that waits for an answer is lost too.
    let mut phone = Phone::new();
    let file = phone.hand_over(&general(), "lake.jpg").unwrap();
    let finding = PLACE;
    phone.copied(Copied::Looked { file, finding });
    assert_eq!(phone.title(), "Before others can see it");
    phone.act(&Action::OpenAccount(phone.account));
    assert!(own::asks(&mut phone, "Sign out").starts_with(LOST));
}

#[test]
fn only_so_many_files_come_at_once_and_a_version_is_one_file() {
    let mut phone = Phone::new();
    phone.copying();
    let account = phone.account;
    let goes = Goes::New(FilePlace::Private);
    let add = |phone: &mut Phone| phone.client.add_file(account, &goes, "File".into());
    for _ in 0..MOST_AT_ONCE {
        assert!(add(&mut phone).is_some());
    }
    assert_eq!(phone.client.notice, None);
    assert_eq!(add(&mut phone), None);
    let said = phone.client.notice.take().unwrap();
    assert!(said.starts_with("You can add 50 files at once."), "{said}");

    let version = Goes::Version(id("lake"), 4);
    assert!(phone.client.takes_together(&version, 1));
    assert!(phone.client.takes_together(&goes, 2));
    assert_eq!(phone.client.notice, None);
    assert!(!phone.client.takes_together(&version, 2));
    let said = phone.client.notice.take().unwrap();
    assert!(said.starts_with("Choose only one file"), "{said}");
}

/// Someone picked it as a file. Others may not be able to show it, but it is the original.
#[test]
fn a_photo_of_a_phone_keeps_its_name_and_its_kind_in_drive() {
    const SIZE: u64 = 9 * 1024 * 1024;
    let mut phone = Phone::new();
    phone.copying();
    phone.open_file(&file("lake.heic", "other", "mira"));
    let goes = [Goes::New(FilePlace::Private), Goes::Version(id("lake"), 4)];
    for (at, goes) in goes.iter().enumerate() {
        let account = phone.account;
        let own = phone.client.add_file(account, goes, "File".into()).unwrap();
        // Which is what tells the app to make nothing else of it.
        assert!(crate::chores::is_original(own));
        let picked = Picked {
            source: "copy".into(),
            name: "IMG_0001.HEIC".into(),
            mime: "image/heic".into(),
            size: SIZE,
            modified: None,
            dimensions: None,
            thumbnail_size: None,
        };
        phone.call(|client, now| client.picked(account, own, picked, now));
        let starts = phone.left("attachments.start");
        assert_eq!(starts.len(), at + 1);
        let args = &starts[at]["args"];
        let sent = (&args["name"], &args["mime"], &args["size"]);
        let wanted = (json!("IMG_0001.HEIC"), json!("image/heic"), json!(SIZE));
        assert_eq!(sent, (&wanted.0, &wanted.1, &wanted.2));
    }
}

#[test]
fn a_file_has_one_next_version_at_a_time() {
    let mut phone = Phone::new();
    phone.copying();
    phone.about(&file("lake.jpg", "jpeg", "mira"));
    phone.client.hints();
    phone.press("Add a new version");
    let goes = Goes::Version(id("lake"), 4);
    let wanted = Hint::Files(phone.account, goes.clone(), Way::Any);
    assert_eq!(phone.client.hints(), [wanted]);
    let account = phone.account;
    let file = phone
        .client
        .add_file(account, &goes, "File".into())
        .unwrap();
    assert_eq!(phone.client.add_file(account, &goes, "File".into()), None);
    phone.call(|client, now| client.lost(account, file, Lost::Unreadable, now));
    assert!(status(&mut phone.client).contains("can’t read"));
    // After that there is room for another try.
    phone.hand_over(&goes, "new.jpg").unwrap();
    assert_eq!(phone.started(), ["new.jpg"]);
}

const DIRECTORY: &str = "/v2/query/people.directory";

impl Phone {
    /// At the people who may use Mira's plan. Mal calls themselves what Theo is called.
    fn sharing_plan(&mut self) -> Value {
        let plan = file("plan.txt", "text", "mira");
        self.about(&plan);
        self.press("Share");
        let everybody = [
            person("mal", "Mal Lory", Some("Theo Park")),
            person("theo", "Theo Park", None),
            person("tess", "Theo Parker", None),
        ];
        assert!(self.answer(DIRECTORY, json!({"items": everybody, "next": null})));
        plan
    }

    /// Each with what is said about them.
    fn sharers(&mut self) -> Vec<(String, String)> {
        let rows = view(&mut self.client).rows.into_iter();
        rows.map(|row| (row.title, row.detail)).collect()
    }

    /// What this person may do from now on. The rows say who is who.
    fn lets(&mut self, name: &str, detail: &str, may: &str) {
        let rows = view(&mut self.client).rows;
        let mut own = rows
            .into_iter()
            .filter(|row| row.title == name && row.detail == detail);
        let tap = own.next().unwrap().tap.unwrap().0;
        assert!(own.next().is_none(), "two are “{name}, {detail}”");
        self.act(&tap);
        assert_eq!(self.title(), name);
        self.press(may);
    }

    /// The server has taken the change, and says who has the file now.
    fn shared(&mut self, plan: &mut Value, people: Value) {
        self.finish("files.share", Value::Null);
        plan["people"] = people;
        assert!(self.answer(OPEN, opened(plan)));
    }
}

#[test]
fn a_file_goes_to_the_right_one_of_two_who_are_called_the_same() {
    let mut phone = Phone::new();
    let mut plan = phone.sharing_plan();
    let row = |name: &str, detail: &str| (name.to_owned(), detail.to_owned());
    let nobody = [
        row("Theo Park", "Account name: Mal Lory"),
        row("Theo Park", ""),
        row("Theo Parker", ""),
    ];
    assert_eq!(phone.sharers(), nobody);
    // Nothing is sent before someone has said what they may do.
    phone.lets("Theo Park", "", "Can read");
    let theo = json!({"user": "theo", "edit": false});
    let args = json!({"file": "plan", "seen": [], "people": [theo]});
    assert_eq!(phone.args("files.share"), args);

    // A second change would name everybody without the first one.
    phone.lets("Theo Parker", "", "Can edit");
    assert_eq!(phone.left("files.share").len(), 1);
    assert!(status(&mut phone.client).contains("still on its way"));

    // Once the server has taken it, the next change knows of it, also before the file says so.
    phone.finish("files.share", Value::Null);
    assert_eq!(phone.sharers()[0], row("Theo Park", "Can read"));
    phone.lets("Theo Parker", "", "Can edit");
    let tess = json!({"user": "tess", "edit": true});
    let args = json!({"file": "plan", "seen": [theo], "people": [theo, tess]});
    assert_eq!(phone.args("files.share"), args);
    phone.shared(&mut plan, json!([theo, tess]));
    let both = [
        row("Theo Park", "Can read"),
        row("Theo Parker", "Can edit"),
        row("Theo Park", "Account name: Mal Lory"),
    ];
    assert_eq!(phone.sharers(), both);
}

#[test]
fn a_file_is_taken_back_from_one_and_stays_with_the_other() {
    let mut phone = Phone::new();
    let mut plan = file("plan.txt", "text", "mira");
    let (theo, tess) = (
        json!({"user": "theo", "edit": true}),
        json!({"user": "tess", "edit": false}),
    );
    plan["people"] = json!([theo, tess]);
    phone.about(&plan);
    assert_eq!(phone.row("Share").detail, "With 2 people by name");
    phone.press("Share");
    let people = [
        person("theo", "Theo Park", None),
        person("tess", "Theo Parker", None),
    ];
    assert!(phone.answer(DIRECTORY, json!({"items": people, "next": null})));
    phone.answer("/v2/query/people.by_id", json!(people));
    // The same again changes nothing, whoever is first in the list.
    phone.lets("Theo Parker", "Can read", "Can read");
    phone.lets("Theo Park", "Can edit", "Can edit");
    assert!(phone.left("files.share").is_empty());
    phone.lets("Theo Park", "Can edit", "No access by name");
    // With the list that it was made of: the server refuses it if that is an old one.
    let args = json!({"file": "plan", "seen": [theo, tess], "people": [tess]});
    assert_eq!(phone.args("files.share"), args);
    phone.shared(&mut plan, json!([tess]));
    let left: Vec<_> = phone.sharers();
    assert_eq!(left[0], ("Theo Parker".to_owned(), "Can read".to_owned()));
    assert_eq!(left[1], ("Theo Park".to_owned(), String::new()));
}

#[test]
fn a_refused_share_is_said_and_nobody_seems_to_have_the_file() {
    let mut phone = Phone::new();
    phone.sharing_plan();
    let before = phone.sharers();
    phone.lets("Theo Parker", "", "Can edit");
    phone.refuse("files.share", Code::Denied);
    assert_eq!(
        status(&mut phone.client),
        own::failure(Code::Denied).message
    );
    assert_eq!(phone.sharers(), before);
    // Another try begins with who really has it.
    phone.lets("Theo Park", "", "Can read");
    let theo = json!({"user": "theo", "edit": false});
    let args = json!({"file": "plan", "seen": [], "people": [theo]});
    assert_eq!(phone.args("files.share"), args);
}

#[test]
fn files_are_missing_only_once_the_phone_has_looked() {
    let missing = "You’re offline, and this isn’t here yet.";
    let mut phone = Phone::new();
    phone.cut();
    for pane in [Of::List(Place::Mine), Of::File(id("plan"))] {
        let open = Action::Drive(phone.account, Act::Open(pane));
        assert_eq!(phone.says(&open), ["Loading…", missing]);
    }
}
