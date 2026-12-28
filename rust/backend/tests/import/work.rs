//! Boards and notes, from the rows of 1.x to what the new server answers.
use crate::{
    content::workspace,
    export::{Export, FROZEN},
    world::{Server, World, real},
};
use aulora_api::{Id, Query, board::*, notes::*};
use aulora_backend::{import::Report, query};

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn moved(world: &World, export: &Export) -> Report {
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap()
}

async fn ask<Q: Query>(server: &Server, user: &str, question: Q) -> Q::Output {
    let caller = server.caller(user).await;
    let args = serde_json::to_value(question).unwrap();
    let output = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(output).unwrap()
}

#[track_caller]
fn has(report: &Report, kind: &str, table: &str, id: &str, part: &str) {
    let found: Vec<_> = report
        .of_kind(kind)
        .filter(|note| note.table == table)
        .collect();
    assert!(
        found
            .iter()
            .any(|note| note.id == id && note.message.contains(part)),
        "{kind} {table} {id}: {found:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn boards_and_notes_read_as_they_did_in_1x() {
    let Some(world) = World::new().await else {
        return;
    };
    let report = moved(&world, &workspace()).await;
    has(&report, "left", "kanbanBoards", "kb3", "deleted");
    has(&report, "left", "kanbanCards", "kc4", "gone");
    has(&report, "left", "kanbanComments", "kco3", "gone");
    has(&report, "left", "kanbanComments", "kco4", "gone");
    has(&report, "left", "noteRevisions", "nr5", "gone");
    has(&report, "unresolved", "kanbanBoards", "kb2", "deleted");
    has(&report, "unresolved", "kanbanCards", "kc1", "gone-file");
    has(&report, "unresolved", "noteFolders", "nf3", "gone-folder");
    has(&report, "unresolved", "notePages", "np1", "gone-tag");
    has(&report, "unresolved", "notePages", "np2", "gone-folder");
    has(&report, "noted", "kanbanCards", "kc2", "timer");
    for expected in [
        "boards WHERE id = 'kb2' AND private AND creator = 'former-boss' AND updated_at = 11",
        "board_members WHERE board_id = 'kb2' AND user_id = 'mira'",
        "users WHERE id = 'former-boss' AND disabled_at IS NOT NULL",
        // Whoever may still use boards keeps a running timer. Nobody else does,
        // and no time is lost.
        "cards WHERE id = 'kc1' AND timer_user = 'sam' AND tracked_ms = 100",
        "cards WHERE id = 'kc2' AND timer_user IS NULL AND tracked_ms = 7001",
        "note_folders WHERE id = 'nf2' AND parent_id = 'nf1'",
        "note_folders WHERE id = 'nf3' AND parent_id IS NULL",
        "note_revisions WHERE id = 'nr1' AND number = 0",
        "note_revisions WHERE id = 'nr3' AND number = 2",
    ] {
        assert_eq!(world.count(expected).await, 1, "{expected}");
    }
    assert_eq!(world.count("board_members").await, 2);
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");

    let server = world.serve().await.unwrap();
    world
        .sql("UPDATE workspace SET settings = jsonb_set(settings, '{addons}', '[\"kanban\",\"notes\"]')")
        .await;
    let card = ask(&server, "theo", GetCard { card: id("kc1") }).await;
    assert!(!card.summary.damaged);
    assert_eq!(
        (card.summary.title.as_str(), card.notes.as_str()),
        ("Card kc1", "Private plans")
    );
    assert_eq!(card.files, [id("f2"), id("f3")]);
    assert_eq!(card.summary.assignees, [id("sam"), id("former-boss")]);
    assert_eq!(card.github_links, ["https://github.com/acme/app/issues/1"]);
    assert_eq!(
        (card.summary.revision, card.summary.estimate_minutes),
        (4, Some(90.5))
    );
    let since = card.summary.timer.running.unwrap().since;
    assert_eq!(since, FROZEN - 5_000);
    let comments = Comments {
        card: id("kc1"),
        before: None,
    };
    let comments = ask(&server, "theo", comments).await.comments;
    let authors: Vec<&str> = comments.iter().map(|c| c.author.as_str()).collect();
    assert_eq!(authors, ["former-boss", "mira"]);
    assert_eq!(comments[0].body.as_deref(), Some("Looks good"));

    let note = ask(&server, "theo", GetNote { note: id("np1") }).await;
    assert_eq!(note.body, "# First line\nSecond");
    assert_eq!(
        (note.summary.preview.as_str(), note.summary.title.as_str()),
        ("First line", "Launch")
    );
    assert_eq!(
        (note.summary.folder, note.summary.tags),
        (Some(id("nf2")), vec![id("nt1")])
    );
    let history = ask(&server, "theo", NoteHistory { note: id("np1") }).await;
    let numbers: Vec<_> = history
        .iter()
        .map(|entry| (entry.number, entry.action))
        .collect();
    assert_eq!(
        numbers,
        [
            (2, RevisionAction::Updated),
            (1, RevisionAction::Renamed),
            (0, RevisionAction::Created)
        ]
    );
    let latest = GetRevision {
        note: id("np1"),
        number: 2,
    };
    let latest = ask(&server, "theo", latest).await;
    assert_eq!(latest.before.unwrap().body, "before");
    assert_eq!(latest.after.unwrap().body, "after");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_notices_what_changed_on_boards_and_in_notes() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    for (change, undo, kind) in [
        (
            "DELETE FROM board_members WHERE user_id = 'mira'",
            "INSERT INTO board_members VALUES ('kb2', 'mira')",
            "difference",
        ),
        (
            "UPDATE cards SET tracked_ms = 1 WHERE id = 'kc2'",
            "UPDATE cards SET tracked_ms = 7001 WHERE id = 'kc2'",
            "difference",
        ),
        (
            "UPDATE cards SET board_id = 'kb2' WHERE id = 'kc3'",
            "UPDATE cards SET board_id = 'kb1' WHERE id = 'kc3'",
            "difference",
        ),
        (
            "UPDATE card_comments SET body = 'x' || body WHERE id = 'kco1'",
            "UPDATE card_comments SET body = substr(body, 2) WHERE id = 'kco1'",
            "difference",
        ),
        (
            "UPDATE note_revisions SET number = 1000 WHERE id = 'nr2'",
            "UPDATE note_revisions SET number = 1 WHERE id = 'nr2'",
            "difference",
        ),
        (
            "UPDATE notes SET folder_id = 'nf1' WHERE id = 'np1'",
            "UPDATE notes SET folder_id = 'nf2' WHERE id = 'np1'",
            "difference",
        ),
        // Someone with a right to boards sees one that was closed to them.
        (
            "UPDATE roles SET permissions = permissions | (1 << 30) WHERE id = 'r1';
             UPDATE boards SET private = true WHERE id = 'kb1'",
            "UPDATE roles SET permissions = permissions & ~(1 << 30) WHERE id = 'r1';
             UPDATE boards SET private = false WHERE id = 'kb1'",
            "changed",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        assert!(!report.verified, "{change}");
        assert!(report.of_kind(kind).count() > 0, "{change}\n{report}");
        if kind == "changed" {
            let board = report
                .of_kind(kind)
                .find(|note| note.message.contains("doesn't see the board kb1"));
            assert_eq!(board.unwrap().id, "mira");
        }
        world.sql(undo).await;
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}
