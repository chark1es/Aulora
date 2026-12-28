//! Fixture Sync 1: ordinary sync on My Drive and a shared drive.

mod common;

use common::*;

async fn ordinary(shared: bool) {
    let world = World::new(shared).await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-P"));
    let revision = world.save(&pdf("synthetic-U, edited here")).await;
    world.run().await;
    let status = world.status().await;
    assert_eq!(status.revision, revision);
    assert_eq!(
        status.state,
        aulora_drive_sync::LinkState::Active,
        "{status:?}"
    );
    assert_eq!(
        world.fake.head_bytes(&world.drive_file),
        pdf("synthetic-U, edited here")
    );
    assert_eq!(status.drive_revision, world.fake.head_of(&world.drive_file));
    world.check().await;

    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.sync().await;
    assert_eq!(world.head_bytes().await, pdf("synthetic-B"));
    world.sync().await;
    assert_eq!(
        world
            .count("SELECT count(*) FROM drive_imports WHERE link_id=$1")
            .await,
        3
    );
    assert_eq!(world.fake.aulora_writes(&world.drive_file).len(), 1);
    world.check().await;
}

#[tokio::test]
async fn ordinary_sync_on_my_drive() {
    ordinary(false).await;
}

#[tokio::test]
async fn ordinary_sync_on_a_shared_drive() {
    ordinary(true).await;
}
