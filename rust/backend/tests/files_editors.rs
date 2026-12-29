//! Editing files on the server, from a client's request through a worker process of the
//! real program to the history. The bucket is in memory.
mod bucket;
#[cfg(unix)]
#[path = "files_editors/pages.rs"]
mod pages;
mod support;
#[path = "files_editors/tells.rs"]
mod tells;

use aulora_api::{
    Code, Failure, Id,
    access::{Permission, Permissions},
    attachments::{Finish, PART, Place, Start, Variant, part},
    documents::{
        Block, CellContent, CellResult, Content, Edits, GridEdit, Mark, PictureEdit, Point,
        SheetEdit, SlideEdit, TextEdit, WordEdit,
    },
    files::{
        Action, Create, Decision, Edit, Edited, FilePlace, Format, New, Once, Resolve, Save, Saved,
        Side, View, Viewed,
    },
};
use aulora_backend::{WorkerHealth, examine_workers, execute, modules};
use bucket::Bucket;
use sqlx::AssertSqlSafe;
use std::sync::Arc;
use support::{Fixture, call, server_with};

const AULORA: &str = env!("CARGO_BIN_EXE_aulora");
/// Two pixels side by side, a red one and a blue one.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x01\x08\x02\0\0\0\x7b\x40\xe8\
    \xdd\0\0\0\x12IDAT\x78\x01\x01\x07\0\xf8\xff\0\xff\0\0\0\0\xff\x07\0\x01\xff\x55\x36\xba\xc7\
    \0\0\0\0IEND\xae\x42\x60\x82";

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn file(n: u32) -> Id {
    id(&format!("{n:032x}"))
}

/// `mira` and `theo` are members and share the channel `open`.
struct World {
    server: Fixture,
    http: reqwest::Client,
}

async fn world(env: &[(&str, &str)]) -> Option<World> {
    let bucket = Arc::new(Bucket::default());
    let server = server_with(modules(), |settings| {
        bucket.install(settings);
        settings.env = settings.env.with("DOCUMENT_WORKER", AULORA);
        for (name, value) in env {
            settings.env = settings.env.with(name, value);
        }
    })
    .await?;
    for name in ["owner", "mira", "theo"] {
        server.sign_in(name).await;
    }
    let world = World {
        server,
        http: reqwest::Client::new(),
    };
    let everyone = Permissions::of(&[
        Permission::ViewChannel,
        Permission::ReadHistory,
        Permission::SendMessages,
        Permission::AttachFiles,
    ])
    .bits();
    let sql = format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions)
            VALUES ('everyone', 'everyone', 0, {everyone});
         INSERT INTO members (user_id, owner, joined_at) VALUES
            ('owner', true, 1), ('mira', false, 2), ('theo', false, 3);
         INSERT INTO channels (id, kind, name, private, created_at)
            VALUES ('open', 'text', '', false, 1);"
    );
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(world.server.state.pool())
        .await
        .unwrap();
    Some(world)
}

impl World {
    async fn post(&self, user: &str, path: &str, body: Vec<u8>) -> (bool, Vec<u8>) {
        let (_, token) = self.server.sign_in(user).await;
        let url = format!("http://{}{path}", self.server.address);
        let sent = self.http.post(url).bearer_auth(token).body(body);
        let sent = sent.header("content-type", "application/json");
        let answer = sent.send().await.unwrap();
        let ok = answer.status().is_success();
        (ok, answer.bytes().await.unwrap().to_vec())
    }

    async fn act<A: Action>(&self, user: &str, action: &A) -> Result<A::Output, Failure> {
        let body = serde_json::to_vec(action).unwrap();
        let (ok, body) = self.post(user, A::PATH, body).await;
        if ok {
            Ok(serde_json::from_slice(&body).unwrap())
        } else {
            Err(serde_json::from_slice(&body).unwrap())
        }
    }

    fn once(&self, save: &str) -> Once {
        Once {
            save: id(save),
            epoch: self.server.now(),
        }
    }

    fn new_file(&self, n: u32, name: &str, format: Format) -> New {
        New {
            file: file(n),
            once: self.once("new"),
            name: name.into(),
            format,
            place: FilePlace::Channel(id("open")),
            people: Vec::new(),
        }
    }

    fn change(&self, n: u32, save: &str, base: i64, edits: Edits) -> Edit {
        Edit {
            file: file(n),
            once: self.once(save),
            base,
            edits,
            beside: false,
        }
    }

    /// Edits that have to come to a version, and what that is.
    async fn edit(&self, user: &str, n: u32, save: &str, base: i64, edits: Edits) -> Saved {
        let edit = self.change(n, save, base, edits);
        saved(self.act(user, &edit).await.unwrap()).0
    }

    async fn part(
        &self,
        user: &str,
        n: u32,
        revision: i64,
        part: usize,
    ) -> Result<Viewed, Failure> {
        let view = View {
            file: file(n),
            revision,
            part,
        };
        self.act(user, &view).await
    }

    /// All parts together.
    async fn view(&self, user: &str, n: u32, revision: i64) -> Content {
        let first = self.part(user, n, revision, 0).await.unwrap();
        let mut all = first.content;
        for part in 1..first.parts {
            let next = self.part(user, n, revision, part).await.unwrap();
            assert_eq!((next.revision, next.parts), (revision, first.parts));
            assert!(all.join(next.content));
        }
        all
    }

