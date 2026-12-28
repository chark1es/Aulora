//! Incoming webhooks: an address with a secret, at which another program posts
//! texts into a channel. The README beside this file says what stays from 1.x.
mod import;
mod ingest;
mod manage;

use crate::Module;
use aulora_api::webhooks as api;
use axum::{Router, routing::post};

pub fn module() -> Module {
    Module::new()
        .migration(
            1750,
            "webhooks",
            include_str!("../../migrations/1750_webhooks.sql"),
        )
        .command::<api::CreateWebhook>()
        .command::<api::UpdateWebhook>()
        .command::<api::SetWebhookToken>()
        .command::<api::DeleteWebhook>()
        .query::<api::Webhooks>()
        .query::<api::WebhookNames>()
        .import::<import::Webhooks>()
        .routes(Router::new().route("/api/webhooks/{id}/{token}", post(ingest::post)))
}
