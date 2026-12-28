//! A file whose sides differ, and its copy.

use super::{World, pdf};
use aulora_drive_sync::Grantee;

pub fn user(name: &str) -> Grantee {
    Grantee::User(format!("{name}@example.test"))
}

/// Both sides changed on a file that `share` has set up. The copy is made.
pub async fn copied(shared: bool, share: impl FnOnce(&World)) -> (World, String) {
    let world = World::new(shared).await;
    share(&world);
    world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
    world.save(&pdf("synthetic-A")).await;
    world.sync().await;
    let copy = world.fake.copy().expect("a copy");
    (world, copy)
}

pub async fn delivered(world: &World) -> bool {
    world.status().await.copy.unwrap().delivered
}

/// A save after a change of access: it reaches the copy, or it is held back.
pub async fn reaches_copy(world: &World, copy: &str, text: &str) -> bool {
    world.save(&pdf(text)).await;
    world.sync().await;
    world.fake.head_bytes(copy) == pdf(text)
}