    async fn paragraphs(&self, n: u32, revision: i64) -> Vec<String> {
        let Content::Word(word) = self.view("mira", n, revision).await else {
            panic!("not Word");
        };
        let each = word.blocks.into_iter().filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph.text),
            _ => None,
        });
        each.collect()
    }

    /// A document in the channel with these paragraphs.
    async fn document(&self, n: u32, texts: &[&str]) -> Saved {
        let new = self.new_file(n, "Plan.docx", Format::Docx);
        let made = self.act("mira", &new).await.unwrap();
        let mut steps = Vec::new();
        for (at, text) in texts.iter().enumerate() {
            steps.push(typing(at, "", text));
            if at + 1 < texts.len() {
                steps.push(WordEdit::SplitParagraph {
                    paragraph: at,
                    seen: (*text).into(),
                    at: text.chars().count(),
                });
            }
        }
        self.edit("mira", n, "fill", made.head, Edits::Word(steps))
            .await
    }

    async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM file_revisions")
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }

    async fn run<C: aulora_api::Command>(&self, user: &str, command: C) -> C::Output {
        let (caller, _) = self.server.sign_in(user).await;
        let op = format!("op-{}", rand::random::<u64>());
        let call = call(&op, self.server.now(), &command);
        let output = execute(&self.server.state, &caller, &call).await.unwrap();
        serde_json::from_value(output).unwrap()
    }

    /// Why the server doesn't do it.
    async fn refused<C: aulora_api::Command>(&self, user: &str, command: C) -> Failure {
        let (caller, _) = self.server.sign_in(user).await;
        let op = format!("op-{}", rand::random::<u64>());
        let call = call(&op, self.server.now(), &command);
        let refused = execute(&self.server.state, &caller, &call).await;
        refused.unwrap_err().into_failure()
    }

    async fn upload(&self, user: &str, bytes: &[u8]) -> Id {
        self.upload_to(user, Place::Own, bytes).await
    }

    async fn upload_to(&self, user: &str, place: Place, bytes: &[u8]) -> Id {
        let start = Start {
            place,
            name: "upload".into(),
            mime: "application/octet-stream".into(),
            size: bytes.len() as u64,
            dimensions: None,
            blurhash: None,
            thumbnail_size: None,
        };
        let started = self.run(user, start).await;
        let (_, token) = self.server.sign_in(user).await;
        let token = token.as_str();
        for (index, bytes) in bytes.chunks(PART as usize).enumerate() {
            let path = part(&started.id, Variant::Original, index as u32);
            let url = format!("http://{}{path}", self.server.address);
            let sent = self.http.put(url).bearer_auth(token);
            let sent = sent.body(bytes.to_vec());
            assert!(sent.send().await.unwrap().status().is_success());
        }
        self.run(user, Finish { id: started.id }).await
    }

    /// A version that a client has written itself.
    async fn save(&self, user: &str, n: u32, save: &str, base: i64, bytes: &[u8]) -> Saved {
        let save = Save {
            file: file(n),
            once: self.once(save),
            base,
            upload: self.upload(user, bytes).await,
        };
        self.act(user, &save).await.unwrap()
    }

    /// A text as it is, with its line ends.
    async fn text(&self, n: u32, revision: i64) -> String {
        let Content::Text(text) = self.view("mira", n, revision).await else {
            panic!("not a text");
        };
        text.text.concat()
    }

    /// The current version, and how many decisions the file waits for.
    async fn stands(&self, n: u32) -> (i64, i64) {
        sqlx::query_as(
            "SELECT revision_id, (SELECT count(*) FROM file_conflicts c
               WHERE c.file_id = h.file_id AND c.resolved_by IS NULL)
             FROM file_heads h WHERE file_id = $1",
        )
        .bind(file(n).as_str())
        .fetch_one(self.server.state.pool())
        .await
        .unwrap()
    }

    /// A file of these bytes in the channel.
    async fn create(&self, n: u32, name: &str, format: Format, bytes: &[u8]) -> Saved {
        let create = Create {
            file: file(n),
            once: self.once("new"),
            name: name.into(),
            format,
            place: FilePlace::Channel(id("open")),
            people: Vec::new(),
            upload: self.upload("mira", bytes).await,
        };
        self.act("mira", &create).await.unwrap()
    }
}

fn saved(edited: Edited) -> (Saved, bool) {
    let Edited::Saved { saved, merged, .. } = edited else {
        panic!("{edited:?}");
    };
    (saved, merged)
}

/// Puts `new` in the place of a whole paragraph.
fn typing(paragraph: usize, seen: &str, new: &str) -> WordEdit {
    WordEdit::Type {
        paragraph,
        seen: seen.into(),
        start: 0,
        end: seen.chars().count(),
        new: new.into(),
    }
}

fn set(cell: &str, seen: CellContent, content: CellContent) -> SheetEdit {
    SheetEdit::Set {
        sheet: "Sheet1".into(),
        cell: cell.into(),
        seen,
        content,
        number: None,
    }
}

fn number(n: f64) -> CellContent {
    CellContent::Number(n)
}

fn insert(text: &str) -> Edits {
    Edits::Text(vec![TextEdit {
        start: 0,
        end: 0,
        seen: String::new(),
        new: text.into(),
    }])
}

