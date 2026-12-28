# Incoming webhooks

An address with a secret, at which another program posts texts into one channel. The wire types are in
[`webhooks.rs`](../../../crates/api/src/webhooks.rs).

`POST /api/webhooks/<id>/<secret>` takes JSON with the text in `content`, or in `text` as Slack's
webhooks have it. Path, limits and answers are those of 1.x:

| Answer | When |
| --- | --- |
| 200 `{"id": …}` | Posted |
| 400 `invalid_json`, `invalid_payload`, `content_too_long` | No JSON, no text, or more than 4,000 characters |
| 404 `unknown_webhook` | Wrong ID, wrong secret, or deleted. All look the same |
| 409 `channel_unavailable` | The channel is archived or gone |
| 413 `payload_too_large` | More than 64 KiB |
| 429 `rate_limited` | More than 30 at once, then three each second, for each webhook |

A program that repeats a request after a lost answer posts twice, as in 1.x. Nothing in the request
says that it is the same one.

**The author** is an account named `webhook_<id>` that isn't a member and can't sign in. A text of a
webhook names nobody, also not with `@everyone`. After the webhook is deleted, `webhooks.names` still
labels its messages.

**Rights.** Everything needs `ManageWebhooks` in the webhook's channel, and moving needs it in both
channels. A webhook goes on when its creator leaves, because it belongs to the channel.

**The secret** is made by the client, like an invite code, so a command that is sent twice gives one
secret. It has 256 random bits. The server stores its SHA-256.

## Moving an old address

**An address of 1.x goes on working.** It has the ID of the row and the secret, and 1.x stored the SHA-256
of the secret in hexadecimal digits. The importer needs only

- `webhooks._id` as `id`, `userId` as `user_id`, and `tokenHash` from hexadecimal as `token_hash`
- `tokenLast4` as `token_hint`, and the rest as it is. A row with `deletedAt` has no hash
- an account for `userId`, if the import of messages hasn't made one, closed like that of a former member.

The operator has to route `/api/webhooks/` of the old public address to this server.
