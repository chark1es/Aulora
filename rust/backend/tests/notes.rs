//! Shared notes through their commands, queries and stream.
mod support;

use aulora_api::{
    Code, Command, Id, Query, Server,
    access::{Addon, Kick, Permission, Permissions, SetAddon, TimeOut},
    notes::*,
};
use aulora_backend::{Result, execute, modules, query, run_next};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::time::Duration;
use support::{Fixture, Socket, call, server};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn sql(server: &Fixture, text: &str) {
    sqlx::raw_sql(AssertSqlSafe(text))
        .execute(server.state.pool())
        .await
        .unwrap();
}

async fn count(server: &Fixture, text: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(text))
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

/// `mira` and `theo` may do everything. The others hold what their name says,
/// and `blind` could create notes but can't see any.
async fn workspace() -> Option<Fixture> {
    let server = server(modules()).await?;
    let bits = |list: &[Permission]| Permissions::of(list).bits();
    let view = Permission::ViewNotes;
    let roles = [
        ("viewer", bits(&[view])),
        ("creator", bits(&[view, Permission::CreateNotes])),
        ("editor", bits(&[view, Permission::EditNotes])),
        ("deleter", bits(&[view, Permission::DeleteNotes])),
        ("blind", bits(&[Permission::CreateNotes])),
    ];
    server.sign_in("owner").await;
    server.sign_in("stranger").await;
    sql(
        &server,
        "UPDATE workspace SET id = 'w', claimed_at = 1, settings = '{\"addons\":[\"notes\"]}';
         INSERT INTO roles (id, name, position, permissions) VALUES ('everyone', 'everyone', 0, 0);
         INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1)",
    )
    .await;
    for (place, (name, bits)) in roles.iter().enumerate() {
        server.sign_in(name).await;
        sql(
            &server,
            &format!(
                "INSERT INTO roles (id, name, position, permissions)
                    VALUES ('{name}', '{name}', {place} + 1, {bits});
                 INSERT INTO members (user_id, joined_at) VALUES ('{name}', 2);
                 INSERT INTO member_roles VALUES ('{name}', '{name}')"
            ),
        )
        .await;
    }
    for name in ["mira", "theo"] {
        server.sign_in(name).await;
        sql(
            &server,
            &format!(
                "INSERT INTO members (user_id, joined_at) VALUES ('{name}', 3);
                 INSERT INTO member_roles SELECT '{name}', id FROM roles WHERE position > 0"
            ),
        )
        .await;
    }
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), &command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn ask<Q: Query>(server: &Fixture, user: &str, question: Q) -> Result<Q::Output> {
    let (caller, _) = server.sign_in(user).await;
    let args = serde_json::to_value(question)?;
    let output = query(&server.state, &caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(output)?)
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

async fn drain(server: &Fixture) {
    while run_next(&server.state).await.unwrap() {}
}

fn new(title: &str, body: &str) -> CreateNote {
    CreateNote {
        title: title.into(),
        body: body.into(),
        folder: None,
        tags: vec![],
    }
}

async fn note(server: &Fixture, title: &str, body: &str) -> Id {
    run(server, "mira", new(title, body)).await.unwrap()
}

async fn folder(server: &Fixture, name: &str, parent: Option<&Id>) -> Id {
    let command = CreateFolder {
        name: name.into(),
        parent: parent.cloned(),
    };
    run(server, "mira", command).await.unwrap()
}

fn tag(name: &str, color: &str) -> CreateTag {
    CreateTag {
        name: name.into(),
        color: color.into(),
    }
}

/// Moves a folder that nobody else is changing.
async fn into(server: &Fixture, folder: &Id, parent: Option<&Id>) -> MoveFolder {
    let find = format!("SELECT revision FROM note_folders WHERE id = '{folder}'");
    MoveFolder {
        folder: folder.clone(),
        revision: count(server, &find).await,
        parent: parent.cloned(),
    }
}

async fn read(server: &Fixture, note: &Id) -> Note {
    let note = note.clone();
    ask(server, "viewer", GetNote { note }).await.unwrap()
}

async fn history(server: &Fixture, note: &Id) -> Vec<RevisionEntry> {
    let note = note.clone();
    ask(server, "viewer", NoteHistory { note }).await.unwrap()
}

async fn library(socket: &mut Socket) -> (Library, i64) {
    socket.subscribe("notes", None).await;
    let Some(Server::Snapshot { data, head, .. }) = socket.next().await else {
        panic!("no snapshot");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    (serde_json::from_value(data).unwrap(), head)
}

#[tokio::test(flavor = "multi_thread")]
async fn each_right_opens_only_its_own_commands() {
    let Some(server) = workspace().await else {
        return;
    };
    let kept = folder(&server, "Folder", None).await;
    let page = note(&server, "Page", "text").await;
    let label = run(&server, "mira", tag("Tag", "#112233")).await.unwrap();
    let create = [
        ("notes.create", json!({"title": "x", "body": ""})),
        ("notes.create_folder", json!({"name": "x"})),
    ];
    let edit = [
        ("notes.update", json!({"note": page, "revision": 0})),
        ("notes.archive", json!({"note": page, "archived": true})),
        (
            "notes.rename_folder",
            json!({"folder": kept, "revision": 0, "name": "x"}),
        ),
        (
            "notes.move_folder",
            json!({"folder": kept, "revision": 0, "parent": null}),
        ),
        ("notes.create_tag", json!({"name": "x", "color": "#000000"})),
        ("notes.update_tag", json!({"tag": label, "revision": 0})),
    ];
    let delete = [
        ("notes.delete", json!({"note": page})),
        ("notes.delete_folder", json!({"folder": kept})),
        ("notes.delete_tag", json!({"tag": label})),
    ];
    for (commands, users) in [
        (
            &create[..],
            ["viewer", "editor", "deleter", "blind", "stranger"],
        ),
        (
            &edit[..],
            ["viewer", "creator", "deleter", "blind", "stranger"],
        ),
        (
            &delete[..],
            ["viewer", "creator", "editor", "blind", "stranger"],
        ),
    ] {
        for user in users {
            for (name, args) in commands {
                let (caller, _) = server.sign_in(user).await;
                let call = aulora_api::Call {
                    op: id(&format!("op-{}", rand::random::<u64>())),
                    epoch: server.now(),
                    name: (*name).into(),
                    args: args.clone(),
                };
                let refused = execute(&server.state, &caller, &call).await;
                assert_eq!(code(refused), Code::Denied, "{user} {name}");
            }
        }
    }
    let queries = [
        ("notes.list", json!({"before": null})),
        ("notes.note", json!({"note": page})),
        ("notes.history", json!({"note": page})),
        ("notes.revision", json!({"note": page, "number": 0})),
        ("notes.search", json!({"text": "text"})),
    ];
    let closed = async |user: &str| {
        let (caller, token) = server.sign_in(user).await;
        for (name, args) in &queries {
            let refused = query(&server.state, &caller, name, args.clone()).await;
            assert_eq!(code(refused), Code::Denied, "{user} {name}");
        }
        let mut socket = server.connect(&token).await;
        socket.subscribe("notes", None).await;
        assert!(matches!(socket.next().await, Some(Server::Closed { .. })));
    };
    closed("blind").await;
    closed("stranger").await;
    let pause = TimeOut {
        user: id("mira"),
        duration_ms: Some(60_000),
    };
    run(&server, "owner", pause).await.unwrap();
    let get = GetNote { note: page.clone() };
    ask(&server, "mira", get).await.unwrap();
    assert_eq!(code(run(&server, "mira", new("x", "")).await), Code::Denied);
    sql(&server, "UPDATE workspace SET settings = '{}'").await;
    closed("owner").await;
    assert_eq!(
        code(run(&server, "owner", new("x", "")).await),
        Code::Denied
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_note_keeps_its_history_and_nobody_overwrites_another() {
    let Some(server) = workspace().await else {
        return;
    };
    let home = folder(&server, "FolderBesideTheRiver", None).await;
    let label = run(&server, "mira", tag("TagThatNobodyElseHas", "#AABBCC"))
        .await
        .unwrap();
    let page = note(&server, " TitleOfTheSecretNote ", "BodyWithPrivateWords\n").await;
    let edit = |revision| UpdateNote::new(page.clone(), revision);
    let steps = [
        UpdateNote {
            title: Some("SecondTitleOfTheNote".into()),
            ..edit(0)
        },
        UpdateNote {
            folder: Some(Some(home.clone())),
            ..edit(1)
        },
        UpdateNote {
            tags: Some(vec![label.clone(), label.clone()]),
            ..edit(2)
        },
        UpdateNote {
            body: Some("one\n".into()),
            ..edit(3)
        },
        UpdateNote {
            title: Some("ThirdTitleOfTheNotes".into()),
            folder: Some(None),
            ..edit(4)
        },
    ];
    for (n, step) in steps.into_iter().enumerate() {
        assert_eq!(run(&server, "editor", step).await.unwrap(), n as i64 + 1);
    }
    // Saving what is there already isn't a change.
    let same = UpdateNote {
        title: Some("ThirdTitleOfTheNotes".into()),
        ..edit(5)
    };
    assert_eq!(run(&server, "editor", same).await.unwrap(), 5);
    for archived in [true, true, false] {
        let note = page.clone();
        run(&server, "editor", ArchiveNote { note, archived })
            .await
            .unwrap();
    }
    let actions: Vec<RevisionAction> = history(&server, &page)
        .await
        .iter()
        .map(|entry| entry.action)
        .collect();
    use RevisionAction::*;
    assert_eq!(
        actions,
        [
            Restored, Archived, Updated, Updated, Tagged, Moved, Renamed, Created
        ]
    );
    let stored = read(&server, &page).await;
    assert_eq!(
        (stored.summary.title.as_str(), stored.body.as_str()),
        ("ThirdTitleOfTheNotes", "one\n")
    );
    assert_eq!(
        (stored.summary.preview.as_str(), stored.summary.folder),
        ("one", None)
    );
    assert_eq!(stored.summary.tags, [label]);
    assert_eq!(
        (stored.summary.creator, stored.summary.last_editor),
        (id("mira"), id("editor"))
    );
    assert_eq!(
        (stored.summary.revision, stored.summary.archived),
        (7, false)
    );
    let revision = async |number| {
        let note = page.clone();
        ask(&server, "viewer", GetRevision { note, number }).await
    };
    let fourth = revision(4).await.unwrap();
    assert_eq!(fourth.before.unwrap().body, "BodyWithPrivateWords\n");
    let after = fourth.after.unwrap();
    assert_eq!(
        (after.body.as_str(), after.folder_id),
        ("one\n", Some(home))
    );
    assert_eq!(fourth.entry.actor, id("editor"));
    assert_eq!(revision(0).await.unwrap().before, None);
    assert_eq!(code(revision(8).await), Code::NotFound);

    // Two people save at once: one of them is told.
    let write = |body: &str| UpdateNote {
        body: Some(body.into()),
        ..edit(7)
    };
    let (a, b) = tokio::join!(
        run(&server, "mira", write("from mira")),
        run(&server, "theo", write("from theo"))
    );
    let expected = if a.is_ok() { "from mira" } else { "from theo" };
    let refused = if a.is_ok() { b } else { a };
    assert_eq!(code(refused), Code::Conflict);
    assert_eq!(read(&server, &page).await.body, expected);

    for bad in [
        new(" ", ""),
        new(&"x".repeat(201), ""),
        new("x", &"x".repeat(100_001)),
    ] {
        assert_eq!(code(run(&server, "mira", bad).await), Code::Invalid);
    }
    // The longest note, in the widest letters, fits through a socket.
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    let long = "𝄞".repeat(100_000);
    let send = call("long", socket.epoch, &new("Long", &long));
    socket.send(&aulora_api::Client::Command(send)).await;
    let Some(Server::Done { output, .. }) = socket.next().await else {
        panic!()
    };
    let long_note: Id = serde_json::from_value(output).unwrap();
    assert!(read(&server, &long_note).await.body == long);

    // The long note is there too, so only long words say anything.
    let tables = [
        "notes",
        "note_folders",
        "note_tags",
        "note_revisions",
        "stream_events",
        "receipts",
        "audit_log",
        "jobs",
    ];
    let words = [
        "FolderBesideTheRiver",
        "TagThatNobodyElseHas",
        "TitleOfTheSecretNote",
        "SecondTitleOfTheNote",
        "ThirdTitleOfTheNotes",
        "BodyWithPrivateWords",
    ];
    let readable = server.readable(&tables, &words).await;
    assert!(readable.is_empty(), "{readable:?}");
    // The search finds what is there: a folder's name in the clear.
    sql(
        &server,
        "CREATE TABLE open_words (word text, bytes bytea);
         INSERT INTO open_words VALUES ('x FolderBesideTheRiver', 'BodyWithPrivateWords')",
    )
    .await;
    let mut readable = server.readable(&["open_words"], &words).await;
    readable.sort();
    let expected = [
        "BodyWithPrivateWords in open_words.bytes",
        "FolderBesideTheRiver in open_words.word",
    ];
    assert_eq!(readable, expected);
    // What can't be opened is shown as damaged, and isn't overwritten.
    sql(
        &server,
        "UPDATE notes SET body = 'damaged' WHERE revision > 0",
    )
    .await;
    let stored = read(&server, &page).await;
    assert!(stored.summary.damaged && stored.body.is_empty());
    let save = UpdateNote {
        title: Some("x".into()),
        ..edit(8)
    };
    assert_eq!(code(run(&server, "mira", save).await), Code::Conflict);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_ends_after_a_hundred_changes() {
    let Some(server) = workspace().await else {
        return;
    };
    let page = note(&server, "Page", "0").await;
    for n in 0..MAX_REVISIONS as i64 + 5 {
        let edit = UpdateNote {
            body: Some((n + 1).to_string()),
            ..UpdateNote::new(page.clone(), n)
        };
        run(&server, "mira", edit).await.unwrap();
    }
    let entries = history(&server, &page).await;
    let numbers: Vec<i64> = entries.iter().map(|entry| entry.number).collect();
    assert_eq!(numbers, (6..=105).rev().collect::<Vec<_>>());
    assert_eq!(
        count(&server, "SELECT count(*) FROM note_revisions").await,
        100
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_never_form_a_circle_and_only_empty_ones_go() {
    let Some(server) = workspace().await else {
        return;
    };
    let root = folder(&server, "Root", None).await;
    let child = folder(&server, "Child", Some(&root)).await;
    let grandchild = folder(&server, "Grandchild", Some(&child)).await;
    for target in [&root, &child, &grandchild] {
        let inside = into(&server, &root, Some(target)).await;
        let inside = run(&server, "mira", inside).await;
        assert_eq!(code(inside), Code::Invalid);
    }
    let nowhere = into(&server, &root, Some(&id("missing"))).await;
    assert_eq!(code(run(&server, "mira", nowhere).await), Code::NotFound);
    // Two moves that would close a circle together.
    let (left, right) = (
        folder(&server, "L", None).await,
        folder(&server, "R", None).await,
    );
    for _ in 0..5 {
        let inward = into(&server, &left, Some(&right)).await;
        let outward = into(&server, &right, Some(&left)).await;
        let (a, b) = tokio::join!(run(&server, "mira", inward), run(&server, "theo", outward));
        let refused = match (a, b) {
            (Ok(_), Err(e)) | (Err(e), Ok(_)) => e.code(),
            other => panic!("{other:?}"),
        };
        assert_eq!(refused, Code::Invalid);
        for folder in [&left, &right] {
            let out = into(&server, folder, None).await;
            run(&server, "mira", out).await.unwrap();
        }
    }
    let gone = |folder: &Id| DeleteFolder {
        folder: folder.clone(),
        revision: None,
    };
    assert_eq!(
        code(run(&server, "mira", gone(&root)).await),
        Code::Conflict
    );
    // An archived note counts too.
    let inside = CreateNote {
        folder: Some(grandchild.clone()),
        ..new("x", "")
    };
    let page = run(&server, "mira", inside).await.unwrap();
    let shelve = ArchiveNote {
        note: page.clone(),
        archived: true,
    };
    run(&server, "mira", shelve).await.unwrap();
    assert_eq!(
        code(run(&server, "mira", gone(&grandchild)).await),
        Code::Conflict
    );
    run(
        &server,
        "mira",
        DeleteNote {
            note: page,
            revision: None,
        },
    )
    .await
    .unwrap();
    for folder in [&grandchild, &child, &root] {
        run(&server, "mira", gone(folder)).await.unwrap();
    }
    assert_eq!(
        code(run(&server, "mira", gone(&root)).await),
        Code::NotFound
    );
    // A new note and the end of its folder: one of them comes first.
    let inside = CreateNote {
        folder: Some(left.clone()),
        ..new("x", "")
    };
    let (made, deleted) = tokio::join!(
        run(&server, "mira", inside),
        run(&server, "theo", gone(&left))
    );
    match (made, deleted) {
        (Ok(_), Err(e)) => assert_eq!(e.code(), Code::Conflict),
        (Err(e), Ok(())) => assert_eq!(e.code(), Code::NotFound),
        other => panic!("{other:?}"),
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_undoes_a_name_or_a_place_that_they_have_not_seen() {
    let Some(server) = workspace().await else {
        return;
    };
    let trips = folder(&server, "Trips", None).await;
    let old = folder(&server, "Old", None).await;
    let rename = |revision: i64, name: &str| RenameFolder {
        folder: trips.clone(),
        revision,
        name: name.into(),
    };
    let shelve = |revision: i64, parent: Option<&Id>| MoveFolder {
        folder: trips.clone(),
        revision,
        parent: parent.cloned(),
    };
    assert_eq!(run(&server, "mira", rename(0, "Walks")).await.unwrap(), 1);
    // Theo still sees "Trips" at the top.
    let late = run(&server, "theo", rename(0, "Journeys")).await;
    assert_eq!(code(late), Code::Conflict);
    let late = run(&server, "theo", shelve(0, Some(&old))).await;
    assert_eq!(code(late), Code::Conflict);
    let moved = run(&server, "theo", shelve(1, Some(&old))).await;
    assert_eq!(moved.unwrap(), 2);
    let late = run(&server, "mira", shelve(1, None)).await;
    assert_eq!(code(late), Code::Conflict);
    // Of two at once, one comes first and the other one has to look.
    let (a, b) = tokio::join!(
        run(&server, "mira", rename(2, "Hikes")),
        run(&server, "theo", rename(2, "Hikes"))
    );
    assert!(a.is_ok() != b.is_ok());
    let (_, token) = server.sign_in("viewer").await;
    let mut viewer = server.connect(&token).await;
    let (view, _) = library(&mut viewer).await;
    let shown = view.folders.iter().find(|one| one.id == trips).unwrap();
    assert_eq!((shown.name.as_str(), shown.revision), ("Hikes", 3));
    assert_eq!(shown.parent.as_ref(), Some(&old));
    let missing = RenameFolder {
        folder: id("missing"),
        revision: 0,
        name: "x".into(),
    };
    assert_eq!(code(run(&server, "mira", missing).await), Code::NotFound);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tags_come_off_every_note_and_limits_hold() {
    let Some(server) = workspace().await else {
        return;
    };
    let label = run(&server, "mira", tag("Bug", "#FF0000")).await.unwrap();
    let change = |revision: i64, name: Option<&str>, color: Option<&str>| UpdateTag {
        tag: label.clone(),
        revision,
        name: name.map(Into::into),
        color: color.map(Into::into),
    };
    let named = run(&server, "mira", change(0, Some("Defect"), None)).await;
    assert_eq!(named.unwrap(), 1);
    // Theo still sees "Bug".
    let late = run(&server, "theo", change(0, Some("Beetle"), Some("#00ff00"))).await;
    assert_eq!(code(late), Code::Conflict);
    let tagged = CreateNote {
        tags: vec![label.clone()],
        ..new("x", "")
    };
    let page = run(&server, "mira", tagged.clone()).await.unwrap();
    let (_, token) = server.sign_in("viewer").await;
    let mut viewer = server.connect(&token).await;
    let (view, _) = library(&mut viewer).await;
    let shown = Tag {
        id: label.clone(),
        name: "Defect".into(),
        color: "#ff0000".into(),
        revision: 1,
    };
    assert_eq!(view.tags, [shown]);
    assert_eq!(view.notes[0].tags, std::slice::from_ref(&label));
    for bad in [
        tag("x", "blue"),
        tag("", "#000000"),
        tag(&"x".repeat(33), "#000000"),
    ] {
        assert_eq!(code(run(&server, "mira", bad).await), Code::Invalid);
    }
    run(
        &server,
        "mira",
        DeleteTag {
            tag: label,
            revision: None,
        },
    )
    .await
    .unwrap();
    let stored = read(&server, &page).await.summary;
    assert_eq!((stored.tags, stored.revision), (vec![], 0));
    assert_eq!(code(run(&server, "mira", tagged).await), Code::NotFound);

    // The last place goes to one of two.
    let insert =
        |count: usize, sql: &str| sql.replace("$rows", &format!("generate_series(1, {count}) n"));
    for text in [
        insert(MAX_NOTES - 2, "INSERT INTO notes (id, title, body, preview, creator, last_editor,
            created_at, updated_at) SELECT 'n' || n, 'x', 'x', 'x', 'mira', 'mira', 1, 1 FROM $rows"),
        insert(MAX_TAGS - 1, "INSERT INTO note_tags SELECT 't' || n, 'x', '#000000', 'mira', 1
            FROM $rows"),
        insert(MAX_FOLDERS - 1, "INSERT INTO note_folders SELECT 'f' || n, NULL, 'x', n, 'mira', 1, 1
            FROM $rows"),
    ] {
        sql(&server, &text).await;
    }
    let shelf = || CreateFolder {
        name: "x".into(),
        parent: None,
    };
    let (a, b) = tokio::join!(
        run(&server, "mira", new("x", "")),
        run(&server, "theo", new("x", ""))
    );
    assert!(a.is_ok() != b.is_ok());
    let (a, b) = tokio::join!(run(&server, "mira", shelf()), run(&server, "theo", shelf()));
    assert!(a.is_ok() != b.is_ok());
    let hue = || tag("x", "#000000");
    let (a, b) = tokio::join!(run(&server, "mira", hue()), run(&server, "theo", hue()));
    assert!(a.is_ok() != b.is_ok());
    server.close().await;
}

fn find(text: &str) -> SearchNotes {
    SearchNotes {
        text: text.into(),
        before: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_leads_to_the_oldest_note() {
    let Some(server) = workspace().await else {
        return;
    };
    let first = note(&server, "Roadmap", "quarterly planning for the needle").await;
    server.advance(1);
    let second = note(&server, "Groceries", "roadmap the milk").await;
    let page = ask(&server, "viewer", find("roadma")).await.unwrap();
    let hits: Vec<&Id> = page.hits.iter().map(|hit| &hit.id).collect();
    // The title counts more than being newer.
    assert_eq!(hits, [&first, &second]);
    assert_eq!((page.scanned, page.next), (2, None));
    let page = ask(&server, "viewer", find("MILK")).await.unwrap();
    assert!(page.hits.len() == 1 && page.hits[0].snippet.contains("the milk"));
    let nothing = ask(&server, "viewer", find(" . ")).await.unwrap();
    assert_eq!((nothing.hits.len(), nothing.scanned), (0, 0));
    assert_eq!(
        code(ask(&server, "viewer", find(&"x".repeat(201))).await),
        Code::Invalid
    );

    // 1.x never got past the newest 300. A page says where to go on.
    sql(
        &server,
        &format!(
            "INSERT INTO notes (id, title, body, preview, creator, last_editor, created_at,
                updated_at) SELECT 'n' || n, 'x', 'x', 'x', 'mira', 'mira', 1, {} + n
             FROM generate_series(1, 310) n",
            server.now()
        ),
    )
    .await;
    let page = ask(&server, "viewer", find("needle")).await.unwrap();
    assert_eq!((page.hits.len(), page.scanned), (0, 300));
    let older = SearchNotes {
        before: page.next,
        ..find("needle")
    };
    let page = ask(&server, "viewer", older).await.unwrap();
    assert_eq!((page.scanned, page.next), (12, None));
    assert_eq!(page.hits[0].id, first);
    // A deleted note is gone from it at once.
    sql(&server, "DELETE FROM notes WHERE title = 'x'").await;
    let found = async || {
        let page = ask(&server, "viewer", find("quarterly")).await.unwrap();
        page.hits.len()
    };
    assert_eq!(found().await, 1);
    run(
        &server,
        "mira",
        DeleteNote {
            note: first,
            revision: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(found().await, 0);
    server.close().await;
}

/// Between the question and the yes, somebody else can write something that nobody has seen yet.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_deleted_that_was_changed_since_the_question() {
    let Some(server) = workspace().await else {
        return;
    };
    let page = note(&server, "Trip", "Bring a map").await;
    let shelf = folder(&server, "Trips", None).await;
    let label = run(&server, "mira", tag("Soon", "#ff0000")).await.unwrap();
    let edit = UpdateNote {
        body: Some("Bring a tent".into()),
        ..UpdateNote::new(page.clone(), 0)
    };
    run(&server, "mira", edit).await.unwrap();
    let rename = RenameFolder {
        folder: shelf.clone(),
        revision: 0,
        name: "Long trips".into(),
    };
    run(&server, "mira", rename).await.unwrap();
    let rename = UpdateTag {
        tag: label.clone(),
        revision: 0,
        name: Some("Later".into()),
        color: None,
    };
    run(&server, "mira", rename).await.unwrap();

    for (seen, is_done) in [(0, false), (1, true)] {
        let revision = Some(seen);
        let page = DeleteNote {
            note: page.clone(),
            revision,
        };
        let shelf = DeleteFolder {
            folder: shelf.clone(),
            revision,
        };
        let label = DeleteTag {
            tag: label.clone(),
            revision,
        };
        for done in [
            run(&server, "mira", page).await,
            run(&server, "mira", shelf).await,
            run(&server, "mira", label).await,
        ] {
            assert_eq!(done.is_ok(), is_done);
            if !is_done {
                assert_eq!(code(done), Code::Conflict);
            }
        }
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_library_is_followed_resumed_and_closed() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = server.sign_in("viewer").await;
    let mut viewer = server.connect(&token).await;
    let (empty, cursor) = library(&mut viewer).await;
    assert_eq!((empty.notes.len(), empty.next), (0, None));
    drop(viewer);
    let home = folder(&server, "Home", None).await;
    let page = note(&server, "Page", "# First\nmore").await;
    let gone = note(&server, "Gone", "").await;
    let edit = UpdateNote {
        folder: Some(Some(home.clone())),
        ..UpdateNote::new(page.clone(), 0)
    };
    run(&server, "mira", edit).await.unwrap();
    run(
        &server,
        "mira",
        DeleteNote {
            note: gone.clone(),
            revision: None,
        },
    )
    .await
    .unwrap();
    let mut viewer = server.connect(&token).await;
    viewer.subscribe("notes", Some(cursor)).await;
    let mut seen: Vec<(String, Value)> = Vec::new();
    for expected in cursor + 1..=cursor + 5 {
        let Some(Server::Event {
            seq, kind, data, ..
        }) = viewer.next().await
        else {
            panic!()
        };
        assert_eq!(seq, expected);
        seen.extend(data.map(|data| (kind, data)));
    }
    assert!(matches!(viewer.next().await, Some(Server::Ready { .. })));
    // Each thing once, as it is now.
    assert_eq!(seen.len(), 3);
    let made: FolderChange = serde_json::from_value(seen[0].1.clone()).unwrap();
    assert_eq!(made.folder.unwrap().name, "Home");
    let changed: NoteChange = serde_json::from_value(seen[1].1.clone()).unwrap();
    let changed = changed.note.unwrap();
    assert_eq!(
        (changed.folder, changed.preview.as_str()),
        (Some(home), "First")
    );
    let deleted: NoteChange = serde_json::from_value(seen[2].1.clone()).unwrap();
    assert_eq!((deleted.id, deleted.note), (gone, None));

    // A library that is too large for one message comes in pages.
    sql(
        &server,
        &format!(
            "INSERT INTO notes (id, title, body, preview, tag_ids, creator, last_editor, created_at,
                updated_at) SELECT 'n' || n, 'x', 'x', 'x',
                ARRAY(SELECT lpad(t::text, 32, '0') FROM generate_series(1, 200) t), 'mira', 'mira',
                1, n FROM generate_series(1, {}) n",
            MAX_NOTES - 1
        ),
    )
    .await;
    let (_, token) = server.sign_in("editor").await;
    let mut editor = server.connect(&token).await;
    let (part, _) = library(&mut editor).await;
    let (mut ids, mut next) = (part.notes, part.next);
    assert!(next.is_some());
    while let Some(before) = next {
        let before = Some(before);
        let more = ask(&server, "editor", ListNotes { before }).await.unwrap();
        ids.extend(more.notes);
        next = more.next;
    }
    let mut ids: Vec<Id> = ids.into_iter().map(|note| note.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), MAX_NOTES);
    sql(&server, "DELETE FROM notes WHERE body = 'x'").await;

    // Losing the workspace or the feature ends it, and nothing follows.
    run(&server, "owner", Kick { user: id("editor") })
        .await
        .unwrap();
    note(&server, "Secret", "").await;
    let ended = editor.next().await;
    assert!(matches!(ended, Some(Server::Closed { .. })), "{ended:?}");
    assert!(editor.quiet(Duration::from_millis(300)).await);
    assert!(matches!(viewer.next().await, Some(Server::Event { .. })));
    let off = SetAddon {
        addon: Addon::Notes,
        enabled: false,
    };
    run(&server, "owner", off).await.unwrap();
    let ended = viewer.next().await;
    assert!(matches!(ended, Some(Server::Closed { .. })), "{ended:?}");
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_note_goes_once_and_its_history_survives_a_dead_worker() {
    let Some(server) = workspace().await else {
        return;
    };
    let (mira, _) = server.sign_in("mira").await;
    // Sent twice at once, a note is made once.
    let create = call("create", server.now(), &new("Page", "text"));
    let (a, b) = tokio::join!(
        execute(&server.state, &mira, &create),
        execute(&server.state, &mira, &create)
    );
    let page: Id = serde_json::from_value(a.unwrap()).unwrap();
    assert_eq!(json!(page), b.unwrap());
    assert_eq!(count(&server, "SELECT count(*) FROM notes").await, 1);
    let kept = note(&server, "Kept", "").await;
    sql(
        &server,
        &format!(
            "INSERT INTO note_revisions SELECT 'r' || n, '{page}', n, 'mira', 'updated', 'x', 'x', 1
             FROM generate_series(1, 80) n"
        ),
    )
    .await;
    let delete = || DeleteNote {
        note: page.clone(),
        revision: None,
    };
    let (a, b) = tokio::join!(
        run(&server, "mira", delete()),
        run(&server, "theo", delete())
    );
    assert!(a.is_ok() != b.is_ok());
    // The history is closed before it is removed.
    let asked = NoteHistory { note: page.clone() };
    assert_eq!(code(ask(&server, "viewer", asked).await), Code::NotFound);
    let number = 1;
    let asked = GetRevision {
        note: page.clone(),
        number,
    };
    assert_eq!(code(ask(&server, "viewer", asked).await), Code::NotFound);
    sql(
        &server,
        &format!(
            "UPDATE jobs SET state = 'running', lease = 'dead', lease_until = {}
             WHERE kind = 'notes.purge'",
            server.now() + 60_000
        ),
    )
    .await;
    drain(&server).await;
    assert_eq!(
        count(&server, "SELECT count(*) FROM note_revisions").await,
        82
    );
    server.advance(60_001);
    tokio::join!(drain(&server), drain(&server));
    assert_eq!(
        count(&server, "SELECT count(*) FROM note_revisions").await,
        1
    );
    assert_eq!(history(&server, &kept).await.len(), 1);
    let logged = "SELECT count(*) FROM audit_log WHERE action = 'workspaceNotes.deleteNote'";
    assert_eq!(count(&server, logged).await, 1);
    server.close().await;
}

/// Only a command that carries a note may be large, on both ways in.
#[tokio::test(flavor = "multi_thread")]
async fn a_large_frame_must_begin_as_a_note() {
    let Some(server) = workspace().await else {
        return;
    };
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    let http = reqwest::Client::new();
    let post = async |body: String| {
        http.post(format!("http://{}{}", server.address, aulora_api::COMMAND))
            .bearer_auth(&token)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    let long = "x".repeat(300_000);
    let epoch = socket.epoch;
    let frame = |op: &str, name: &str| {
        format!(r#"{{"op":"{op}","epoch":{epoch},"name":"{name}","args":{{"title":"{long}"}}}}"#)
    };
    let command = |frame: &str| format!(r#"{{"type":"command",{}"#, &frame[1..]);
    let raw = async |socket: &mut Socket, text: String| {
        socket.send_text(text).await;
        socket.next().await
    };
    // It names the operation that failed, so that nobody waits for an answer.
    let other = frame("other", "notes.create_folder");
    let Some(Server::Failed { op, error }) = raw(&mut socket, command(&other)).await else {
        panic!()
    };
    assert_eq!((op, error.code), (id("other"), Code::Invalid));
    assert_eq!(post(other).await, 413);
    // With the arguments first, nobody knows yet what it is.
    let hidden = format!(r#"{{"args":{{"title":"{long}"}},"name":"notes.create"}}"#);
    let answer = raw(&mut socket, command(&hidden)).await;
    assert_eq!(answer, Some(Server::Invalid));
    assert_eq!(post(hidden).await, 413);
    // A second name after the arguments makes the whole frame invalid.
    let start = frame("two", "notes.create");
    let two = format!(
        r#"{},"name":"notes.create_folder"}}"#,
        &start[..start.len() - 1]
    );
    let answer = raw(&mut socket, command(&two)).await;
    assert_eq!(answer, Some(Server::Invalid));
    // The same length is fine for a note.
    let note = call("long", epoch, &new("Long", &"é".repeat(100_000)));
    let mut note = serde_json::to_string(&note).unwrap();
    note.push_str(&" ".repeat(100_000));
    assert_eq!(post(note).await, 200);
    assert_eq!(count(&server, "SELECT count(*) FROM notes").await, 1);
    server.close().await;
}