/// A client has compared both, and says with which one the new version begins and what goes over it.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_is_made_of_both_by_the_server_s_own_editor() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let old = b"one\r\ntwo\r\nthree\r\n";
    let made = world.create(1, "Plan.txt", Format::Text, old).await;
    let (hers, theirs) = (b"ONE\r\ntwo\r\nthree\r\n", b"one\r\ntwo\r\nTHREE\r\n");
    let first = world.save("mira", 1, "a", made.head, hers).await;
    let stale = world.save("theo", 1, "b", made.head, theirs).await;
    let step = |start: usize, seen: &str, new: &str| {
        Edits::Text(vec![TextEdit {
            start,
            end: start + seen.len(),
            seen: seen.into(),
            new: new.into(),
        }])
    };
    let both = |save: &str, head: i64, side: Side, edits: Edits| Resolve {
        file: file(1),
        once: world.once(save),
        conflict: stale.conflict.unwrap(),
        head,
        tip: stale.revision,
        decision: Decision::Edited { side, edits },
    };
    let third = || step(10, "three\r\n", "THREE\n");
    // Steps that don't fit change nothing, and neither does who may not change the file.
    let wrong = both("wrong", first.head, Side::Current, step(10, "seven", "x"));
    let refused = world.act("mira", &wrong).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    // The editor says so. Without one, every step would be refused.
    assert!(!refused.message.contains("damaged"), "{refused:?}");
    let right = both("both", first.head, Side::Current, third());
    assert!(world.act("stranger", &right).await.is_err());
    assert_eq!(world.stands(1).await, (first.head, 1));

    // Somebody has added a version meanwhile. It isn't written over.
    let longer = b"ONE\r\ntwo\r\nthree\r\nfour\r\n";
    let newer = world.save("theo", 1, "c", first.head, longer).await;
    let late = world.act("mira", &right).await.unwrap_err();
    assert_eq!(late.code, Code::Conflict, "{late:?}");
    assert_eq!(world.stands(1).await, (newer.head, 1));

    // The new version begins with the current one, so the line stays.
    let right = both("again", newer.head, Side::Current, third());
    let done = world.act("mira", &right).await.unwrap();
    assert_eq!((done.head, done.conflict), (done.revision, None));
    let text = world.text(1, done.head).await;
    assert_eq!(text, "ONE\r\ntwo\r\nTHREE\r\nfour\r\n");
    assert_eq!(world.stands(1).await, (done.head, 0));
    // The answer was lost. Nothing is made twice, and the same name asks for nothing else.
    assert_eq!(world.act("mira", &right).await.unwrap(), done);
    let other = both("again", newer.head, Side::Other, step(0, "one", "ONE"));
    assert!(world.act("mira", &other).await.is_err());
    assert_eq!(world.stands(1).await, (done.head, 0));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_file_is_made_shown_and_changed() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let title = SlideEdit::Type {
        slide: 0,
        text: 0,
        paragraph: 0,
        seen: String::new(),
        start: 0,
        end: 0,
        new: "Plan".into(),
    };
    let comment = Mark::Comment {
        page: 0,
        at: Point { x: 100.0, y: 100.0 },
        text: "Plan".into(),
        color: [1.0, 0.8, 0.0],
        name: "c1".into(),
    };
    let row = GridEdit::InsertRow {
        row: 0,
        values: vec!["Plan".into(), "1,5".into()],
    };
    let cases = [
        (
            "a.docx",
            Format::Docx,
            Edits::Word(vec![typing(0, "", "Plan")]),
        ),
        (
            "a.xlsx",
            Format::Xlsx,
            Edits::Workbook(vec![set(
                "B2",
                CellContent::Empty,
                CellContent::Text("Plan".into()),
            )]),
        ),
        ("a.pptx", Format::Pptx, Edits::Deck(vec![title])),
        ("a.pdf", Format::Pdf, Edits::Pdf(vec![comment])),
        ("a.md", Format::Text, insert("# Plan\n")),
        ("a.csv", Format::Text, Edits::Grid(vec![row])),
    ];
    for (n, (name, format, edits)) in (1..).zip(cases) {
        let new = world.new_file(n, name, format);
        let made = world.act("mira", &new).await.unwrap();
        // The answer was lost, and it is asked again.
        assert_eq!(world.act("mira", &new).await.unwrap(), made);
        let before = world.view("theo", n, made.head).await;
        assert!(!format!("{before:?}").contains("Plan"), "{name}");
        let done = world.edit("theo", n, "e", made.head, edits).await;
        assert_eq!((done.head, done.conflict), (done.revision, None), "{name}");
        let after = world.view("mira", n, done.head).await;
        assert!(format!("{after:?}").contains("Plan"), "{name}");
        // The version before is still what it was.
        assert_eq!(world.view("mira", n, made.head).await, before, "{name}");
    }
    let none = world.new_file(20, "a.png", Format::Png);
    let refused = world.act("mira", &none).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);

    let made = world.create(21, "a.png", Format::Png, PNG).await;
    let turn = Edits::Picture(vec![PictureEdit::RotateRight]);
    let done = world.edit("mira", 21, "e", made.head, turn).await;
    let Content::Picture(picture) = world.view("theo", 21, done.head).await else {
        panic!("not a picture");
    };
    assert_eq!((picture.width, picture.height), (1, 2));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_at_once_keep_what_both_typed() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let base = world.document(1, &["one", "two", "three"]).await.head;
    let change = |save: &str, base, step| world.change(1, save, base, Edits::Word(vec![step]));

    // Each in a paragraph of their own: both are in the newest version.
    let mira = change("m1", base, typing(0, "one", "eins"));
    let theo = change("t1", base, typing(2, "three", "drei"));
    let (a, b) = tokio::join!(world.act("mira", &mira), world.act("theo", &theo));
    let ((a, a_merged), (b, b_merged)) = (saved(a.unwrap()), saved(b.unwrap()));
    assert_ne!(a_merged, b_merged, "one of them was second");
    let head = if a_merged { a.head } else { b.head };
    assert_eq!((a.conflict, b.conflict), (None, None));
    assert_eq!(world.paragraphs(1, head).await, ["eins", "two", "drei"]);

    // Both in the same one: the second is told, and nothing of theirs is written down.
    let mira = change("m2", head, typing(1, "two", "zwei"));
    let theo = change("t2", head, typing(1, "two", "deux"));
    let before = world.count().await;
    let (a, b) = tokio::join!(world.act("mira", &mira), world.act("theo", &theo));
    assert_eq!(world.count().await, before + 1);
    let mut both = [("mira", mira, a.unwrap()), ("theo", theo, b.unwrap())];
    both.sort_by_key(|(_, _, answer)| matches!(answer, Edited::Moved { .. }));
    let [(_, _, first), (loser, mut again, second)] = both;
    let first = saved(first).0;
    let Edited::Moved { head, why } = second else {
        panic!("{second:?}");
    };
    assert_eq!(head, first.head);
    assert!(why.contains("somebody changed"), "{why}");

    // The client still has it and keeps it beside the other.
    again.beside = true;
    let (beside, _) = saved(world.act(loser, &again).await.unwrap());
    assert_eq!(beside.head, head);
    assert!(beside.conflict.is_some());
    let mut kept = [
        world.paragraphs(1, head).await[1].clone(),
        world.paragraphs(1, beside.revision).await[1].clone(),
    ];
    kept.sort();
    assert_eq!(kept, ["deux", "zwei"]);

    // The same request twice at once, as after a lost connection, is one version.
    let more = change("m3", head, typing(0, "eins", "1"));
    let (a, b) = tokio::join!(world.act("mira", &more), world.act("mira", &more));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(world.count().await, before + 3);
    world.server.close().await;
}

