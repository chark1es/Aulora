-- Who made the secret of a webhook, and so knows its address. It stops if they aren't a member
-- any more or can't see the channel any more.
ALTER TABLE webhooks ADD COLUMN token_by text;
-- Whether they see the channel. Somebody else can have moved the webhook to one that they don't.
-- Null until the server has looked once.
ALTER TABLE webhooks ADD COLUMN token_sees boolean;
-- When it stopped. Somebody has to make a new address.
ALTER TABLE webhooks ADD COLUMN token_lost_at bigint;
UPDATE webhooks w SET token_by = coalesce((SELECT actor FROM audit_log
    WHERE action = 'webhook.token.rotate' AND target = w.id ORDER BY at DESC, id DESC LIMIT 1),
    w.created_by)
    WHERE token_hash IS NOT NULL;
CREATE INDEX webhooks_token_by ON webhooks (token_by) WHERE token_hash IS NOT NULL;
