//! What a restore calls before any server runs.
use super::*;
use crate::support::server_with;

async fn key_of(world: &World, revision: i64) -> String {
    sqlx::query_scalar("SELECT object_key FROM file_object_refs WHERE revision_id = $1")
        .bind(revision)
        .fetch_one(world.server.state.pool())
        .await
        .unwrap()
}

/// What an installer has: the database, the keys and the settings.
async fn verify(state: &State, accepted: &[String]) -> Checked {
    let checked = verify_restore(state.pool(), state.keys(), state.settings(), accepted);
    checked.await.unwrap()
}

/// The content of one version doesn't come back with a restore, and that is accepted.
pub(super) async fn lose(world: &World, revision: i64) {
    let key = key_of(world, revision).await;
    world.bucket.lose(&key);
    let state = &world.server.state;
    mark_restored(state.pool()).await.unwrap();
    let Checked::Open(restored) = verify(state, &[key]).await else {
        panic!("still closed");
    };
    assert_eq!(restored.lost, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_backup_closes_no_file_for_good() {
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let head = world.save_as("mira", 1, "a", made.head, &pdf("two")).await;
    let head = head.unwrap().head;
    let other = world.make("mira", 2, open_channel(), vec![]).await;
    let (lost, altered) = (key_of(&world, head).await, key_of(&world, other.head).await);
    world.bucket.lose(&lost);
    // Longer than what was stored, which isn't a store that fails to answer.
    world.bucket.change(&altered, vec![b'x'; 100_000]);
    let state = &world.server.state;
    mark_restored(state.pool()).await.unwrap();
    let closed = world.save_as("mira", 1, "b", head, &pdf("three")).await;
    assert_eq!(closed.unwrap_err().code, Code::Unavailable);

    // Every loss is named, and one that nobody accepted keeps files closed.
    for accepted in [vec![], vec![lost.clone()]] {
        let Checked::Lost(mut found) = verify(state, &accepted).await else {
            panic!("it opened");
        };
        found.sort_by_key(|loss| loss.altered);
        let found: Vec<_> = found.iter().map(|l| (l.key.as_str(), l.current)).collect();
        assert_eq!(found, [(lost.as_str(), true), (altered.as_str(), true)]);
    }
    let closed = world.save_as("mira", 1, "b", head, &pdf("three")).await;
    assert_eq!(closed.unwrap_err().code, Code::Unavailable);
    assert!(matches!(
        verify(state, &[lost, altered]).await,
        Checked::Open(_)
    ));

    // It is shown as lost, and not as an empty file.
    let opened = world.open("mira", 1).await.unwrap();
    assert!(opened.file.lost);
    assert_eq!((opened.url, opened.way), (None, Way::Unsupported));
    assert!(opened.reason.unwrap().contains("lost"));
    let history = History {
        file: file(1),
        after: 0,
    };
    let history = world.question("mira", history).await.unwrap();
    let seen: Vec<_> = history.iter().map(|v| (v.kept, v.lost)).collect();
    assert_eq!(seen, [(true, false), (false, true)]);
    let backups = "SELECT count(*) FROM stored_objects_files";
    assert_eq!(world.count(backups).await, 1, "no backup misses them");
    // An older version comes back over it, and a new one can be saved.
    let restore = Restore {
        file: file(1),
        once: once(&world, "back"),
        base: head,
        revision: made.head,
    };
    world.act("mira", &restore).await.unwrap();
    assert_eq!(world.read("theo", 1).await, pdf("one"));
    world
        .save_as("mira", 2, "again", other.head, &pdf("new"))
        .await
        .unwrap();
    assert!(!world.open("mira", 2).await.unwrap().file.lost);
    world.server.close().await;
}

/// The database is the backup's, and the bucket has what came after it.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_restored_database_does_not_know_counts_as_deleted() {
    use crate::{administration, attachments};
    let Some(world) = world().await else { return };
    let made = world.make("mira", 1, open_channel(), vec![]).await;
    let state = &world.server.state;
    let stored = async || {
        let mut db = state.pool().acquire().await.unwrap();
        let stored = attachments::room::stored(&mut db).await.unwrap();
        (stored.used, stored.deleted)
    };
    let (used, before) = stored().await;
    let (version, upload) = (format!("o/{:032x}", 7), format!("a/{:052x}", 7));
    for key in [version.as_str(), upload.as_str(), "someone/else"] {
        world.bucket.change(key, vec![0; 2000]);
    }
    mark_restored(state.pool()).await.unwrap();
    let Checked::Open(restored) = verify(state, &[]).await else {
        panic!("still closed");
    };
    assert_eq!(restored.surplus, 1);
    let mut bucket = Vec::new();
    for key in world.bucket.keys() {
        let bytes = world.bucket.object(&key).unwrap().len() as i64;
        bucket.push((key, bytes));
    }
    let now = state.now();
    for new in [1, 0] {
        let adopted = attachments::adopt(state.pool(), &bucket, now).await;
        assert_eq!(adopted.unwrap(), new, "only what no row knows, and once");
        measure(state.pool(), &bucket).await.unwrap();
        // What people have is counted as before.
        assert_eq!(stored().await, (used, before + 4000));
    }
    administration::recount(state.pool(), now).await.unwrap();
    let counted = "SELECT bytes FROM instance_counts WHERE name = 'deleted'";
    assert_eq!(world.count(counted).await, before + 4000);

    // Nothing goes while somebody may go back, so nobody is promised room soon.
    world
        .sql(
            "UPDATE storage_limits SET quota_bytes = 2048, max_upload_bytes = 1024;
             UPDATE installation SET held_since = 1, held_reason = 'a test'",
        )
        .await;
    let new = pdf("new");
    let start = async || {
        world
            .start("mira", Place::Own, "application/pdf", &new)
            .await
    };
    let why = start().await.unwrap_err().into_failure().message;
    assert!(why.contains("finishes a restore"), "{why}");
    world
        .sql("UPDATE installation SET held_since = NULL, held_reason = NULL")
        .await;
    let why = start().await.unwrap_err().into_failure().message;
    assert!(why.contains("becomes free"), "{why}");

    // Then the cleanup takes both, and only them.
    world
        .sql("UPDATE attachment_objects SET changed_at = 0 WHERE state = 'doomed'")
        .await;
    // In this order, because a sweep here removes the other jobs.
    world.job("files.keep").await;
    world.sweep().await;
    let left = world.bucket.keys();
    assert!(!left.contains(&version), "{left:?}");
    assert!(!left.contains(&upload), "{left:?}");
    assert!(left.iter().any(|key| key == "someone/else"));
    assert!(left.contains(&key_of(&world, made.revision).await));
    start().await.unwrap();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_without_files_or_storage_opens_at_once() {
    let Some(server) = server_with(crate::modules(), |_| {}).await else {
        return;
    };
    let state = &server.state;
    mark_restored(state.pool()).await.unwrap();
    let open = "SELECT writes_open FROM file_gate";
    let gate: bool = sqlx::query_scalar(open)
        .fetch_one(state.pool())
        .await
        .unwrap();
    assert!(!gate);
    assert!(matches!(verify(state, &[]).await, Checked::Open(_)));
    let gate: bool = sqlx::query_scalar(open)
        .fetch_one(state.pool())
        .await
        .unwrap();
    assert!(gate);
    // It was marked once, so a second look at what is live now is refused.
    let live = verify_restore(state.pool(), state.keys(), state.settings(), &[]).await;
    assert!(live.is_err());
    server.close().await;
}
