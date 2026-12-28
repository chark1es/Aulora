-- `unsure` means that GitHub's answer got lost, and that nobody could find out whether the
-- comment arrived. The person who wrote it looks and decides.
ALTER TABLE github_comments DROP CONSTRAINT github_comments_state_check;
ALTER TABLE github_comments ADD CONSTRAINT github_comments_state_check
    CHECK (state IN ('queued', 'sending', 'sent', 'failed', 'unsure'));