/// A PDF of one page with this line. Whatever it says, its objects and its size are the same.
fn printed(words: &str) -> Vec<u8> {
    let content = format!("BT /F 14 Tf 50 700 Td ({words}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
         /Resources << /Font << /F 5 0 R >> >> >>"
            .to_owned(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut made = String::from("%PDF-1.7\n");
    let mut entries = String::from("0000000000 65535 f \n");
    for (number, object) in (1..).zip(&objects) {
        entries += &format!("{:010} 00000 n \n", made.len());
        made += &format!("{number} 0 obj\n{object}\nendobj\n");
    }
    let start = made.len();
    made += &format!(
        "xref\n0 6\n{entries}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
    );
    made.into_bytes()
}

/// Theo saves first, and then Mira what she began on the version before. Each time her change
/// would still fit by its place and its text, and would mean something else.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_would_mean_something_else_now_is_not_saved() {
    let Some(world) = world(&[]).await else {
        return;
    };
    // `None` for a version that Theo's own program has made.
    let late = async |n: u32, start: i64, theirs: Option<Edits>, mine: Edits| {
        let head = match theirs {
            Some(theirs) => world.edit("theo", n, "theirs", start, theirs).await.head,
            None => world.stands(n).await.0,
        };
        let before = world.count().await;
        let edit = world.change(n, "mine", start, mine);
        let answer = world.act("mira", &edit).await.unwrap();
        let Edited::Moved { head: now, why } = answer else {
            panic!("{n}: {answer:?}");
        };
        assert_eq!((now, world.count().await), (head, before), "{n}");
        why
    };
    let fresh = async |n: u32, name: &str, format: Format, steps: Edits| {
        let new = world.new_file(n, name, format);
        let made = world.act("mira", &new).await.unwrap();
        world.edit("mira", n, "fill", made.head, steps).await.head
    };

    // A formula for a sheet whose rows have shifted.
    let costs = |cell: &str, content| SheetEdit::Set {
        sheet: "Costs".into(),
        cell: cell.into(),
        seen: CellContent::Empty,
        content,
        number: None,
    };
    let steps = vec![
        SheetEdit::AddSheet {
            name: "Costs".into(),
            at: 1,
        },
        costs("A7", CellContent::Text("Rent".into())),
        costs("B7", number(900.0)),
    ];
    let base = fresh(1, "a.xlsx", Format::Xlsx, Edits::Workbook(steps)).await;
    let rows = SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: "5:6".into(),
    };
    let formula = CellContent::Formula("Costs!B7*5".into());
    let mine = Edits::Workbook(vec![set("A1", CellContent::Empty, formula)]);
    let why = late(1, base, Some(Edits::Workbook(vec![rows])), mine).await;
    assert!(why.contains("the formula"), "{why}");

    // An empty cell of a table that has got another column in front of it.
    let base = world.document(2, &["t"]).await.head;
    let steps = vec![
        WordEdit::InsertTable {
            paragraph: 0,
            seen: "t".into(),
            rows: 2,
            columns: 2,
        },
        typing(1, "", "Alice"),
        typing(3, "", "Bob"),
    ];
    let base = world.edit("mira", 2, "table", base, Edits::Word(steps));
    let base = base.await.head;
    let column = WordEdit::InsertColumn {
        table: 0,
        seen: 2,
        column: 1,
    };
    let theirs = Some(Edits::Word(vec![column]));
    let mine = Edits::Word(vec![typing(2, "", "5")]);
    let why = late(2, base, theirs, mine).await;
    assert!(why.contains("that paragraph"), "{why}");

    // Another address for the same link.
    let link = |target: &str| {
        Edits::Word(vec![WordEdit::Link {
            paragraph: 0,
            seen: "Budget".into(),
            start: 0,
            end: 6,
            target: target.into(),
        }])
    };
    let base = world.document(3, &["Budget"]).await.head;
    let first = link("https://example.org/old");
    let base = world.edit("mira", 3, "link", base, first).await.head;
    let theirs = Some(link("https://example.org/new"));
    let why = late(3, base, theirs, link("https://example.org/mine")).await;
    assert!(why.contains("that link"), "{why}");

    // A column for rows that somebody hasn't seen.
    let table = b"Name,Amount\na,1\nb,2\n";
    let base = world.create(4, "a.csv", Format::Text, table).await.head;
    let row = GridEdit::InsertRow {
        row: 2,
        values: vec!["new".into(), "3".into()],
    };
    let mine = Edits::Grid(vec![GridEdit::InsertColumn { column: 1 }]);
    let why = late(4, base, Some(Edits::Grid(vec![row])), mine).await;
    assert!(why.contains("other rows"), "{why}");

    // A mark on a page that says something else.
    let first = printed("Pay 10 on Monday");
    let base = world.create(5, "a.pdf", Format::Pdf, &first).await.head;
    let revised = printed("Pay 99 on Sunday");
    world.save("theo", 5, "theirs", base, &revised).await;
    let mine = Edits::Pdf(vec![Mark::Comment {
        page: 0,
        at: Point { x: 60.0, y: 700.0 },
        text: "Too much".into(),
        color: [1.0, 0.8, 0.0],
        name: "mine".into(),
    }]);
    let why = late(5, base, None, mine).await;
    assert!(why.contains("that page"), "{why}");

    // The second of two slides that look the same goes to that one, wherever it is now.
    let copy = |seen| Edits::Deck(vec![SlideEdit::DuplicateSlide { seen, slide: 0 }]);
    let base = fresh(6, "a.pptx", Format::Pptx, copy(1)).await;
    world.edit("theo", 6, "theirs", base, copy(2)).await;
    let write = SlideEdit::Type {
        slide: 1,
        text: 0,
        paragraph: 0,
        seen: String::new(),
        start: 0,
        end: 0,
        new: "Second".into(),
    };
    let done = world.edit("mira", 6, "mine", base, Edits::Deck(vec![write]));
    let Content::Deck(deck) = world.view("mira", 6, done.await.head).await else {
        panic!("not a deck");
    };
    let titles = deck
        .slides
        .iter()
        .map(|slide| &slide.shapes[0].paragraphs[0].text);
    assert_eq!(titles.collect::<Vec<_>>(), ["", "", "Second"]);
    world.server.close().await;
}

