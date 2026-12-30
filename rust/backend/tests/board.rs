//! Boards through their commands, queries and streams. The seam for files is
//! tested in `src/board/tests.rs`.
mod support;

use aulora_api::{
    Client, Code, Command, Id, Query, Server,
    access::{Addon, AssignRole, Kick, Permission, Permissions, SetAddon, TimeOut, UnassignRole},
    board::*,
};
use aulora_backend::{Result, execute, modules, query, run_next};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::time::Duration;
use support::{Fixture, Socket, call, server};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn ids(names: &[&str]) -> Vec<Id> {
    names.iter().map(|name| id(name)).collect()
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

/// `mira` and `theo` edit, `boss` only manages, `vera` only looks and comments,
/// and `nobody` has no right to boards. `stranger` isn't a member.
async fn workspace() -> Option<Fixture> {
    let server = server(modules()).await?;
    for name in [
        "owner", "boss", "mira", "theo", "vera", "nobody", "stranger",
    ] {
        server.sign_in(name).await;
    }
    let bits = |list: &[Permission]| Permissions::of(list).bits();
    let look = bits(&[Permission::ViewKanban, Permission::CommentKanban]);
    let edit = bits(&[Permission::EditKanban]);
    let manage = bits(&[Permission::ManageKanban, Permission::ViewKanban]);
    sql(
        &server,
        &format!(
            "UPDATE workspace SET id = 'w', claimed_at = 1, settings = '{{\"addons\":[\"kanban\"]}}';
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('everyone', 'everyone', 0, 0), ('lookers', 'lookers', 1, {look}),
                ('editors', 'editors', 2, {edit}), ('managers', 'managers', 3, {manage});
             INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1),
                ('boss', false, 2), ('mira', false, 3), ('theo', false, 4), ('vera', false, 5),
                ('nobody', false, 6);
             INSERT INTO member_roles VALUES ('boss', 'managers'), ('mira', 'lookers'),
                ('mira', 'editors'), ('theo', 'lookers'), ('theo', 'editors'), ('vera', 'lookers');"
        ),
    )
    .await;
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

async fn board(server: &Fixture, private: bool, members: &[&str]) -> Id {
    let command = CreateBoard {
        name: "LaunchOfTheNewProduct".into(),
        private,
        members: ids(members),
    };
    run(server, "boss", command).await.unwrap()
}

fn new_card(board: &Id, column: &str, title: &str) -> CreateCard {
    CreateCard {
        board: board.clone(),
        column: column.into(),
        title: title.into(),
        github_link: None,
    }
}

async fn card(server: &Fixture, board: &Id, column: &str, title: &str) -> Id {
    run(server, "mira", new_card(board, column, title))
        .await
        .unwrap()
}

fn to(card: &Id, column: &str, before: Option<&Id>) -> MoveCard {
    MoveCard {
        card: card.clone(),
        column: column.into(),
        before: before.cloned(),
    }
}

async fn read(server: &Fixture, card: &Id) -> Card {
    let card = card.clone();
    ask(server, "owner", GetCard { card }).await.unwrap()
}

fn start(card: &Id) -> StartTimer {
    StartTimer { card: card.clone() }
}
fn stop(card: &Id) -> StopTimer {
    StopTimer { card: card.clone() }
}
fn archive(card: &Id, archived: bool) -> ArchiveCard {
    ArchiveCard {
        card: card.clone(),
        archived,
    }
}
fn say(card: &Id, body: &str) -> AddComment {
    AddComment {
        card: card.clone(),
        body: body.into(),
        mentions: vec![],
    }
}
fn share(board: &Id, revision: i64, private: bool, members: &[&str]) -> ShareBoard {
    ShareBoard {
        board: board.clone(),
        revision,
        private,
        members: ids(members),
    }
}
fn settings(board: &Id, revision: i64) -> UpdateBoard {
    UpdateBoard {
        board: board.clone(),
        revision,
        name: None,
        description: None,
        columns: None,
        labels: None,
    }
}
fn column(id: &str, wip_limit: Option<u32>) -> Column {
    Column {
        id: id.into(),
        name: id.to_uppercase(),
        wip_limit,
    }
}

/// Subscribes and reads the snapshot with its cursor, up to `Ready`.
async fn snapshot<T: serde::de::DeserializeOwned>(socket: &mut Socket, stream: &str) -> (T, i64) {
    socket.subscribe(stream, None).await;
    let Some(Server::Snapshot { data, head, .. }) = socket.next().await else {
        panic!("no snapshot of {stream}");
    };
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    (serde_json::from_value(data).unwrap(), head)
}

/// The next event: its kind, number and data.
async fn event(socket: &mut Socket) -> (String, i64, Option<Value>) {
    match socket.next().await {
        Some(Server::Event {
            kind, seq, data, ..
        }) => (kind, seq, data),
        other => panic!("no event but {other:?}"),
    }
}

/// The active cards of a column from top to bottom. No two may share a place.
async fn order(server: &Fixture, board: &Id, column: &str) -> Vec<Id> {
    let rows: Vec<(String, i32)> = sqlx::query_as(
        "SELECT id, position FROM cards WHERE board_id = $1 AND column_id = $2 AND NOT archived
         ORDER BY position",
    )
    .bind(board.as_str())
    .bind(column)
    .fetch_all(server.state.pool())
    .await
    .unwrap();
    assert!(
        rows.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "{rows:?}"
    );
    rows.into_iter().map(|(card, _)| id(&card)).collect()
}

/// Every request, sent by people who lack the right for it.
#[tokio::test(flavor = "multi_thread")]
async fn each_right_opens_only_its_own_commands() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let card = card(&server, &board, "todo", "One").await;
    let comment = run(&server, "mira", say(&card, "Mine")).await.unwrap();
    let edit = [
        (
            "board.create_card",
            json!({"board": board, "column": "todo", "title": "x"}),
        ),
        ("board.update_card", json!({"card": card, "revision": 0})),
        ("board.move_card", json!({"card": card, "column": "done"})),
        (
            "board.archive_card",
            json!({"card": card, "archived": true}),
        ),
        ("board.start_timer", json!({"card": card})),
        ("board.attach_file", json!({"card": card, "file": "f"})),
        ("board.detach_file", json!({"card": card, "file": "f"})),
    ];
    let manage = [
        ("board.create", json!({"name": "x"})),
        ("board.update", json!({"board": board, "revision": 0})),
        (
            "board.share",
            json!({"board": board, "revision": 0, "private": true, "members": []}),
        ),
        ("board.archive", json!({"board": board, "archived": true})),
        ("board.delete", json!({"board": board})),
        ("board.delete_card", json!({"card": card})),
        // Someone else's comment.
        (
            "board.edit_comment",
            json!({"comment": comment, "revision": 0, "body": "x"}),
        ),
        ("board.delete_comment", json!({"comment": comment})),
    ];
    let look = [("board.add_comment", json!({"card": card, "body": "x"}))];
    let send = async |user: &str, name: &str, args: &Value| {
        let (caller, _) = server.sign_in(user).await;
        let call = aulora_api::Call {
            op: id(&format!("op-{}", rand::random::<u64>())),
            epoch: server.now(),
            name: name.into(),
            args: args.clone(),
        };
        code(execute(&server.state, &caller, &call).await)
    };
    for (users, commands) in [
        (&["boss", "vera", "nobody", "stranger"][..], &edit[..]),
        (&["theo", "vera", "nobody", "stranger"][..], &manage[..]),
        (&["boss", "nobody", "stranger"][..], &look[..]),
    ] {
        for &user in users {
            for &(name, ref args) in commands {
                assert_eq!(send(user, name, args).await, Code::Denied, "{user} {name}");
            }
        }
    }
    let queries = [
        ("board.card", json!({"card": card})),
        ("board.comments", json!({"card": card, "before": null})),
        ("board.search", json!({})),
    ];
    for user in ["nobody", "stranger"] {
        let (caller, token) = server.sign_in(user).await;
        for (name, args) in &queries {
            let refused = query(&server.state, &caller, name, args.clone()).await;
            assert_eq!(code(refused), Code::Denied, "{user} {name}");
        }
        let mut socket = server.connect(&token).await;
        for stream in [
            "boards".into(),
            format!("board:{board}"),
            format!("card:{card}"),
        ] {
            socket.subscribe(&stream, None).await;
            let answer = socket.next().await;
            assert!(matches!(answer, Some(Server::Closed { .. })), "{stream}");
        }
    }
    // Nothing above changed anything.
    assert_eq!(read(&server, &card).await.summary.revision, 0);
    assert_eq!(count(&server, "SELECT count(*) FROM boards").await, 1);

    // A timeout leaves reading. The switch of the operator closes everything.
    let pause = TimeOut {
        user: id("mira"),
        duration_ms: Some(60_000),
    };
    run(&server, "owner", pause).await.unwrap();
    let get = || GetCard { card: card.clone() };
    ask(&server, "mira", get()).await.unwrap();
    let late = run(&server, "mira", new_card(&board, "todo", "x")).await;
    assert_eq!(code(late), Code::Denied);
    assert_eq!(
        code(run(&server, "mira", say(&card, "x")).await),
        Code::Denied
    );
    sql(&server, "UPDATE workspace SET settings = '{}'").await;
    assert_eq!(code(ask(&server, "owner", get()).await), Code::Denied);
    let late = run(&server, "owner", new_card(&board, "todo", "x")).await;
    assert_eq!(code(late), Code::Denied);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_board_is_missing_for_everyone_else() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, true, &["mira"]).await;
    let card = card(&server, &board, "todo", "Secret").await;
    let comment = run(&server, "mira", say(&card, "Secret")).await.unwrap();
    for (name, args) in [
        (
            "board.create_card",
            json!({"board": board, "column": "todo", "title": "x"}),
        ),
        ("board.update_card", json!({"card": card, "revision": 0})),
        ("board.move_card", json!({"card": card, "column": "done"})),
        (
            "board.archive_card",
            json!({"card": card, "archived": true}),
        ),
        ("board.delete_card", json!({"card": card})),
        ("board.start_timer", json!({"card": card})),
        ("board.stop_timer", json!({"card": card})),
        ("board.add_comment", json!({"card": card, "body": "x"})),
        (
            "board.edit_comment",
            json!({"comment": comment, "revision": 0, "body": "x"}),
        ),
        ("board.delete_comment", json!({"comment": comment})),
        ("board.archive", json!({"board": board, "archived": true})),
        ("board.delete", json!({"board": board})),
    ] {
        let (theo, _) = server.sign_in("theo").await;
        let call = aulora_api::Call {
            op: id(&format!("op-{name}").replace('.', "-")),
            epoch: server.now(),
            name: name.into(),
            args,
        };
        let refused = execute(&server.state, &theo, &call).await;
        assert_eq!(code(refused), Code::NotFound, "{name}");
    }
    let get = || GetCard { card: card.clone() };
    assert_eq!(code(ask(&server, "theo", get()).await), Code::NotFound);
    let titles = || CardTitles {
        cards: vec![card.clone(), id("missing")],
    };
    assert!(ask(&server, "theo", titles()).await.unwrap().is_empty());
    let known = CardTitle {
        card: card.clone(),
        board: board.clone(),
        title: read(&server, &card).await.summary.title,
    };
    assert_eq!(ask(&server, "mira", titles()).await.unwrap(), [known]);
    let find = || SearchCards {
        text: "secret".into(),
        ..everything()
    };
    assert!(ask(&server, "theo", find()).await.unwrap().hits.is_empty());
    let there = SearchCards {
        board: Some(board.clone()),
        ..find()
    };
    assert_eq!(code(ask(&server, "theo", there).await), Code::NotFound);
    let (_, token) = server.sign_in("theo").await;
    let mut theo = server.connect(&token).await;
    let (boards, _): (Vec<BoardSummary>, _) = snapshot(&mut theo, "boards").await;
    assert!(boards.is_empty());
    for stream in [format!("board:{board}"), format!("card:{card}")] {
        theo.subscribe(&stream, None).await;
        let Some(Server::Closed { error, .. }) = theo.next().await else {
            panic!()
        };
        assert_eq!(error.code, Code::NotFound);
    }
    // Its people and whoever manages boards see it, as in 1.x.
    for user in ["mira", "boss", "owner"] {
        assert_eq!(ask(&server, user, find()).await.unwrap().hits.len(), 1);
    }
    // Only its members can be on its cards, and only members of the workspace
    // can be its members.
    let assign = |user: &str| UpdateCard {
        assignees: Some(ids(&[user])),
        ..UpdateCard::new(card.clone(), 0)
    };
    for user in ["theo", "stranger"] {
        let refused = run(&server, "mira", assign(user)).await;
        assert_eq!(code(refused), Code::Invalid);
    }
    run(&server, "mira", assign("mira")).await.unwrap();
    let foreign = share(&board, 0, true, &["mira", "stranger"]);
    assert_eq!(code(run(&server, "boss", foreign).await), Code::Invalid);
    // Someone who has left can stay on the list.
    sql(&server, "DELETE FROM members WHERE user_id = 'mira'").await;
    let more = share(&board, 0, true, &["mira", "vera"]);
    assert_eq!(run(&server, "boss", more).await.unwrap(), 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_hold_when_two_people_act_at_once() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let columns = vec![
        column("todo", None),
        column("doing", Some(1)),
        column("done", None),
    ];
    let limited = UpdateBoard {
        columns: Some(columns),
        ..settings(&board, 0)
    };
    run(&server, "boss", limited).await.unwrap();
    let one = card(&server, &board, "todo", "One").await;
    let two = card(&server, &board, "todo", "Two").await;
    for _ in 0..5 {
        let (a, b) = tokio::join!(
            run(&server, "mira", to(&one, "doing", None)),
            run(&server, "theo", to(&two, "doing", None))
        );
        let refused = match (a, b) {
            (Ok(_), Err(e)) | (Err(e), Ok(_)) => e.code(),
            other => panic!("{other:?}"),
        };
        assert_eq!(refused, Code::Conflict);
        let doing = order(&server, &board, "doing").await;
        assert_eq!(doing.len(), 1);
        run(&server, "mira", to(&doing[0], "todo", None))
            .await
            .unwrap();
    }
    // The limit counts what isn't archived, for new and restored cards too.
    run(&server, "mira", to(&one, "doing", None)).await.unwrap();
    let full = run(&server, "mira", new_card(&board, "doing", "x")).await;
    assert_eq!(code(full), Code::Conflict);
    run(&server, "mira", archive(&one, true)).await.unwrap();
    run(&server, "mira", to(&two, "doing", None)).await.unwrap();
    let back = run(&server, "mira", archive(&one, false)).await;
    assert_eq!(code(back), Code::Conflict);
    // Moving inside a column that is already over its limit adds nothing.
    run(&server, "mira", to(&two, "done", None)).await.unwrap();
    run(&server, "mira", archive(&one, false)).await.unwrap();
    sql(
        &server,
        "UPDATE cards SET column_id = 'doing', position = 1 WHERE column_id = 'done'",
    )
    .await;
    run(&server, "mira", to(&two, "doing", Some(&one)))
        .await
        .unwrap();
    assert_eq!(order(&server, &board, "doing").await, [two, one]);

    // The last card and the last board go to one of two.
    sql(
        &server,
        &format!(
            "INSERT INTO cards (id, board_id, content, column_id, position, creator, created_at,
                updated_at) SELECT 'c' || n, '{board}', 'x', 'todo', n, 'mira', 1, 1
             FROM generate_series(0, 496) n;
             INSERT INTO boards (id, content, private, creator, created_at, updated_at)
             SELECT 'b' || n, 'x', false, 'boss', 1, 1 FROM generate_series(1, 198) n"
        ),
    )
    .await;
    let (a, b) = tokio::join!(
        run(&server, "mira", new_card(&board, "todo", "x")),
        run(&server, "theo", new_card(&board, "todo", "x"))
    );
    assert!(a.is_ok() != b.is_ok());
    let new = || CreateBoard {
        name: "x".into(),
        private: false,
        members: vec![],
    };
    let (a, b) = tokio::join!(run(&server, "boss", new()), run(&server, "owner", new()));
    assert!(a.is_ok() != b.is_ok());
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn positions_stay_whole_when_moves_cross() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let mut cards = Vec::new();
    for n in 0..6 {
        cards.push(card(&server, &board, "todo", &n.to_string()).await);
    }
    assert_eq!(order(&server, &board, "todo").await, cards);
    run(&server, "mira", to(&cards[5], "todo", Some(&cards[0])))
        .await
        .unwrap();
    assert_eq!(
        order(&server, &board, "todo").await[..2],
        [cards[5].clone(), cards[0].clone()]
    );
    for round in 0..8 {
        let (a, b) = (&cards[round % 6], &cards[(round + 1) % 6]);
        let column = ["todo", "done"][round % 2];
        let (first, second) = tokio::join!(
            run(&server, "mira", to(a, column, None)),
            run(&server, "theo", to(b, column, None))
        );
        first.unwrap();
        second.unwrap();
        let mut all = order(&server, &board, "todo").await;
        all.extend(order(&server, &board, "done").await);
        all.sort();
        let mut expected = cards.clone();
        expected.sort();
        assert_eq!(all, expected);
    }
    // The card that one wanted to stand before has gone elsewhere.
    run(&server, "mira", to(&cards[0], "todo", None))
        .await
        .unwrap();
    run(&server, "mira", to(&cards[1], "done", None))
        .await
        .unwrap();
    let late = run(&server, "theo", to(&cards[0], "todo", Some(&cards[1]))).await;
    assert_eq!(code(late), Code::Conflict);
    let nowhere = run(&server, "theo", to(&cards[0], "nowhere", None)).await;
    assert_eq!(code(nowhere), Code::Conflict);

    // A restored card returns to its place.
    let before = order(&server, &board, "todo").await;
    run(&server, "mira", archive(&before[0], true))
        .await
        .unwrap();
    order(&server, &board, "done").await;
    run(&server, "mira", archive(&before[0], false))
        .await
        .unwrap();
    assert_eq!(order(&server, &board, "todo").await, before);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_keeps_every_field_and_nobody_overwrites_another() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let label = Label {
        id: "bug".into(),
        name: "Bug".into(),
        color: "#FF0000".into(),
    };
    let labels = UpdateBoard {
        labels: Some(vec![label]),
        ..settings(&board, 0)
    };
    run(&server, "boss", labels).await.unwrap();
    let new = CreateCard {
        github_link: Some("https://github.com/acme/app".into()),
        ..new_card(&board, "todo", " TitleOfTheSecretCard ")
    };
    let card = run(&server, "mira", new).await.unwrap();
    let edit = |revision| UpdateCard::new(card.clone(), revision);
    let item = ChecklistItem {
        id: "a".into(),
        text: "ItemOfTheSecretCards".into(),
        done: true,
    };
    let link = Link {
        kind: LinkKind::Message,
        id: id("m"),
        within: Some(id("c")),
    };
    let full = UpdateCard {
        notes: Some("NotesOfTheSecretCard".into()),
        checklist: Some(vec![item.clone()]),
        github_links: Some(vec!["https://github.com/acme/app/issues/1".into()]),
        links: Some(vec![link.clone()]),
        labels: Some(vec!["bug".into()]),
        assignees: Some(ids(&["vera", "theo"])),
        priority: Some(Priority::High),
        start_at: Some(Some(100)),
        due_at: Some(Some(200)),
        estimate_minutes: Some(Some(90.5)),
        ..edit(0)
    };
    assert_eq!(run(&server, "mira", full).await.unwrap(), 1);
    let stored = read(&server, &card).await;
    assert_eq!(stored.summary.title, "TitleOfTheSecretCard");
    assert_eq!(stored.notes, "NotesOfTheSecretCard");
    assert_eq!(stored.checklist, [item]);
    assert_eq!(stored.links, [link]);
    assert_eq!(stored.summary.links, 2);
    assert_eq!(stored.summary.assignees, ids(&["vera", "theo"]));
    assert_eq!(stored.summary.priority, Priority::High);
    assert_eq!(
        (stored.summary.checklist_done, stored.summary.has_notes),
        (1, true)
    );
    assert_eq!(
        (stored.summary.start_at, stored.summary.due_at),
        (Some(100), Some(200))
    );
    assert_eq!(stored.summary.estimate_minutes, Some(90.5));

    // Two people save at once: one of them is told, and nothing is mixed.
    let write = |text: &str| UpdateCard {
        notes: Some(text.into()),
        ..edit(1)
    };
    let (a, b) = tokio::join!(
        run(&server, "mira", write("words that mira wrote")),
        run(&server, "theo", write("words that theo wrote"))
    );
    let expected = if a.is_ok() {
        "words that mira wrote"
    } else {
        "words that theo wrote"
    };
    let refused = if a.is_ok() { b } else { a };
    assert_eq!(code(refused), Code::Conflict);
    assert_eq!(read(&server, &card).await.notes, expected);
    // A move, a comment or the timer doesn't get in the way of an editor.
    run(&server, "theo", to(&card, "done", None)).await.unwrap();
    run(&server, "theo", say(&card, "hi")).await.unwrap();
    let clear = UpdateCard {
        due_at: Some(None),
        ..edit(2)
    };
    assert_eq!(run(&server, "mira", clear).await.unwrap(), 3);
    let stored = read(&server, &card).await;
    assert_eq!(
        (stored.summary.start_at, stored.summary.due_at),
        (Some(100), None)
    );
    assert_eq!(stored.summary.column, "done");

    let bad = [
        UpdateCard {
            title: Some(" ".into()),
            ..edit(3)
        },
        UpdateCard {
            title: Some("x".repeat(201)),
            ..edit(3)
        },
        UpdateCard {
            notes: Some("x".repeat(30_001)),
            ..edit(3)
        },
        UpdateCard {
            due_at: Some(Some(99)),
            ..edit(3)
        },
        UpdateCard {
            due_at: Some(Some(-1)),
            ..edit(3)
        },
        UpdateCard {
            estimate_minutes: Some(Some(525_601.0)),
            ..edit(3)
        },
        UpdateCard {
            assignees: Some(ids(&["stranger"])),
            ..edit(3)
        },
        UpdateCard {
            assignees: Some(ids(&["mira", "mira"])),
            ..edit(3)
        },
        UpdateCard {
            github_links: Some(vec!["javascript:alert(1)".into()]),
            ..edit(3)
        },
    ];
    for command in bad {
        let refused = run(&server, "mira", command.clone()).await;
        assert_eq!(code(refused), Code::Invalid, "{command:?}");
    }
    let gone = UpdateCard {
        labels: Some(vec!["gone".into()]),
        ..edit(3)
    };
    assert_eq!(code(run(&server, "mira", gone).await), Code::Conflict);

    // Nothing that people wrote is readable in the database.
    let tables = [
        "boards",
        "cards",
        "card_comments",
        "card_activity",
        "stream_events",
        "receipts",
        "audit_log",
        "jobs",
    ];
    let words = [
        "LaunchOfTheNewProduct",
        "TitleOfTheSecretCard",
        "ItemOfTheSecretCards",
        "NotesOfTheSecretCard",
        "words that mira wrote",
        "words that theo wrote",
    ];
    let readable = server.readable(&tables, &words).await;
    assert!(readable.is_empty(), "{readable:?}");
    for table in tables {
        let hits = format!("SELECT count(*) FROM {table} t WHERE t::text LIKE '%Created card%'");
        assert_eq!(count(&server, &hits).await, 0, "{table}");
    }

    // A card that can't be opened doesn't close the board, and isn't lost.
    sql(&server, "UPDATE cards SET content = 'damaged'").await;
    let stored = read(&server, &card).await;
    assert!(stored.summary.damaged && stored.summary.title.is_empty());
    assert_eq!(code(run(&server, "mira", write("x")).await), Code::Conflict);
    let save = UpdateCard {
        priority: Some(Priority::Low),
        ..edit(3)
    };
    assert_eq!(code(run(&server, "mira", save).await), Code::Conflict);
    let kept = "SELECT count(*) FROM cards WHERE content = 'damaged'";
    assert_eq!(count(&server, kept).await, 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn board_settings_never_leave_a_card_behind() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let card = card(&server, &board, "todo", "One").await;
    run(&server, "mira", archive(&card, true)).await.unwrap();
    let columns = |list: Vec<Column>, revision| UpdateBoard {
        columns: Some(list),
        ..settings(&board, revision)
    };
    // An archived card counts.
    let drop = columns(vec![column("done", None)], 0);
    assert_eq!(
        code(run(&server, "boss", drop.clone()).await),
        Code::Conflict
    );
    for bad in [
        columns(vec![], 0),
        columns(vec![column("todo", Some(0))], 0),
        columns(vec![column("todo", Some(501))], 0),
        columns(vec![column("todo", None), column("todo", None)], 0),
        columns(vec![column("todo", None), column("a b", None)], 0),
        columns((0..21).map(|n| column(&format!("c{n}"), None)).collect(), 0),
        UpdateBoard {
            name: Some("".into()),
            ..settings(&board, 0)
        },
        UpdateBoard {
            description: Some("x".repeat(5001)),
            ..settings(&board, 0)
        },
    ] {
        assert_eq!(
            code(run(&server, "boss", bad.clone()).await),
            Code::Invalid,
            "{bad:?}"
        );
    }
    let rename = UpdateBoard {
        name: Some("Sprint".into()),
        ..settings(&board, 0)
    };
    let (a, b) = tokio::join!(
        run(&server, "boss", rename.clone()),
        run(&server, "owner", rename.clone())
    );
    assert!(a.is_ok() != b.is_ok());
    // An archived board can be read and restored, and nothing else.
    let shelve = |archived| ArchiveBoard {
        board: board.clone(),
        archived,
    };
    run(&server, "boss", shelve(true)).await.unwrap();
    let rename = UpdateBoard {
        revision: 1,
        ..rename
    };
    assert_eq!(
        code(run(&server, "boss", rename.clone()).await),
        Code::Denied
    );
    assert_eq!(
        code(run(&server, "mira", archive(&card, false)).await),
        Code::Denied
    );
    assert_eq!(
        code(run(&server, "mira", say(&card, "x")).await),
        Code::Denied
    );
    assert_eq!(read(&server, &card).await.summary.title, "One");
    run(&server, "boss", shelve(false)).await.unwrap();
    // So can an archived card.
    assert_eq!(
        code(run(&server, "mira", say(&card, "x")).await),
        Code::Denied
    );
    assert_eq!(
        code(run(&server, "mira", to(&card, "done", None)).await),
        Code::Denied
    );
    run(&server, "mira", archive(&card, false)).await.unwrap();
    run(&server, "mira", to(&card, "done", None)).await.unwrap();
    let drop = UpdateBoard {
        revision: 1,
        ..drop
    };
    assert_eq!(run(&server, "boss", drop).await.unwrap(), 2);

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_log WHERE action LIKE 'kanban.%' ORDER BY id")
            .fetch_all(server.state.pool())
            .await
            .unwrap();
    for action in ["createBoard", "updateBoard", "archiveBoard", "restoreBoard"] {
        assert!(actions.contains(&format!("kanban.{action}")), "{actions:?}");
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn comments_are_paged_moderated_and_limited() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let card = card(&server, &board, "todo", "One").await;
    let (_, token) = server.sign_in("vera").await;
    let mut vera = server.connect(&token).await;
    let _: (Value, i64) = snapshot(&mut vera, "user:vera").await;
    let assign = UpdateCard {
        assignees: Some(ids(&["vera"])),
        ..UpdateCard::new(card.clone(), 0)
    };
    run(&server, "mira", assign).await.unwrap();
    let notice = |data: Option<Value>| serde_json::from_value::<Notice>(data.unwrap()).unwrap();
    let (kind, _, data) = event(&mut vera).await;
    let told = notice(data);
    assert_eq!(
        (kind.as_str(), &told.card, &told.actor),
        ("board.assigned", &card, &id("mira"))
    );
    let mention = AddComment {
        mentions: ids(&["vera", "nobody", "stranger", "mira"]),
        ..say(&card, "Look")
    };
    let first = run(&server, "mira", mention).await.unwrap();
    // One notice for one comment, although vera also has the card.
    let (kind, _, data) = event(&mut vera).await;
    assert_eq!(
        (kind.as_str(), notice(data).comment),
        ("board.mentioned", Some(first.clone()))
    );
    run(&server, "theo", say(&card, "Me too")).await.unwrap();
    assert_eq!(event(&mut vera).await.0, "board.commented");
    // Not about one's own, and not to people who can't see boards.
    run(&server, "vera", say(&card, "Mine")).await.unwrap();
    assert!(vera.quiet(Duration::from_millis(300)).await);
    let told = "SELECT count(*) FROM stream_events WHERE kind LIKE 'board.%'
        AND stream IN ('user:nobody', 'user:stranger')";
    assert_eq!(count(&server, told).await, 0);

    let change = |revision: i64, body: &str| EditComment {
        comment: first.clone(),
        revision,
        body: body.into(),
    };
    let remove = || DeleteComment {
        comment: first.clone(),
        revision: None,
    };
    assert_eq!(
        code(run(&server, "theo", change(0, "x")).await),
        Code::Denied
    );
    assert_eq!(code(run(&server, "theo", remove()).await), Code::Denied);
    assert_eq!(
        code(run(&server, "mira", change(0, " ")).await),
        Code::Invalid
    );
    assert_eq!(
        code(run(&server, "mira", say(&card, &"x".repeat(10_001))).await),
        Code::Invalid
    );
    server.advance(1000);
    assert_eq!(run(&server, "mira", change(0, "Look")).await.unwrap(), 1);
    // Mira's other device hasn't seen that, so its words don't take the place of these.
    let late = run(&server, "mira", change(0, "Never mind")).await;
    assert_eq!(code(late), Code::Conflict);
    let (a, b) = tokio::join!(
        run(&server, "mira", change(1, "Look here")),
        run(&server, "mira", change(1, "Look here"))
    );
    assert!(a.is_ok() != b.is_ok());
    let page = |before| Comments {
        card: card.clone(),
        before,
    };
    let found = ask(&server, "vera", page(None)).await.unwrap();
    let edited = found.comments.iter().find(|c| c.id == first).unwrap();
    assert_eq!(edited.body.as_deref(), Some("Look here"));
    assert!(edited.updated_at > edited.at);
    assert_eq!(edited.revision, 2);
    // `boss` can't comment, but can moderate. Two at once delete it once.
    let (a, b) = tokio::join!(
        run(&server, "boss", remove()),
        run(&server, "owner", remove())
    );
    assert!(a.is_ok() != b.is_ok());

    sql(&server, "DELETE FROM card_comments").await;
    // One of the 30 is spent, and half of one has come back.
    for _ in 0..29 {
        run(&server, "vera", say(&card, "again")).await.unwrap();
    }
    let limited = run(&server, "vera", say(&card, "again")).await;
    assert_eq!(code(limited), Code::RateLimited);
    server.advance(60_000);
    run(&server, "vera", say(&card, "again")).await.unwrap();
    sql(
        &server,
        &format!(
            "INSERT INTO card_comments SELECT 'old' || n, '{card}', 'vera', 'x', 5, 5
             FROM generate_series(1, 90) n"
        ),
    )
    .await;
    let (mut seen, mut next) = (Vec::new(), None);
    loop {
        let found = ask(&server, "theo", page(next)).await.unwrap();
        assert!(found.comments.len() <= 50);
        seen.extend(found.comments.into_iter().map(|c| (-c.at, c.id)));
        next = found.next;
        if next.is_none() {
            break;
        }
    }
    let all = count(&server, "SELECT count(*) FROM card_comments").await;
    assert_eq!(seen.len() as i64, all);
    assert!(seen.is_sorted_by_key(|(at, _)| *at));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len() as i64, all);
    server.close().await;
}

