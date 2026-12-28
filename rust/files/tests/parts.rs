//! Reading a revision one part after another.

mod common;

use aulora_files::{Error, ObjectStore};
use common::*;
use std::sync::atomic::Ordering::SeqCst;

const PART: usize = 1024 * 1024;

/// Two parts and a little of a third.
fn long() -> Vec<u8> {
    let text: String = (0..PART / 4).map(|n| format!("{n:07} ")).collect();
    pdf(&text)
}

#[tokio::test]
async fn a_revision_comes_in_parts_and_only_one_is_fetched_at_once() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let content = long();
    let made = env.files.create(&mira, new_file(&mira, F), &content).await;
    let revision = made.unwrap().revision;
    let mut stream = env.files.parts(&vera, F, revision).await.unwrap();
    assert_eq!(stream.len(), content.len());
    assert!(stream.start() == &content[..PART]);
    let (mut all, mut sizes) = (Vec::new(), Vec::new());
    while let Some(part) = stream.next().await.unwrap() {
        sizes.push(part.len());
        all.extend(part);
    }
    assert!(all == content);
    assert_eq!(sizes, [PART, PART, content.len() - 2 * PART]);
    assert!(stream.is_empty());
    let largest = env.store.largest_part.load(SeqCst);
    assert!(largest < PART + 200, "{largest} bytes at once");

    // Any range of it, also across two parts and behind the end.
    for (start, end) in [
        (0, 5),
        (PART - 3, PART + 3),
        (PART, PART + 1),
        (2 * PART + 1, usize::MAX),
        (7, 7),
    ] {
        let stream = env.files.parts(&vera, F, revision).await.unwrap();
        let mut stream = stream.range(start, end);
        let end = end.min(content.len());
        assert_eq!(stream.len(), end - start);
        let mut got = Vec::new();
        while let Some(part) = stream.next().await.unwrap() {
            got.extend(part);
        }
        assert!(got == content[start..end], "{start} to {end}");
    }
    assert!(bytes(&env.files, &vera, F, revision).await == content);
    env.drop_database().await;
}

#[tokio::test]
async fn parts_stop_with_access_and_at_a_change_in_the_store() {
    let env = Env::new().await;
    let (mira, vera) = (env.actor("mira").await, env.actor("vera").await);
    let made = env.files.create(&mira, new_file(&mira, F), &long()).await;
    let revision = made.unwrap().revision;
    // Before anything goes out.
    env.store.corrupt_get.store(true, SeqCst);
    let changed = env.files.parts(&vera, F, revision).await;
    assert_is!(changed, Err(Error::Altered));
    // On the way.
    let mut stream = env.files.parts(&vera, F, revision).await.unwrap();
    stream.next().await.unwrap().unwrap();
    env.store.corrupt_get.store(true, SeqCst);
    assert_is!(stream.next().await, Err(Error::Altered));
    let mut stream = env.files.parts(&vera, F, revision).await.unwrap();
    stream.next().await.unwrap().unwrap();
    aulora_files::revoke_grant(&env.pool, F, "vera")
        .await
        .unwrap();
    denied(stream.next().await);
    denied(env.files.parts(&vera, F, revision).await);
    // Gone from the store.
    let mut stream = env.files.parts(&mira, F, revision).await.unwrap();
    stream.next().await.unwrap().unwrap();
    for key in env.stored().await {
        env.store.delete(&key).await.unwrap();
    }
    assert_is!(stream.next().await, Err(Error::Missing));
    env.drop_database().await;
}