/// The server refused a formula that would read other cells, and it doesn't get in by way of a
/// decision between the two versions either.
#[tokio::test(flavor = "multi_thread")]
async fn a_decision_between_two_versions_brings_no_formula_that_reads_other_cells() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let new = world.new_file(1, "a.xlsx", Format::Xlsx);
    let made = world.act("mira", &new).await.unwrap();
    let steps = vec![
        SheetEdit::AddSheet {
            name: "Costs".into(),
            at: 1,
        },
        SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "B7".into(),
            seen: CellContent::Empty,
            content: number(900.0),
            number: None,
        },
    ];
    let fill = Edits::Workbook(steps);
    let base = world.edit("mira", 1, "fill", made.head, fill).await.head;
    let rows = SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: "5:6".into(),
    };
    let rows = Edits::Workbook(vec![rows]);
    let head = world.edit("theo", 1, "rows", base, rows).await.head;
    let formula = CellContent::Formula("Costs!B7*5".into());
    let formula = set("C3", CellContent::Empty, formula);
    let mut mine = world.change(1, "mine", base, Edits::Workbook(vec![formula.clone()]));
    let answer = world.act("mira", &mine).await.unwrap();
    assert!(matches!(answer, Edited::Moved { .. }), "{answer:?}");
    mine.beside = true;
    let (beside, _) = saved(world.act("mira", &mine).await.unwrap());
    let decide = |save: &str, step: SheetEdit| Resolve {
        file: file(1),
        once: world.once(save),
        conflict: beside.conflict.unwrap(),
        head,
        tip: beside.revision,
        decision: Decision::Edited {
            side: Side::Current,
            edits: Edits::Workbook(vec![step]),
        },
    };
    let refused = world.act("mira", &decide("both", formula)).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    let why = &refused.message;
    assert!(why.contains("Sheet1") && why.contains("C3"), "{why}");
    assert_eq!(world.stands(1).await, (head, 1));
    // A value reads nothing.
    let value = set("C3", CellContent::Empty, number(4500.0));
    let done = world.act("mira", &decide("value", value)).await.unwrap();
    assert_eq!(world.stands(1).await, (done.head, 0));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_workbook_comes_in_parts_and_says_what_it_cannot_tell() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let new = world.new_file(1, "a.xlsx", Format::Xlsx);
    let made = world.act("mira", &new).await.unwrap();
    let long = "x".repeat(15_000);
    let text = |row: usize| {
        let content = CellContent::Text(format!("{row}{long}"));
        set(&format!("A{row}"), CellContent::Empty, content)
    };
    let mut steps: Vec<SheetEdit> = (1..=100).map(text).collect();
    let formula = |cell, text: &str| {
        let content = CellContent::Formula(text.into());
        set(cell, CellContent::Empty, content)
    };
    steps.push(formula("B1", "1+1"));
    steps.push(formula("B2", "TRUE&\"a\""));
    steps.push(formula("B3", "IF(\"1\",1,2)"));
    let edits = Edits::Workbook(steps);
    let head = world.edit("mira", 1, "fill", made.head, edits).await.head;
    let first = world.part("theo", 1, head, 0).await.unwrap();
    assert!(first.parts > 1);
    let beyond = world.part("theo", 1, head, first.parts).await;
    assert_eq!(beyond.unwrap_err().code, Code::Invalid);

    let Content::Workbook(book) = world.view("theo", 1, head).await else {
        panic!("not a workbook");
    };
    assert_eq!((book.sheets.len(), book.formats.len()), (1, 1));
    let cells: Vec<_> = book.cells.iter().flat_map(|part| &part.cells).collect();
    assert_eq!(cells.len(), 103);
    let result = |at: &str| {
        let cell = cells.iter().find(|cell| cell.at == at).unwrap();
        cell.result.clone().unwrap()
    };
    let known = |value| CellResult::Known {
        value,
        differs: Vec::new(),
    };
    assert_eq!(result("B1"), known(number(2.0)));
    // The app says with the first that LibreOffice may show something else, and with the
    // second why there is nothing.
    assert!(matches!(result("B2"), CellResult::Known { differs, .. } if differs.len() == 1));
    assert!(matches!(result("B3"), CellResult::Unknown { why } if !why.is_empty()));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_edit_says_why_and_saves_nothing() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let new = world.new_file(1, "a.xlsx", Format::Xlsx);
    let made = world.act("mira", &new).await.unwrap();
    let steps = vec![set("A1", CellContent::Empty, number(1.0))];
    let head = world.edit("mira", 1, "a", made.head, Edits::Workbook(steps));
    let head = head.await.head;
    let before = world.count().await;
    // The first step is right, and isn't made without the second.
    let wrong = vec![
        set("A2", CellContent::Empty, number(5.0)),
        set("A1", number(2.0), number(3.0)),
    ];
    let other = Edits::Word(vec![typing(0, "", "x")]);
    let mut messages = Vec::new();
    for (save, edits) in [("b", Edits::Workbook(wrong)), ("c", other)] {
        let edit = world.change(1, save, head, edits);
        let refused = world.act("theo", &edit).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid);
        messages.push(refused.message);
    }
    assert!(
        messages
            .iter()
            .all(|m| m.starts_with("That doesn't work: "))
    );
    assert_ne!(messages[0], messages[1]);
    assert_eq!(world.count().await, before);
    // The ID of a refused edit can be used for the one that is right.
    let right = vec![set("A1", number(1.0), number(3.0))];
    let done = world.edit("theo", 1, "b", head, Edits::Workbook(right));
    assert_eq!(done.await.conflict, None);
    // A request with something unknown in it isn't half understood.
    let odd = r#"{"file":"x","revision":1,"part":0,"all":true}"#;
    let (ok, _) = world.post("mira", View::PATH, odd.into()).await;
    assert!(!ok);
    world.server.close().await;
}

