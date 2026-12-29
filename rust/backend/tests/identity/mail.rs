//! The conversation with a real socket. The relay here is a small fake.
use crate::world::{MINUTE, OWNER, TOKEN, World};
use aulora_api::identity::path;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

#[derive(Clone, Copy, PartialEq)]
enum Relay {
    Accepts,
    Refuses,
    /// Offers encryption to nobody.
    Plain,
}

/// Returns its port and every line that it was sent.
async fn relay(kind: Relay) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let lines = heard.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read).lines();
            write.write_all(b"220 relay.example\r\n").await.unwrap();
            let mut in_data = false;
            while let Ok(Some(line)) = read.next_line().await {
                lines.lock().unwrap().push(line.clone());
                let reply = if in_data {
                    if line != "." {
                        continue;
                    }
                    in_data = false;
                    "250 queued"
                } else if line.starts_with("EHLO") {
                    "250 relay.example"
                } else if line.starts_with("RCPT") && kind == Relay::Refuses {
                    "550 owner@example.com is unknown here"
                } else if line == "DATA" {
                    in_data = true;
                    "354 go on"
                } else {
                    "250 ok"
                };
                let reply = format!("{reply}\r\n");
                if write.write_all(reply.as_bytes()).await.is_err() {
                    break;
                }
            }
        }
    });
    (port, heard)
}

async fn world(port: u16, tls: &str) -> Option<(World, String)> {
    let port = port.to_string();
    let world = World::unclaimed(&[
        ("RESEND_API_KEY", ""),
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", &port),
        ("SMTP_TLS", tls),
    ])
    .await?;
    let owner = world.claim(TOKEN).await.ok().token();
    Some((world, owner))
}

#[tokio::test(flavor = "multi_thread")]
async fn setup_completes_once_a_relay_took_the_test_mail() {
    let (port, heard) = relay(Relay::Accepts).await;
    let Some((world, owner)) = world(port, "none").await else {
        return;
    };
    world.test_mail(&owner).await.ok();
    assert_eq!(world.get(path::SETUP).await.body["complete"], true);
    let heard = heard.lock().unwrap().clone();
    let has = |line: &str| heard.iter().any(|heard| heard == line);
    assert!(has("EHLO team.example"), "{heard:?}");
    assert!(
        heard
            .iter()
            .any(|line| line.starts_with("MAIL FROM:<aulora@team.example>"))
    );
    assert!(
        heard
            .iter()
            .any(|line| line.starts_with("RCPT TO:<owner@example.com>"))
    );
    assert!(has("From: \"Aulora\" <aulora@team.example>"));
    assert!(has("To: <owner@example.com>"));
    let start = STANDARD.encode("This is a test from your Aulora server.");
    let start = &start[..48];
    assert!(heard.iter().any(|line| line.starts_with(start)));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_delivery_completes_nothing_and_quotes_nobody() {
    let (port, _) = relay(Relay::Refuses).await;
    let Some((refused, owner)) = world(port, "none").await else {
        return;
    };
    let answer = refused.test_mail(&owner).await;
    answer.refused("conflict");
    assert!(!answer.body.to_string().contains(OWNER));
    assert_eq!(refused.get(path::SETUP).await.body["complete"], false);
    refused.server.close().await;

    // A relay that offers no encryption gets nothing when it is required.
    let (port, heard) = relay(Relay::Plain).await;
    let (plain, owner) = world(port, "starttls").await.unwrap();
    let answer = plain.test_mail(&owner).await;
    answer.refused("conflict");
    assert!(answer.text("message").contains("encrypted"));
    let heard = heard.lock().unwrap().clone();
    assert!(
        !heard.iter().any(|line| line.starts_with("MAIL")),
        "{heard:?}"
    );
    plain.server.close().await;

    let (gone, owner) = world(1, "none").await.unwrap();
    let answer = gone.test_mail(&owner).await;
    assert!(answer.text("message").contains("reached"));
    gone.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_letter_is_sealed_and_survives_an_outage() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    *world.net.mail_down.lock().unwrap() = true;
    let proof = world.register("mira@example.com").await.ok().text("proof");
    let payload: String =
        sqlx::query_scalar("SELECT payload::text FROM jobs WHERE kind = 'mail.send'")
            .fetch_one(world.server.state.pool())
            .await
            .unwrap();
    assert!(payload.contains("aulora-sse-v1.") && !payload.contains("mira@"));
    world.drain().await;
    assert!(world.take_letters().is_empty());
    *world.net.mail_down.lock().unwrap() = false;
    world.server.advance(60_000);
    let code = world.letter("mira@example.com").await.code().unwrap();
    world.verify(&proof, &code).await.ok();
    // Nothing goes out without a relay, and people are told so.
    let none = World::unclaimed(&[("RESEND_API_KEY", "")]).await.unwrap();
    let owner = none.claim(TOKEN).await.ok().token();
    none.test_mail(&owner).await.refused("conflict");
    none.post(path::RESET, json!({"email": OWNER}))
        .await
        .refused("conflict");
    none.server.close().await;
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_outage_loses_no_letter_and_sends_no_code_that_has_ended() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    *world.net.mail_down.lock().unwrap() = true;
    world.register("late@example.com").await.ok();
    // The owner has an account already, and is told so. That stays true.
    world.register(OWNER).await.ok();
    for _ in 0..40 {
        world.server.advance(60_000);
        world.drain().await;
    }
    assert!(world.take_letters().is_empty());
    *world.net.mail_down.lock().unwrap() = false;
    world.server.advance(2 * 60 * 60_000);
    world.drain().await;
    let letters = world.take_letters();
    let to: Vec<&str> = letters.iter().map(|letter| letter.to.as_str()).collect();
    assert_eq!(to, [OWNER]);
    let left = "jobs WHERE kind = 'mail.send'";
    assert_eq!(world.count(left).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_that_was_replaced_never_arrives() {
    const MIRA: &str = "mira@example.com";
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    *world.net.mail_down.lock().unwrap() = true;
    let proof = world.register(MIRA).await.ok().text("proof");
    world.drain().await;
    world.server.advance(5 * MINUTE);
    *world.net.mail_down.lock().unwrap() = false;
    world.post(path::RESEND, json!({"proof": proof})).await.ok();
    // Both letters are due, and only one of them still counts.
    let letter = world.letter(MIRA).await;
    assert!(
        letter.text.contains("The code works for 25 more minutes."),
        "{letter:?}"
    );
    let left = "jobs WHERE kind = 'mail.send'";
    assert_eq!(world.count(left).await, 0);
    let code = letter.code().unwrap();
    world.verify(&proof, &code).await.ok();

    // Nor does a link for a new password that opens nothing any more.
    *world.net.mail_down.lock().unwrap() = true;
    world.post(path::RESET, json!({"email": MIRA})).await.ok();
    world.drain().await;
    assert_eq!(world.count(left).await, 1);
    world.sql("DELETE FROM password_resets").await.unwrap();
    *world.net.mail_down.lock().unwrap() = false;
    world.server.advance(MINUTE);
    world.drain().await;
    assert!(world.take_letters().is_empty());
    assert_eq!(world.count(left).await, 0);
    world.server.close().await;
}