async fn running(server: &Fixture) -> i64 {
    count(
        server,
        "SELECT count(*) FROM cards WHERE timer_user IS NOT NULL",
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_has_one_timer_and_loses_it_with_their_access() {
    let Some(server) = workspace().await else {
        return;
    };
    let open = board(&server, false, &[]).await;
    let closed = board(&server, true, &["mira", "theo"]).await;
    let one = card(&server, &open, "todo", "One").await;
    let two = card(&server, &closed, "todo", "Two").await;
    // On two boards at once: one timer starts.
    let (a, b) = tokio::join!(
        run(&server, "mira", start(&one)),
        run(&server, "mira", start(&two))
    );
    let refused = match (a, b) {
        (Ok(()), Err(e)) | (Err(e), Ok(())) => e.code(),
        other => panic!("{other:?}"),
    };
    assert_eq!((refused, running(&server).await), (Code::Conflict, 1));
    for card in [&one, &two] {
        run(&server, "mira", stop(card)).await.unwrap();
    }
    sql(&server, "UPDATE cards SET tracked_ms = 0").await;

    run(&server, "mira", start(&one)).await.unwrap();
    assert_eq!(
        code(run(&server, "theo", start(&one)).await),
        Code::Conflict
    );
    server.advance(5000);
    assert_eq!(code(run(&server, "theo", stop(&one)).await), Code::Denied);
    run(&server, "boss", stop(&one)).await.unwrap();
    let timer = read(&server, &one).await.summary.timer;
    assert_eq!((timer.tracked_ms, timer.running), (5000, None));

    // Everything that ends it, each with the time until then.
    let mut expected = 5000;
    let mut ended = async |what: &str| {
        expected += 1000;
        let timer = read(&server, &one).await.summary.timer;
        assert_eq!(
            (timer.tracked_ms, timer.running),
            (expected, None),
            "{what}"
        );
    };
    let begin = async || {
        run(&server, "mira", start(&one)).await.unwrap();
        server.advance(1000);
    };
    begin().await;
    run(&server, "theo", archive(&one, true)).await.unwrap();
    ended("an archived card").await;
    run(&server, "theo", archive(&one, false)).await.unwrap();
    begin().await;
    for archived in [true, false] {
        let board = open.clone();
        run(&server, "boss", ArchiveBoard { board, archived })
            .await
            .unwrap();
    }
    ended("an archived board").await;
    begin().await;
    run(&server, "boss", share(&open, 0, true, &["theo"]))
        .await
        .unwrap();
    ended("a private board").await;
    run(&server, "boss", share(&open, 1, false, &["theo"]))
        .await
        .unwrap();
    begin().await;
    let (user, role) = (id("mira"), id("editors"));
    let take = UnassignRole {
        user: user.clone(),
        role: role.clone(),
    };
    run(&server, "owner", take).await.unwrap();
    ended("a lost role").await;
    run(
        &server,
        "owner",
        AssignRole {
            user: user.clone(),
            role,
        },
    )
    .await
    .unwrap();
    begin().await;
    let pause = |duration_ms| TimeOut {
        user: user.clone(),
        duration_ms,
    };
    run(&server, "owner", pause(Some(60_000))).await.unwrap();
    ended("a timeout").await;
    run(&server, "owner", pause(None)).await.unwrap();
    begin().await;
    // Somebody else's change of access stops nothing.
    run(&server, "owner", Kick { user: id("nobody") })
        .await
        .unwrap();
    assert_eq!(running(&server).await, 1);
    let switch = |enabled| SetAddon {
        addon: Addon::Kanban,
        enabled,
    };
    run(&server, "owner", switch(false)).await.unwrap();
    sql(
        &server,
        "UPDATE workspace SET settings = '{\"addons\":[\"kanban\"]}'",
    )
    .await;
    ended("the switch").await;
    begin().await;
    run(&server, "owner", Kick { user }).await.unwrap();
    ended("a kick").await;
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_board_is_followed_and_resumed_without_a_gap() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let one = card(&server, &board, "todo", "One").await;
    let stream = format!("board:{board}");
    let (_, token) = server.sign_in("vera").await;
    let mut vera = server.connect(&token).await;
    let (view, cursor): (BoardSnapshot, _) = snapshot(&mut vera, &stream).await;
    assert_eq!(view.board.columns.len(), 4);
    assert_eq!(view.cards[0].title, "One");
    let (view, _): (CardSnapshot, _) = snapshot(&mut vera, &format!("card:{one}")).await;
    assert_eq!(view.activity[0].body.as_deref(), Some("Created card"));
    drop(vera);

    // While away: a move, a new card, a comment and a rename.
    let moved = run(&server, "mira", to(&one, "done", None)).await.unwrap();
    assert_eq!(moved, cursor, "whatever comes after that has the move");
    let two = card(&server, &board, "todo", "Two").await;
    run(&server, "mira", say(&two, "Hello")).await.unwrap();
    let rename = UpdateBoard {
        name: Some("Sprint".into()),
        ..settings(&board, 0)
    };
    run(&server, "boss", rename).await.unwrap();
    let head = "SELECT head FROM stream_heads WHERE stream LIKE 'board:%'";
    let head = count(&server, head).await;
    let mut vera = server.connect(&token).await;
    vera.subscribe(&stream, Some(cursor)).await;
    let (mut seen, mut name, mut columns) = (Vec::new(), None, Vec::new());
    for expected in cursor + 1..=head {
        let (kind, seq, data) = event(&mut vera).await;
        assert_eq!(seq, expected);
        let Some(data) = data else { continue };
        match kind.as_str() {
            "card" => {
                let change: CardChange = serde_json::from_value(data).unwrap();
                seen.push((change.id, change.card.unwrap().column));
            }
            "column" => columns.push(serde_json::from_value::<ColumnOrder>(data).unwrap()),
            "board" => name = Some(serde_json::from_value::<Board>(data).unwrap().name),
            other => panic!("{other}"),
        }
    }
    assert!(matches!(vera.next().await, Some(Server::Ready { cursor, .. }) if cursor == head));
    assert_eq!(
        seen,
        [
            (one.clone(), "done".to_owned()),
            (two.clone(), "todo".to_owned())
        ]
    );
    assert_eq!(name.as_deref(), Some("Sprint"));
    assert!(columns.contains(&ColumnOrder {
        column: "done".into(),
        cards: vec![one.clone()]
    }));
    assert!(columns.contains(&ColumnOrder {
        column: "todo".into(),
        cards: vec![two.clone()]
    }));

    // One open card: a comment, its edit, and its end.
    let (view, _): (CardSnapshot, _) = snapshot(&mut vera, &format!("card:{two}")).await;
    let comment = view.comments.comments[0].id.clone();
    vera.send(&Client::Unsubscribe { stream }).await;
    vera.send(&Client::Ping).await;
    assert_eq!(vera.next().await, Some(Server::Pong));
    let edit = EditComment {
        comment: comment.clone(),
        revision: 0,
        body: "Hello again".into(),
    };
    run(&server, "mira", edit).await.unwrap();
    let mut body = None;
    for _ in 0..3 {
        let (kind, _, data) = event(&mut vera).await;
        if kind == "comment" {
            let change: CommentChange = serde_json::from_value(data.unwrap()).unwrap();
            body = change.comment.unwrap().body;
        }
    }
    assert_eq!(body.as_deref(), Some("Hello again"));
    run(
        &server,
        "boss",
        DeleteCard {
            card: two,
            revision: None,
            changes: None,
        },
    )
    .await
    .unwrap();
    let Some(Server::Closed { error, .. }) = vera.next().await else {
        panic!()
    };
    assert_eq!(error.code, Code::NotFound);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_taken_off_a_board_hears_nothing_more() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, true, &["mira", "theo"]).await;
    let card = card(&server, &board, "todo", "One").await;
    let assign = UpdateCard {
        assignees: Some(ids(&["mira", "theo"])),
        ..UpdateCard::new(card.clone(), 0)
    };
    run(&server, "mira", assign).await.unwrap();
    let mut sockets = Vec::new();
    for user in ["theo", "vera"] {
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        let _: (Value, i64) = snapshot(&mut socket, "boards").await;
        sockets.push(socket);
    }
    let [theo, vera] = &mut sockets[..] else {
        panic!()
    };
    let _: (Value, i64) = snapshot(theo, &format!("board:{board}")).await;
    let _: (Value, i64) = snapshot(theo, &format!("card:{card}")).await;
    run(&server, "boss", share(&board, 0, true, &["mira"]))
        .await
        .unwrap();
    // After the answer, not one word more about the board.
    run(&server, "mira", new_card(&board, "todo", "Secret"))
        .await
        .unwrap();
    let (mut closed, mut told) = (0, false);
    for _ in 0..3 {
        match theo.next().await {
            Some(Server::Closed { error, .. }) => {
                assert_eq!(error.code, Code::NotFound);
                closed += 1;
            }
            Some(Server::Event { stream, data, .. }) => {
                let change: BoardChange = serde_json::from_value(data.unwrap()).unwrap();
                told = stream == "boards"
                    && change
                        == BoardChange {
                            id: board.clone(),
                            board: None,
                        };
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(closed == 2 && told);
    assert!(theo.quiet(Duration::from_millis(300)).await);
    // Someone who never saw it learns nothing, not even that something was hidden.
    assert_eq!(event(vera).await.2, None);
    // They are off its cards too, and an open editor notices.
    let left = read(&server, &card).await.summary;
    assert_eq!((left.assignees, left.revision), (ids(&["mira"]), 2));

    run(
        &server,
        "boss",
        DeleteBoard {
            board,
            revision: None,
            cards: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(event(vera).await.2, None);
    server.close().await;
}

/// Between the question and the yes, somebody else can write something that nobody has seen yet.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_deleted_that_was_changed_since_the_question() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let card = card(&server, &board, "todo", "Old room").await;
    let comment = AddComment {
        card: card.clone(),
        body: "Bring nails".into(),
        mentions: vec![],
    };
    let comment = run(&server, "mira", comment).await.unwrap();
    let edit = EditComment {
        comment: comment.clone(),
        revision: 0,
        body: "Bring tar".into(),
    };
    run(&server, "mira", edit).await.unwrap();
    let rename = UpdateCard {
        title: Some("New room".into()),
        ..UpdateCard::new(card.clone(), 0)
    };
    run(&server, "mira", rename).await.unwrap();
    let rename = UpdateBoard {
        name: Some("New rooms".into()),
        ..settings(&board, 0)
    };
    run(&server, "boss", rename).await.unwrap();

    for (seen, is_done) in [(0, false), (1, true)] {
        let revision = Some(seen);
        let comment = DeleteComment {
            comment: comment.clone(),
            revision,
        };
        let card = DeleteCard {
            card: card.clone(),
            revision,
            changes: None,
        };
        let board = DeleteBoard {
            board: board.clone(),
            revision,
            cards: None,
        };
        for done in [
            run(&server, "mira", comment).await,
            run(&server, "boss", card).await,
            run(&server, "boss", board).await,
        ] {
            assert_eq!(done.is_ok(), is_done);
            if !is_done {
                assert_eq!(code(done), Code::Conflict);
            }
        }
    }
    server.close().await;
}

/// What somebody adds inside a card or a board changes no revision of it. The yes of whoever was
/// asked before that isn't about it.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_deleted_with_what_came_into_it_since_the_question() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let old = card(&server, &board, "todo", "Old").await;
    sql(
        &server,
        &format!(
            "UPDATE roles SET permissions = {} WHERE id = 'editors';
             INSERT INTO board_files VALUES ('plan', '{board}', 'mira', 1);",
            Permissions::of(&[Permission::EditKanban, Permission::AttachFiles]).bits()
        ),
    )
    .await;
    let seen = async |cards: &[&Id]| {
        let mut all = vec![];
        for card in cards {
            all.push(read(&server, card).await.summary);
        }
        let of_board = DeleteBoard {
            board: board.clone(),
            revision: Some(0),
            cards: Some(
                all.iter()
                    .map(|own| (own.id.clone(), own.changes))
                    .collect(),
            ),
        };
        (DeleteCard::seen(&all[0]), of_board)
    };

    let (_, before) = seen(&[&old]).await;
    let new = card(&server, &board, "todo", "New").await;
    let late = run(&server, "boss", before).await;
    assert_eq!(code(late), Code::Conflict, "a new card");

    for step in 0..5 {
        let (of_card, of_board) = seen(&[&old, &new]).await;
        let what = match step {
            0 => {
                run(&server, "mira", say(&old, "Bring nails"))
                    .await
                    .unwrap();
                "a comment"
            }
            1 => {
                let comment = sqlx::query_scalar::<_, String>("SELECT id FROM card_comments");
                let comment = comment.fetch_one(server.state.pool()).await.unwrap();
                let edit = EditComment {
                    comment: id(&comment),
                    revision: 0,
                    body: "Bring tar".into(),
                };
                run(&server, "mira", edit).await.unwrap();
                "other words of a comment"
            }
            2 => {
                let attach = AttachFile {
                    card: old.clone(),
                    file: id("plan"),
                };
                run(&server, "mira", attach).await.unwrap();
                "a file"
            }
            3 => {
                run(&server, "mira", start(&old)).await.unwrap();
                "somebody's time"
            }
            _ => {
                let notes = UpdateCard {
                    notes: Some("At the north gate".into()),
                    ..UpdateCard::new(old.clone(), 0)
                };
                run(&server, "mira", notes).await.unwrap();
                "a description"
            }
        };
        let late = run(&server, "boss", of_board).await;
        assert_eq!(code(late), Code::Conflict, "{what} on the board");
        let late = run(&server, "boss", of_card).await;
        assert_eq!(code(late), Code::Conflict, "{what} in the card");
    }

    // Where a card stands, and one less, is no reason to ask again.
    let (_, of_board) = seen(&[&old, &new]).await;
    run(&server, "mira", to(&old, "done", None)).await.unwrap();
    let (of_card, _) = seen(&[&new]).await;
    run(&server, "mira", archive(&new, true)).await.unwrap();
    run(&server, "boss", of_card).await.unwrap();
    run(&server, "boss", of_board).await.unwrap();
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_board_goes_at_once_and_its_rest_survives_a_dead_worker() {
    let Some(server) = workspace().await else {
        return;
    };
    let board = board(&server, false, &[]).await;
    let kept = card(&server, &board, "todo", "Kept").await;
    let gone = card(&server, &board, "todo", "Gone").await;
    sql(
        &server,
        &format!(
            "INSERT INTO card_comments SELECT 'a' || n, '{gone}', 'mira', 'x', 1, 1
             FROM generate_series(1, 2500) n;
             INSERT INTO card_comments SELECT 'b' || n, '{kept}', 'mira', 'x', 1, 1
             FROM generate_series(1, 2500) n;"
        ),
    )
    .await;
    assert_eq!(
        code(
            run(
                &server,
                "mira",
                DeleteCard {
                    card: gone.clone(),
                    revision: None,
                    changes: None
                }
            )
            .await
        ),
        Code::Denied
    );
    // Sent twice at once under one ID, it happens once.
    let (boss, _) = server.sign_in("boss").await;
    let delete = call(
        "delete",
        server.now(),
        &DeleteCard {
            card: gone.clone(),
            revision: None,
            changes: None,
        },
    );
    let (a, b) = tokio::join!(
        execute(&server.state, &boss, &delete),
        execute(&server.state, &boss, &delete)
    );
    assert_eq!(a.unwrap(), b.unwrap());
    let logged = "SELECT count(*) FROM audit_log WHERE action = 'kanban.deleteCard'";
    assert_eq!(count(&server, logged).await, 1);
    assert_eq!(
        code(ask(&server, "owner", GetCard { card: gone }).await),
        Code::NotFound
    );
    assert_eq!(order(&server, &board, "todo").await.len(), 1);
    drain(&server).await;
    assert_eq!(
        count(&server, "SELECT count(*) FROM card_comments").await,
        2500
    );

    run(
        &server,
        "boss",
        DeleteBoard {
            board: board.clone(),
            revision: None,
            cards: None,
        },
    )
    .await
    .unwrap();
    let get = || GetCard { card: kept.clone() };
    assert_eq!(code(ask(&server, "owner", get()).await), Code::NotFound);
    let late = run(&server, "mira", new_card(&board, "todo", "x")).await;
    assert_eq!(code(late), Code::NotFound);
    assert_eq!(
        code(
            run(
                &server,
                "boss",
                DeleteBoard {
                    board,
                    revision: None,
                    cards: None
                }
            )
            .await
        ),
        Code::NotFound
    );
    // A worker took the job and died. Another one takes over when the lease ends,
    // also when two try.
    sql(
        &server,
        &format!(
            "UPDATE jobs SET state = 'running', lease = 'dead', lease_until = {}
             WHERE kind = 'board.purge'",
            server.now() + 60_000
        ),
    )
    .await;
    drain(&server).await;
    assert_eq!(count(&server, "SELECT count(*) FROM cards").await, 1);
    server.advance(60_001);
    tokio::join!(drain(&server), drain(&server));
    for table in [
        "boards",
        "board_members",
        "cards",
        "card_comments",
        "card_activity",
    ] {
        let left = format!("SELECT count(*) FROM {table}");
        assert_eq!(count(&server, &left).await, 0, "{table}");
    }
    let dead = "SELECT count(*) FROM jobs WHERE kind LIKE 'board.%'";
    assert_eq!(count(&server, dead).await, 0);
    server.close().await;
}

fn everything() -> SearchCards {
    serde_json::from_value(json!({})).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_reaches_every_card_that_one_may_read() {
    let Some(server) = workspace().await else {
        return;
    };
    let open = board(&server, false, &[]).await;
    let closed = board(&server, true, &["mira"]).await;
    let labels = UpdateBoard {
        labels: Some(vec![Label {
            id: "bug".into(),
            name: "Bug".into(),
            color: "#ff0000".into(),
        }]),
        ..settings(&open, 0)
    };
    run(&server, "boss", labels).await.unwrap();
    let one = card(&server, &open, "todo", "Café opening").await;
    server.advance(1);
    let two = card(&server, &open, "todo", "Two").await;
    server.advance(1);
    let three = card(&server, &closed, "todo", "Three").await;
    server.advance(1);
    let edit = UpdateCard {
        notes: Some("Order from the CAFÉ".into()),
        labels: Some(vec!["bug".into()]),
        assignees: Some(ids(&["theo"])),
        priority: Some(Priority::Urgent),
        ..UpdateCard::new(two.clone(), 0)
    };
    run(&server, "mira", edit).await.unwrap();
    let find = async |user: &str, search: SearchCards| -> Vec<Id> {
        let page = ask(&server, user, search).await.unwrap();
        assert_eq!(page.next, None);
        page.hits.into_iter().map(|hit| hit.card.id).collect()
    };
    // Last changed first.
    let all = vec![two.clone(), three.clone(), one.clone()];
    assert_eq!(find("mira", everything()).await, all);
    assert_eq!(find("vera", everything()).await, [two.clone(), one.clone()]);
    let text = |text: &str| SearchCards {
        text: text.into(),
        ..everything()
    };
    for word in ["café", "CAFE\u{301}", "caf"] {
        assert_eq!(
            find("mira", text(word)).await,
            [two.clone(), one.clone()],
            "{word}"
        );
    }
    let first = vec![two.clone()];
    for search in [
        SearchCards {
            assignees: ids(&["theo", "vera"]),
            ..everything()
        },
        SearchCards {
            labels: vec!["bug".into()],
            ..everything()
        },
        SearchCards {
            priorities: vec![Priority::Urgent, Priority::Low],
            ..everything()
        },
        SearchCards {
            assignees: ids(&["theo"]),
            ..text("order")
        },
    ] {
        assert_eq!(find("vera", search.clone()).await, first, "{search:?}");
    }
    let free = SearchCards {
        unassigned: true,
        ..everything()
    };
    assert_eq!(find("vera", free.clone()).await, std::slice::from_ref(&one));
    let either = SearchCards {
        assignees: ids(&["theo"]),
        ..free
    };
    assert_eq!(find("vera", either).await, [two.clone(), one.clone()]);
    assert!(
        find(
            "vera",
            SearchCards {
                assignees: ids(&["theo"]),
                ..text("opening")
            }
        )
        .await
        .is_empty()
    );
    run(&server, "mira", archive(&one, true)).await.unwrap();
    let old = SearchCards {
        archived: true,
        ..everything()
    };
    assert_eq!(find("vera", old).await, [one]);
    assert_eq!(find("vera", everything()).await, first);

    // Pages that find nothing still lead on.
    sql(
        &server,
        &format!(
            "INSERT INTO cards (id, board_id, content, column_id, position, creator, created_at,
                updated_at) SELECT 'c' || n, '{open}', 'x', 'todo', n, 'mira', 1, {} + n
             FROM generate_series(1, 150) n",
            server.now()
        ),
    )
    .await;
    let page = ask(&server, "vera", text("order")).await.unwrap();
    assert!(page.hits.is_empty() && page.next.is_some());
    let rest = SearchCards {
        before: page.next,
        ..text("order")
    };
    assert_eq!(find("vera", rest).await, first);
    server.close().await;
}

/// Whoever lets a bot onto a private board lets in those who hold it, and nobody who comes later.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_shows_a_private_board_to_nobody_who_is_not_on_it() {
    use aulora_api::bots::{
        Bots, CreateBot, Language, SetGrants, SetToken, SwitchBot, TOKEN_PREFIX, Template,
    };
    let Some(server) = workspace().await else {
        return;
    };
    let manage = Permissions::of(&[Permission::ManageBots]).bits();
    let roles = format!(
        "INSERT INTO roles (id, name, position, permissions) VALUES ('makers', 'makers', 4, {manage});
         INSERT INTO member_roles VALUES ('theo', 'makers'), ('vera', 'makers')"
    );
    sql(&server, &roles).await;
    let new = CreateBot {
        name: "Helper".into(),
        description: None,
        language: Language::Python,
        template: Template::Blank,
    };
    let bot = run(&server, "owner", new).await.unwrap();
    let grants = SetGrants {
        bot: bot.clone(),
        grants: Permissions::of(&[Permission::ViewKanban]),
        channels: None,
        before: None,
    };
    run(&server, "owner", grants).await.unwrap();
    let on = SwitchBot {
        bot: bot.clone(),
        enabled: true,
    };
    run(&server, "owner", on).await.unwrap();
    let account = ask(&server, "owner", Bots {}).await.unwrap()[0]
        .user
        .clone();
    let new_token = || SetToken {
        bot: bot.clone(),
        token: format!(
            "{TOKEN_PREFIX}{}",
            (0..43)
                .map(|_| char::from(b'a' + rand::random_range(0..26u8)))
                .collect::<String>()
        ),
    };
    run(&server, "vera", new_token()).await.unwrap();
    let works = "SELECT count(*) FROM bots WHERE token_hash IS NOT NULL";

    // `vera` isn't on this one, and whoever made it let the bot in all the same.
    let first = board(&server, true, &["mira", account.as_str()]).await;
    let secret = card(&server, &first, "todo", "Secret").await;
    let read_as = async |user: &str| {
        let card = secret.clone();
        ask(&server, user, GetCard { card }).await
    };
    assert_eq!(code(read_as("vera").await), Code::NotFound);
    read_as(account.as_str()).await.unwrap();
    let look_again = TimeOut {
        user: id("vera"),
        duration_ms: Some(1000),
    };
    run(&server, "owner", look_again).await.unwrap();
    assert_eq!(count(&server, works).await, 1);

    // From this one `vera` is taken off, and the bot isn't.
    let second = board(&server, true, &["mira", "vera", account.as_str()]).await;
    let without = share(&second, 0, true, &["boss", "mira", account.as_str()]);
    run(&server, "boss", without).await.unwrap();
    assert_eq!(count(&server, works).await, 0);

    // `theo` is on neither. So with their token the bot leaves both.
    run(&server, "theo", new_token()).await.unwrap();
    assert_eq!(code(read_as(account.as_str()).await), Code::NotFound);
    let named = format!("SELECT count(*) FROM board_members WHERE user_id = '{account}'");
    assert_eq!(count(&server, &named).await, 0);
    read_as("mira").await.unwrap();
    server.close().await;
}
