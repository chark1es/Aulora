//! A background job's authority imports off a link and reads, and nothing else.
//! That it cannot save, create or resolve is in the types: see `Holder`.

mod common;

use aulora_files::{Command, Error, Holder, Import};
use common::*;

#[tokio::test]
async fn a_holder_reads_only_with_a_live_grant() {
    let env = Env::new().await;
    create(&env.files, &env.actor("mira").await, F).await;
    let head = env.files.head_for(&Holder::new("mira"), F).await.unwrap();
    assert!(
        env.files
            .bytes_for(&Holder::new("mira"), F, head.id)
            .await
            .is_ok()
    );
    let outsider = env.files.head_for(&Holder::new("outsider"), F).await;
    assert_is!(outsider, Err(Error::Denied));
}

#[tokio::test]
async fn a_session_cannot_publish_an_import() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let base = create(&env.files, &mira, F).await;
    let import = Command::Import(Import {
        file: F.into(),
        save: "sync:0".into(),
        link: "l".into(),
        drive_file: "d".into(),
        remote_revision: "r".into(),
        base,
    });
    let bytes = pdf("synthetic-remote");
    let staged = env.files.stage(&mira, &import, &bytes).await.unwrap();
    env.files.upload(&mira, &staged, &bytes).await.unwrap();
    let published = env.files.publish(&mira, &import, Some(&staged)).await;
    assert_is!(published, Err(Error::Expired));
}
