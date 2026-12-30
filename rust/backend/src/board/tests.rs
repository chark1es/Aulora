//! What other features call. Commands are tested in `tests/board.rs`.
use super::*;
use crate::{
    Caller, execute, modules, run_next,
    support::{Fixture, call, server},
};
use aulora_api::{
    Command,
    access::Permissions,
    board::{
        ArchiveBoard, AttachFile, CreateBoard, CreateCard, DeleteBoard, DeleteCard, DetachFile,
    },
};
use sqlx::AssertSqlSafe;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

/// Everyone but `vera` edits boards and attaches files. `owner` also manages.
async fn workspace() -> Option<Fixture> {
    let server = server(modules()).await?;
    let (view, edit) = (
        Permissions::of(&[Permission::ViewKanban]).bits(),
        Permissions::of(&[Permission::EditKanban, Permission::AttachFiles]).bits(),
    );
    for name in ["owner", "mira", "theo", "vera"] {
        server.sign_in(name).await;
    }
    sqlx::raw_sql(AssertSqlSafe(format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1, settings = '{{\"addons\":[\"kanban\"]}}';
         INSERT INTO roles (id, name, position, permissions) VALUES
            ('everyone', 'everyone', 0, {view}), ('editors', 'editors', 1, {edit});
         INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1),
            ('mira', false, 2), ('theo', false, 3), ('vera', false, 4);
         INSERT INTO member_roles VALUES ('mira', 'editors'), ('theo', 'editors');"
    )))
    .execute(server.state.pool())
    .await
    .unwrap();
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), &command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn as_user(server: &Fixture, user: &str) -> Ctx {
    let (caller, _): (Caller, _) = server.sign_in(user).await;
    Ctx::begin(&server.state, Some(caller)).await.unwrap()
}

/// What the files feature does at the end of an upload.
async fn upload(server: &Fixture, user: &str, board: &Id, file: &str) -> Result<()> {
    let mut ctx = as_user(server, user).await;
    file_uploaded(&mut ctx, board, &id(file)).await?;
    ctx.commit().await
}

async fn readable(server: &Fixture, user: &str, board: &Id) -> Result<()> {
    let mut db = server.state.pool().acquire().await.unwrap();
    may_download(&mut db, &id(user), board, server.now()).await
}

/// Whether the board still counts this file as its own.
async fn held(server: &Fixture, file: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM board_files WHERE file_id = $1)")
        .bind(file)
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