/// It passes as a Word file, and its content can't be unpacked.
fn damaged() -> Vec<u8> {
    let mut bytes = aulora_documents::blank(aulora_documents::Format::Docx).unwrap();
    let name = b"word/document.xml";
    let at = bytes.windows(name.len()).position(|w| w == name).unwrap();
    // The local header ends with the name, and the packed content follows it.
    for byte in &mut bytes[at + name.len()..][..20] {
        *byte ^= 0x55;
    }
    bytes
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_is_refused_and_can_still_be_kept() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let made = world.create(1, "a.docx", Format::Docx, &damaged()).await;
    let refused = world.part("mira", 1, made.head, 0).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    assert!(refused.message.starts_with("That doesn't work: "));
    let edits = Edits::Word(vec![typing(0, "", "x")]);
    let edit = world.change(1, "e", made.head, edits);
    let refused = world.act("mira", &edit).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    // The next file has nothing to do with it.
    let good = world.document(2, &["one"]).await;
    assert_eq!(world.paragraphs(2, good.head).await, ["one"]);
    world.server.close().await;
}

/// The worker has tried to open a file and a connection itself. That it still reads and
/// writes documents, every other test here shows.
#[tokio::test(flavor = "multi_thread")]
async fn the_doctor_learns_what_keeps_the_worker_in() {
    let Some(world) = world(&[]).await else {
        return;
    };
    let (level, said) = examine_workers(&world.server.state).await;
    if cfg!(target_os = "linux") {
        assert_eq!(level, WorkerHealth::Ok, "{said}");
    } else {
        assert_eq!(level, WorkerHealth::Warning, "{said}");
    }
    world.server.close().await;
    let missing = [("DOCUMENT_WORKER", "/nonexistent/aulora")];
    let Some(world) = self::world(&missing).await else {
        return;
    };
    let (level, said) = examine_workers(&world.server.state).await;
    assert_eq!(level, WorkerHealth::Broken);
    assert!(said.contains("DOCUMENT_WORKER"));
    world.server.close().await;
}

