//! Webhooks of the operator's GitHub App. They only say where to look again.
//! Nothing from them is stored or shown, so a copied, repeated or late one can
//! do no more than make the server ask GitHub.
use super::queue::{ask, repository_key};
use crate::{
    Address, Ctx, Error, Result, State, access,
    connections::{Check, configured},
    http::taken,
    stored_id,
};
use aulora_api::{access::Addon, connections::Service};
use axum::{
    body::Body,
    extract::State as Shared,
    http::{HeaderMap, StatusCode},
};
use ring::hmac;
use serde_json::Value;

/// GitHub sends up to 25 MB. The events that matter here are far smaller, and
/// polling finds what a larger one would have said.
const MAX_BODY: usize = 5 * 1024 * 1024;
/// Hints that come together cost one read.
const SOON_MS: i64 = 2000;

/// `sha256=` and the HMAC of the body in hexadecimal.
fn signed(secret: &str, body: &[u8], signature: &str) -> bool {
    let Some(hex) = signature.strip_prefix("sha256=") else {
        return false;
    };
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let tag: Vec<u8> = (0..32)
        .filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
        .collect();
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    // Takes the same time wherever the first difference is.
    hmac::verify(&key, body, &tag).is_ok()
}

/// GitHub's IDs of the people whom an event is about.
fn people(event: &Value) -> Vec<String> {
    let one = [
        "/sender",
        "/assignee",
        "/requested_reviewer",
        "/issue/user",
        "/pull_request/user",
    ];
    let many = [
        "/issue/assignees",
        "/pull_request/assignees",
        "/pull_request/requested_reviewers",
    ];
    let one = one.iter().filter_map(|place| event.pointer(place));
    let many = many
        .iter()
        .filter_map(|place| event.pointer(place)?.as_array())
        .flatten();
    let mut ids: Vec<String> = one
        .chain(many)
        .filter_map(|person| Some(person["id"].as_u64()?.to_string()))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub(super) async fn receive(
    Shared(state): Shared<State>,
    address: Address,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode> {
    let app = configured(&state, Service::Github).await?;
    let secret = app.and_then(|app| app.webhook_secret);
    let secret = secret.ok_or_else(Error::not_found)?;
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    // Whoever has no signature at all isn't read.
    let signature = header("x-hub-signature-256").ok_or_else(Error::denied)?;
    let sent = taken(&state, &address, body, MAX_BODY).await?;
    if !signed(&secret, &sent.bytes, signature) {
        return Err(Error::denied());
    }
    let delivery = header("x-github-delivery")
        .filter(|id| (1..=64).contains(&id.len()))
        .ok_or_else(|| Error::invalid("The delivery has no ID."))?;
    let event = header("x-github-event").unwrap_or_default();
    let matters = matches!(
        event,
        "issues"
            | "pull_request"
            | "pull_request_review"
            | "installation"
            | "installation_repositories"
            | "github_app_authorization"
    );
    if !matters {
        return Ok(StatusCode::NO_CONTENT);
    }
    let payload: Value = serde_json::from_slice(&sent.bytes)
        .map_err(|_| Error::invalid("The delivery isn't JSON."))?;
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    // GitHub needn't know. Every queue is read again once the addon is on.
    if !access::addon_on(ctx.db(), Addon::Github).await? {
        return Ok(StatusCode::NO_CONTENT);
    }
    let new = sqlx::query("INSERT INTO github_deliveries VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(delivery)
        .bind(now)
        .execute(ctx.db())
        .await?;
    if new.rows_affected() == 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let repository = payload["repository"]["full_name"]
        .as_str()
        .map(|name| repository_key(&state, name))
        .transpose()?;
    let connections: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM connections WHERE service = 'github' AND tokens IS NOT NULL
            AND (account_id = ANY($1)
                OR id IN (SELECT connection_id FROM github_queue WHERE repository = $2))
         LIMIT 1000",
    )
    .bind(people(&payload))
    .bind(repository)
    .fetch_all(ctx.db())
    .await?;
    for id in connections {
        let connection = stored_id(id)?;
        if event == "github_app_authorization" {
            // It may be late, and the person connected again. GitHub knows.
            let job = Check {
                connection: connection.clone(),
            };
            ctx.enqueue(&job, Some(connection.as_str()), now).await?;
        } else {
            ask(&mut ctx, &connection, now + SOON_MS).await?;
        }
    }
    ctx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The example from GitHub's documentation.
    #[test]
    fn the_published_signature_is_accepted() {
        let secret = "It's a Secret to Everybody";
        let hex = "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        let good = format!("sha256={hex}");
        assert!(signed(secret, b"Hello, World!", &good));
        assert!(!signed(secret, b"Hello, World?", &good));
        assert!(!signed("another", b"Hello, World!", &good));
        for bad in ["", hex, "sha256=", "sha1=757107ea", &good[..70]] {
            assert!(!signed(secret, b"Hello, World!", bad), "{bad}");
        }
        let odd = format!("sha256={}é", &hex[..62]);
        assert!(!signed(secret, b"Hello, World!", &odd));
    }

    #[test]
    fn everyone_concerned_is_found_once() {
        let event = json!({
            "sender": {"id": 1}, "requested_reviewer": {"id": 2},
            "pull_request": {"user": {"id": 1}, "requested_reviewers": [{"id": 2}, {"id": 3}]},
        });
        assert_eq!(people(&event), ["1", "2", "3"]);
        assert!(people(&json!({"sender": "x"})).is_empty());
    }
}