async fn released(server: &Fixture) -> Vec<Id> {
    let mut db = server.state.pool().acquire().await.unwrap();
    released_files(&mut db, 100).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_belongs_to_its_board_until_no_card_shows_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut boards = Vec::new();
    for name in ["open", "private"] {
        let new = CreateBoard {
            name: name.into(),
            private: name == "private",
            members: vec![id("mira")],
        };
        boards.push(run(&server, "owner", new).await.unwrap());
    }
    let [open, private] = &boards[..] else {
        panic!()
    };
    let mut cards = Vec::new();
    for board in [private, private, open] {
        let new = CreateCard {
            board: board.clone(),
            column: "todo".into(),
            title: "x".into(),
            github_link: None,
        };
        cards.push(run(&server, "mira", new).await.unwrap());
    }

    // Uploading needs the board and the right for it, before and after.
    let mut db = server.state.pool().acquire().await.unwrap();
    for (user, board, refused) in [
        ("theo", private, Code::NotFound),
        ("vera", open, Code::Denied),
    ] {
        let now = server.now();
        let asked = may_upload(&mut db, &id(user), board, now).await;
        assert_eq!(code(asked), refused);
        assert_eq!(code(upload(&server, user, board, "x").await), refused);
    }
    may_upload(&mut db, &id("mira"), private, server.now())
        .await
        .unwrap();
    drop(db);
    for file in ["one", "two"] {
        upload(&server, "mira", private, file).await.unwrap();
    }
    upload(&server, "theo", open, "three").await.unwrap();

    // Downloads follow the board.
    readable(&server, "mira", private).await.unwrap();
    readable(&server, "owner", private).await.unwrap();
    assert_eq!(
        code(readable(&server, "theo", private).await),
        Code::NotFound
    );
    readable(&server, "vera", open).await.unwrap();

    let attach = |card: &Id, file: &str| AttachFile {
        card: card.clone(),
        file: id(file),
    };
    let detach = |card: &Id, file: &str| DetachFile {
        card: card.clone(),
        file: id(file),
    };
    // Not on a card of another board, and not someone else's upload.
    for (user, card, file) in [("mira", &cards[2], "one"), ("mira", &cards[2], "three")] {
        assert_eq!(
            code(run(&server, user, attach(card, file)).await),
            Code::NotFound
        );
    }
    for card in &cards[..2] {
        run(&server, "mira", attach(card, "one")).await.unwrap();
    }
    run(&server, "mira", attach(&cards[1], "two"))
        .await
        .unwrap();
    run(&server, "mira", detach(&cards[0], "one"))
        .await
        .unwrap();
    assert_eq!(
        code(run(&server, "mira", detach(&cards[0], "one")).await),
        Code::NotFound
    );
    // The other card still has it.
    assert!(released(&server).await.is_empty());
    let card = cards[1].clone();
    run(
        &server,
        "owner",
        DeleteCard {
            card,
            revision: None,
            changes: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(released(&server).await, [id("one"), id("two")]);
    assert!(!held(&server, "one").await);
    let mut db = server.state.pool().acquire().await.unwrap();
    forget_released(&mut db, &[id("one"), id("two")])
        .await
        .unwrap();
    drop(db);
    assert!(released(&server).await.is_empty());

    // Also a file that no card ever showed goes with its board.
    upload(&server, "mira", private, "four").await.unwrap();
    let shelve = ArchiveBoard {
        board: private.clone(),
        archived: true,
    };
    run(&server, "owner", shelve).await.unwrap();
    assert_eq!(
        code(upload(&server, "mira", private, "five").await),
        Code::Denied
    );
    // The sweep of the files feature takes what is released, and has its turn first.
    while run_next(&server.state).await.unwrap() {}
    let board = private.clone();
    run(
        &server,
        "owner",
        DeleteBoard {
            board,
            revision: None,
            cards: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        code(readable(&server, "mira", private).await),
        Code::NotFound
    );
    while run_next(&server.state).await.unwrap() {}
    assert_eq!(released(&server).await, [id("four")]);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_holds_twenty_files() {
    let Some(server) = workspace().await else {
        return;
    };
    let new = CreateBoard {
        name: "x".into(),
        private: false,
        members: vec![],
    };
    let board = run(&server, "owner", new).await.unwrap();
    let new = CreateCard {
        board: board.clone(),
        column: "todo".into(),
        title: "x".into(),
        github_link: None,
    };
    let card = run(&server, "mira", new).await.unwrap();
    for n in 0..=api::MAX_FILES {
        upload(&server, "mira", &board, &format!("f{n}"))
            .await
            .unwrap();
        let attach = AttachFile {
            card: card.clone(),
            file: id(&format!("f{n}")),
        };
        let done = run(&server, "mira", attach).await;
        if n < api::MAX_FILES {
            done.unwrap();
        } else {
            assert_eq!(code(done), Code::Conflict);
        }
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_leaves_its_cards_and_loses_its_place() {
    let Some(server) = workspace().await else {
        return;
    };
    let new = CreateBoard {
        name: "x".into(),
        private: true,
        members: vec![id("mira"), id("theo")],
    };
    let board = run(&server, "owner", new).await.unwrap();
    let new = CreateCard {
        board: board.clone(),
        column: "todo".into(),
        title: "Mine".into(),
        github_link: None,
    };
    let card = run(&server, "mira", new).await.unwrap();
    let start = api::StartTimer { card: card.clone() };
    run(&server, "mira", start).await.unwrap();
    server.advance(700);
    let mut ctx = as_user(&server, "mira").await;
    access::account_deleted(&mut ctx, &id("mira"))
        .await
        .unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();

    let mut db = server.state.pool().acquire().await.unwrap();
    let left = load_board(&mut db, &board).await.unwrap().unwrap();
    assert_eq!(left.members, [id("owner"), id("theo")]);
    // An open settings dialog can't put them back.
    assert_eq!(left.revision, 1);
    let card = cards::load(&mut db, &[card]).await.unwrap().pop().unwrap();
    let card = cards::summary(card, None);
    assert_eq!((card.creator, card.timer.tracked_ms), (id("mira"), 700));
    assert_eq!(card.timer.running, None);
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_upload_goes_only_while_no_card_shows_it() {
    let Some(server) = workspace().await else {
        return;
    };
    let new = CreateBoard {
        name: "x".into(),
        private: false,
        members: vec![],
    };
    let board = run(&server, "owner", new).await.unwrap();
    let new = CreateCard {
        board: board.clone(),
        column: "todo".into(),
        title: "x".into(),
        github_link: None,
    };
    let card = run(&server, "mira", new).await.unwrap();
    for file in ["used", "unused"] {
        upload(&server, "mira", &board, file).await.unwrap();
    }
    let attach = |file: &str| AttachFile {
        card: card.clone(),
        file: id(file),
    };
    run(&server, "mira", attach("used")).await.unwrap();
    let mut job = Ctx::begin(&server.state, None).await.unwrap();
    assert!(is_shown(job.db(), &id("used")).await.unwrap());
    assert!(!is_shown(job.db(), &id("elsewhere")).await.unwrap());
    assert!(!is_shown(job.db(), &id("unused")).await.unwrap());
    // Someone attaches it just now. They wait, and then it is gone.
    let late = run(&server, "mira", attach("unused"));
    let clean = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        upload_deleted(job.db(), &id("unused")).await.unwrap();
        job.commit().await.unwrap();
    };
    let (late, ()) = tokio::join!(late, clean);
    assert_eq!(code(late), Code::NotFound);
    assert!(!held(&server, "unused").await && held(&server, "used").await);
    // The files feature deleted the bytes itself, so they aren't offered again.
    assert!(released(&server).await.is_empty());
    server.close().await;
}