/// The real server says it once when it starts.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_starting_server_says_what_keeps_the_worker_in() {
    use sqlx::ConnectOptions;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::Duration,
    };
    let Some(world) = world(&[]).await else {
        return;
    };
    let database = world.server.state.pool().connect_options().to_url_lossy();
    let mut server = Command::new(AULORA)
        .env_clear()
        .env("DATABASE_URL", database.as_str())
        .env("AULORA_SITE_URL", "http://localhost")
        .env("AULORA_ENCRYPTION_KEY", support::KEY)
        .env("AULORA_LISTEN", "127.0.0.1:0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let said = BufReader::new(server.stdout.take().unwrap()).lines();
    let (send, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut said = said.map_while(Result::ok);
        let _ = send.send(said.any(|line| line.contains("can open no file and no connection")));
    });
    let found = lines.recv_timeout(Duration::from_secs(60));
    server.kill().unwrap();
    server.wait().unwrap();
    assert_eq!(found, Ok(true));
    world.server.close().await;
}

/// An engine that needs more memory than it may have ends its process, not the server.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_takes_too_much_memory_ends_only_its_worker() {
    let small = world(&[("DOCUMENT_MEMORY_MB", "128")]).await;
    let Some(world) = small else { return };
    let new = world.new_file(1, "a.csv", Format::Text);
    let made = world.act("mira", &new).await.unwrap();
    // Three megabytes, and two hundred once each field is one of its own.
    let rows = "1,1,1,1,1,1,1,1\n".repeat(190_000);
    let head = world.edit("mira", 1, "a", made.head, insert(&rows)).await;
    let refused = world.part("mira", 1, head.head, 0).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid);
    assert!(refused.message.contains("too much time or memory"));
    let good = world.document(2, &["one"]).await;
    assert_eq!(world.paragraphs(2, good.head).await, ["one"]);
    world.server.close().await;
}

/// Workers that are shell scripts.
#[cfg(unix)]
mod scripted {
    use super::*;
    use aulora_api::files::{Person, Save, Share};
    use std::{
        path::{Path, PathBuf},
        time::{Duration, Instant},
    };

    fn place() -> PathBuf {
        let name = format!("editors-{:032x}", rand::random::<u128>());
        let place = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::create_dir_all(&place).unwrap();
        place
    }

    /// Written by another process: a file that this one has open for writing can't be
    /// run, and a worker of another test could have inherited it.
    fn script(place: &Path, text: &str) -> String {
        let path = place.join("worker");
        let made = std::process::Command::new("/bin/sh")
            .args(["-c", "printf '%s\\n' \"$1\" > \"$0\" && chmod 700 \"$0\""])
            .arg(&path)
            .arg(format!("#!/bin/sh\n{text}"))
            .status()
            .unwrap();
        assert!(made.success());
        path.to_str().unwrap().to_owned()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_worker_that_hangs_dies_or_floods_is_ended() {
        for text in [
            "exec /bin/sleep 60",
            "kill -9 $$",
            "exec /usr/bin/yes",
            "exit 0",
        ] {
            let place = place();
            let program = script(&place, text);
            let env = [
                ("DOCUMENT_WORKER", program.as_str()),
                ("DOCUMENT_SECONDS", "1"),
            ];
            let Some(world) = world(&env).await else {
                return;
            };
            // Making one reads nobody's file and needs no worker.
            let new = world.new_file(1, "a.docx", Format::Docx);
            let made = world.act("mira", &new).await.unwrap();
            let started = Instant::now();
            // More than there are places for, so one that isn't given back shows.
            for _ in 0..3 {
                let refused = world.part("mira", 1, made.head, 0).await.unwrap_err();
                assert_eq!(refused.code, Code::Invalid, "{text}");
            }
            let edits = Edits::Word(vec![typing(0, "", "x")]);
            let edit = world.change(1, "e", made.head, edits);
            let refused = world.act("mira", &edit).await.unwrap_err();
            assert_eq!(refused.code, Code::Invalid, "{text}");
            assert!(started.elapsed() < Duration::from_secs(25), "{text}");
            assert_eq!(world.count().await, 1);
            world.server.close().await;
            std::fs::remove_dir_all(place).unwrap();
        }
    }

    /// Here a worker gets 128 MiB next to another and 256 alone, and this one breaks
    /// with less than that.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_needs_more_than_its_share_gets_everything() {
        let place = place();
        let text = format!("[ \"$2\" -gt 200 ] || exit 1\nexec '{AULORA}' \"$@\"");
        let program = script(&place, &text);
        let env = [
            ("DOCUMENT_WORKER", program.as_str()),
            ("DOCUMENT_MEMORY_MB", "256"),
        ];
        let Some(world) = world(&env).await else {
            return;
        };
        let (one, two) = tokio::join!(world.document(1, &["one"]), world.document(2, &["two"]));
        assert_eq!(world.paragraphs(1, one.head).await, ["one"]);
        assert_eq!(world.paragraphs(2, two.head).await, ["two"]);
        world.server.close().await;
        std::fs::remove_dir_all(place).unwrap();
    }

