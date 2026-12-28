-- Boards and their cards. Every text is sealed under the scope and the ID that
-- 1.x used, so its rows move over as they are. People are named without foreign
-- keys, because what they made outlives their accounts.
--
-- A command that changes a board or its cards first locks the row in boards. So
-- limits, positions and references inside one board need no locks of their own.
CREATE TABLE boards (
    id text PRIMARY KEY,
    -- Sealed JSON: name, description, columns and labels.
    content text NOT NULL,
    private boolean NOT NULL,
    creator text NOT NULL,
    archived boolean NOT NULL DEFAULT false,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    revision bigint NOT NULL DEFAULT 0,
    -- Gone for everyone. A job removes what is left.
    deleted_at bigint
);

-- Decides who sees a private board. An open one keeps its list.
CREATE TABLE board_members (
    board_id text NOT NULL REFERENCES boards ON DELETE CASCADE,
    user_id text NOT NULL,
    PRIMARY KEY (board_id, user_id)
);
CREATE INDEX board_members_user ON board_members (user_id);

CREATE TABLE cards (
    id text PRIMARY KEY,
    board_id text NOT NULL REFERENCES boards,
    -- Sealed JSON: title, notes, checklist, githubLinks and links.
    content text NOT NULL,
    column_id text NOT NULL,
    -- From top to bottom among the cards of a column that aren't archived.
    position integer NOT NULL,
    label_ids text[] NOT NULL DEFAULT '{}',
    assignees text[] NOT NULL DEFAULT '{}',
    priority text NOT NULL DEFAULT 'none'
        CHECK (priority IN ('none', 'low', 'medium', 'high', 'urgent')),
    start_at bigint,
    due_at bigint,
    estimate_minutes double precision,
    creator text NOT NULL,
    archived boolean NOT NULL DEFAULT false,
    tracked_ms bigint NOT NULL DEFAULT 0,
    timer_user text,
    timer_since bigint,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    revision bigint NOT NULL DEFAULT 0,
    CHECK ((timer_user IS NULL) = (timer_since IS NULL)),
    CHECK (timer_user IS NULL OR NOT archived)
);
CREATE INDEX cards_board ON cards (board_id, column_id, position, id);
CREATE INDEX cards_updated ON cards (updated_at, id);
-- A person's one running timer.
CREATE UNIQUE INDEX cards_timer ON cards (timer_user) WHERE timer_user IS NOT NULL;

-- No foreign keys to cards here: a card can have any number of these, and a job
-- removes them in batches after the card is gone.
CREATE TABLE card_comments (
    id text PRIMARY KEY,
    card_id text NOT NULL,
    author text NOT NULL,
    body text NOT NULL,
    at bigint NOT NULL,
    updated_at bigint NOT NULL
);
CREATE INDEX card_comments_card ON card_comments (card_id, at, id);

CREATE TABLE card_activity (
    id text PRIMARY KEY,
    card_id text NOT NULL,
    actor text NOT NULL,
    body text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX card_activity_card ON card_activity (card_id, at, id);

-- Files that were uploaded for a board, whether or not a card shows them. The
-- files feature owns their bytes and names.
CREATE TABLE board_files (
    file_id text PRIMARY KEY,
    board_id text NOT NULL REFERENCES boards,
    uploader text NOT NULL,
    added_at bigint NOT NULL
);
CREATE INDEX board_files_board ON board_files (board_id);

CREATE TABLE card_files (
    card_id text NOT NULL REFERENCES cards ON DELETE CASCADE,
    file_id text NOT NULL REFERENCES board_files ON DELETE CASCADE,
    added_at bigint NOT NULL,
    -- Keeps the order of files that were added in the same moment.
    place bigint GENERATED ALWAYS AS IDENTITY,
    PRIMARY KEY (card_id, file_id)
);
CREATE INDEX card_files_file ON card_files (file_id);

-- Files that no board has any more. The files feature takes them from here and
-- deletes their bytes.
CREATE TABLE board_files_released (
    file_id text PRIMARY KEY,
    at bigint NOT NULL
);
