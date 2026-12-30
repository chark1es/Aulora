-- No bot invites guests into calls any more, or lets them in: CreateGuestLinks (45) and
-- ManageGuestAccess (46). A person who was put out could come back that way. The guests whom a bot
-- let in go within a minute.
--
-- Any UPDATE of `members` moves `file_policy` on, also one that finds nobody. Then an import would
-- take a new database for one that was used.
DO $$
BEGIN
    IF EXISTS (SELECT FROM members) THEN
        UPDATE members SET bot_grants = bot_grants & ~((1::bigint << 45) | (1::bigint << 46))
            WHERE bot_grants & ((1::bigint << 45) | (1::bigint << 46)) <> 0;
    END IF;
END
$$;
UPDATE guest_links SET revoked_at = (extract(epoch FROM now()) * 1000)::bigint
    WHERE revoked_at IS NULL AND created_by IN (SELECT user_id FROM bots);
UPDATE guests SET expires_at = 0
    WHERE status = 'admitted' AND admitted_by IN (SELECT user_id FROM bots);
