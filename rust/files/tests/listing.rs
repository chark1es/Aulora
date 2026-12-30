//! What the S3 listing hands on, and what restore and sweep do with keys that
//! are not ours.

mod common;

use aulora_files::{ObjectStore, S3, StoreError};
use common::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[tokio::test]
async fn keys_are_listed_exactly_as_stored() {
    let env = Env::new().await;
    let keys = ["o/a b+c", "o/literal%2Fkey"];
    for key in keys {
        env.store.inner.put(key, vec![1]).await.unwrap();
    }
    assert_eq!(env.stored().await, keys);
    env.drop_database().await;
}

#[tokio::test]
async fn foreign_keys_are_reported_and_left_alone() {
    let env = Env::new().await;
    let foreign = [
        "o/0123456789ABCDEF0123456789ABCDEF",
        "o/nested/0123456789abcdef0123456789abcdef",
        "o/report.pdf",
    ];
    for key in foreign {
        env.store.inner.put(key, vec![1]).await.unwrap();
    }
    env.files.mark_restored().await.unwrap();
    let restored = env.files.verify_restore().await.unwrap();
    assert_eq!(
        (restored.surplus, restored.foreign),
        (0, foreign.map(String::from).to_vec())
    );
    env.clock.advance(100 * DAY);
    assert_eq!(env.files.collect().await.unwrap().claimed, 0);
    assert_eq!(env.files.sweep().await.unwrap().foreign, foreign);
    assert_eq!(env.stored().await, foreign);
    env.drop_database().await;
}

/// Answers every request with a truncated page and the same cursor.
async fn stuck_store() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let body = "<?xml version=\"1.0\"?>\
        <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
        <IsTruncated>true</IsTruncated><NextContinuationToken>again</NextContinuationToken>\
        </ListBucketResult>";
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let _ = socket.read(&mut [0; 4096]).await;
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });
    endpoint
}

#[tokio::test]
async fn a_repeated_cursor_ends_the_listing() {
    let store = S3::new(&stuck_store().await, "bucket", "us-east-1", "id", "secret").unwrap();
    let listed = within(store.list("o/")).await;
    assert_is!(listed, Err(StoreError::Failed(_)));
    assert_eq!(listed.unwrap_err().to_string(), "listing cursor repeated");
}

/// The reason is among the causes. The URL has a signature, so it isn't.
#[tokio::test]
async fn a_failed_request_says_why_without_its_url() {
    // Nobody listens there.
    let store = S3::new("http://127.0.0.1:1", "bucket", "us-east-1", "id", "secret").unwrap();
    let why = within(store.get("o/key", 1)).await.unwrap_err().to_string();
    assert!(why.contains("refused"), "{why}");
    for hidden in ["://", "X-Amz", "o/key"] {
        assert!(!why.contains(hidden), "{why}");
    }
}

#[tokio::test]
async fn keys_without_a_row_are_reported_and_left() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    create(&env.files, &mira, F).await;
    // As an upload landing after a restore had listed the bucket would.
    let stray = object_name(1);
    env.store.inner.put(&stray, vec![1]).await.unwrap();
    let swept = env.files.sweep().await.unwrap();
    assert_eq!(swept.unknown, std::slice::from_ref(&stray));
    assert_eq!((swept.deleted, swept.foreign.len()), (0, 0));
    env.clock.advance(100 * DAY);
    env.files.collect().await.unwrap();
    assert!(env.stored().await.contains(&stray));
    env.drop_database().await;
}
