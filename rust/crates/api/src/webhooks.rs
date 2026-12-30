//! Incoming webhooks: an address with a secret that posts texts into a channel.
use crate::{
    Command, Id, Query,
    access::{Cursor, Page},
    bots::Author,
};
use serde::{Deserialize, Serialize};

pub const MAX_PER_CHANNEL: usize = 10;
/// In UTF-16 units, as in 1.x.
pub const MAX_NAME: usize = 80;
/// The largest request that is read.
pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// What a client puts in front of 32 random bytes in base64url without padding.
pub const TOKEN_PREFIX: &str = "awh_";

/// The address to give to the other program. The same as in 1.x. Whoever knows
/// it can post, so treat it like a password.
pub fn address(origin: &str, webhook: &Id, token: &str) -> String {
    format!(
        "{}/api/webhooks/{webhook}/{token}",
        origin.trim_end_matches('/')
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Webhook {
    pub id: Id,
    /// The author of its messages.
    pub user: Id,
    pub channel: Id,
    pub name: String,
    /// The last characters of the secret.
    pub token_hint: Option<String>,
    pub created_by: Id,
    pub created_at: i64,
    /// Written at most once a minute.
    pub last_used_at: Option<i64>,
    /// Its address stopped, because whoever made it isn't a member any more or can't see the
    /// channel any more. Say so next to its name. It ends with [`SetWebhookToken`].
    #[serde(default)]
    pub lost: bool,
}

// All of these need `ManageWebhooks` in the webhook's channel.
requests! { Command:
    /// Make the token with [`TOKEN_PREFIX`], and show [`address`] once.
    CreateWebhook("webhooks.create") -> Id {
        channel: Id,
        name: String,
        token: String,
    }
    /// Moving needs the right in both channels. `before_name` and `before_channel` are what the
    /// person saw when they changed it. If somebody else has made something else of it since, it
    /// is a [`Conflict`](crate::Code::Conflict).
    UpdateWebhook("webhooks.update") -> () {
        webhook: Id,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        before_name: Option<String>,
        #[serde(default)]
        channel: Option<Id>,
        #[serde(default)]
        before_channel: Option<Id>,
    }
    /// The old address stops working.
    SetWebhookToken("webhooks.set_token") -> () {
        webhook: Id,
        token: String,
    }
    /// What it posted stays, under its name.
    DeleteWebhook("webhooks.delete") -> () {
        webhook: Id,
    }
}

requests! { Query:
    /// Those that the caller may manage, newest first.
    Webhooks("webhooks.list") -> Page<Webhook> {
        #[serde(default)]
        before: Option<Cursor>,
    }
    /// What up to [`MAX_LOOKUP`](crate::people::MAX_LOOKUP) webhooks are called, by the accounts
    /// that they post with. Any member may ask, to label messages. Only those of the channels
    /// that they see, also deleted ones.
    WebhookNames("webhooks.names") -> Vec<Author> {
        users: Vec<Id>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_looks_as_it_did_in_1x() {
        let id = Id::new("k57a").unwrap();
        assert_eq!(
            address("https://team.example/", &id, "awh_x"),
            "https://team.example/api/webhooks/k57a/awh_x"
        );
    }
}
