//! Replays what the real 1.x clients sent in CI. See `client/run.sh`.
mod support;

use aulora_legacy::{Limits, router};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::{fs, path::Path, sync::Arc, time::Duration};
use support::config;
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
    time::timeout,
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

/// The recordings replace timestamps, which differ on every run.
fn sanitize(mut message: Value) -> Value {
    for version in ["startVersion", "endVersion"] {
        if let Some(version) = message.get_mut(version) {
            version["ts"] = "AAAAAAAAAAA=".into();
        }
    }
    message
}

#[tokio::test]
async fn recorded_clients_get_the_same_answers() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let read = |file: &str| -> Value {
        let path = fixtures.join(file);
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        serde_json::from_str(&text).unwrap()
    };
    let manifest = read("manifest.json");
    let builds = manifest.as_array().unwrap();
    assert!(builds.len() >= 2);
    for build in builds {
        let version = build["version"].as_str().unwrap();
        let convex = build["convex"].as_str().unwrap();
        let recording = read(&format!("{version}.json"));
        let (sender, receiver) = watch::channel(config("Harbor"));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = router(&receiver, Arc::new(Semaphore::new(16)), Limits::default());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let calls = recording["http"].as_array().unwrap();
        assert!(!calls.is_empty());
        for call in calls {
            let response = reqwest::Client::new()
                .post(format!(
                    "http://{address}{}",
                    call["path"].as_str().unwrap()
                ))
                .header("content-type", "application/json")
                .body(call["request"].to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), call["status"], "{version}");
            let body: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
            assert_eq!(body, call["response"], "{version}");
        }

        let sockets = recording["sockets"].as_array().unwrap();
        assert!(sockets.len() >= 3, "{version} did not reconnect");
        for events in sockets {
            let url = format!("ws://{address}/api/{convex}/sync");
            let (mut socket, _) = connect_async(url).await.unwrap();
            for event in events.as_array().unwrap() {
                if let Some(name) = event["config"].as_str() {
                    sender.send_replace(config(name));
                } else if let Some(message) = event.get("client") {
                    let message = Message::text(message.to_string());
                    socket.send(message).await.unwrap();
                } else {
                    let answer = loop {
                        let next = timeout(Duration::from_secs(10), socket.next());
                        match next.await.expect("no answer").unwrap().unwrap() {
                            Message::Text(text) => {
                                break serde_json::from_str::<Value>(&text).unwrap();
                            }
                            Message::Ping(_) => {}
                            other => panic!("{version}: {other:?}"),
                        }
                    };
                    assert_eq!(sanitize(answer), event["server"], "{version}");
                }
            }
        }
    }
}