    /// The real worker behind a gate, to do something while it works.
    pub(super) struct Gate(pub(super) PathBuf);

    impl Gate {
        pub(crate) fn new() -> (Self, String) {
            let place = place();
            let (started, go) = (place.join("started"), place.join("go"));
            let text = format!(
                ": > '{}'\nwhile [ ! -e '{}' ]; do /bin/sleep 0.05; done\nexec '{AULORA}' \"$@\"",
                started.display(),
                go.display()
            );
            let program = script(&place, &text);
            let gate = Self(place);
            gate.open();
            (gate, program)
        }
        pub(crate) fn open(&self) {
            std::fs::write(self.0.join("go"), "").unwrap();
        }
        pub(crate) fn shut(&self) {
            std::fs::remove_file(self.0.join("go")).unwrap();
            let _ = std::fs::remove_file(self.0.join("started"));
        }
        /// Until a worker waits.
        pub(crate) async fn reached(&self) {
            let until = Instant::now() + Duration::from_secs(20);
            while !self.0.join("started").exists() {
                assert!(Instant::now() < until, "no worker was started");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn access_lost_in_the_middle_ends_the_edit_and_the_view() {
        let (gate, program) = Gate::new();
        let env = [("DOCUMENT_WORKER", program.as_str())];
        let Some(world) = world(&env).await else {
            return;
        };
        let mut new = world.new_file(1, "a.txt", Format::Text);
        new.place = FilePlace::Private;
        let theo = |edit| Person {
            user: id("theo"),
            edit,
        };
        new.people = vec![theo(true)];
        let made = world.act("mira", &new).await.unwrap();
        let long = insert(&"0123456789abcdef\n".repeat(150_000));
        let head = world.edit("theo", 1, "a", made.head, long).await.head;
        let first = world.part("theo", 1, head, 0).await.unwrap();
        assert!(first.parts > 1);
        let before = world.count().await;

        // The worker has the file when the right to change it ends.
        let share = |seen, people| Share {
            file: file(1),
            seen,
            people,
            looked: None,
        };
        gate.shut();
        let edit = world.change(1, "b", head, insert("late\n"));
        let (refused, ()) = tokio::join!(world.act("theo", &edit), async {
            gate.reached().await;
            world
                .run("mira", share(vec![theo(true)], vec![theo(false)]))
                .await;
            gate.open();
        });
        assert_eq!(refused.unwrap_err().code, Code::NotFound);
        assert_eq!(world.count().await, before);
        // Asked again, no worker even starts.
        gate.shut();
        let mut again = edit;
        for beside in [false, true] {
            again.beside = beside;
            let refused = world.act("theo", &again).await.unwrap_err();
            assert_eq!(refused.code, Code::Denied);
        }
        assert!(!gate.0.join("started").exists());
        gate.open();

        // Reading is left, until that ends too: the next part isn't given out, although
        // the server still has it at hand.
        assert!(world.part("theo", 1, head, 1).await.is_ok());
        world
            .run("mira", share(vec![theo(false)], Vec::new()))
            .await;
        let refused = world.part("theo", 1, head, 1).await.unwrap_err();
        assert_eq!(refused.code, Code::NotFound);
        assert!(world.part("mira", 1, head, 1).await.is_ok());
        world.server.close().await;
        std::fs::remove_dir_all(gate.0).unwrap();
    }

    /// A save from an app of somebody's own doesn't wait for the editor.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_during_an_edit_leaves_both() {
        let (gate, program) = Gate::new();
        let env = [("DOCUMENT_WORKER", program.as_str())];
        let Some(world) = world(&env).await else {
            return;
        };
        let base = world.document(1, &["one"]).await.head;
        let empty = aulora_documents::blank(aulora_documents::Format::Docx).unwrap();
        let save = Save {
            file: file(1),
            once: world.once("s"),
            base,
            upload: world.upload("theo", &empty).await,
        };
        gate.shut();
        let edits = Edits::Word(vec![typing(0, "one", "eins")]);
        let edit = world.change(1, "e", base, edits);
        let (edited, theirs) = tokio::join!(world.act("mira", &edit), async {
            gate.reached().await;
            let theirs = world.act("theo", &save).await.unwrap();
            gate.open();
            theirs
        });
        let (mine, _) = saved(edited.unwrap());
        assert_eq!((theirs.head, theirs.conflict), (theirs.revision, None));
        assert_eq!(mine.head, theirs.head);
        assert!(mine.conflict.is_some());
        assert_eq!(world.paragraphs(1, mine.revision).await, ["eins"]);
        world.server.close().await;
        std::fs::remove_dir_all(gate.0).unwrap();
    }
}
