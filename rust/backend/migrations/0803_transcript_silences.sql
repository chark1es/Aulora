-- When a person kept their voice out of a transcript, each time that they did. What was said
-- then is never written down, however late it arrives and whatever they have decided since.
CREATE TABLE transcript_silences (
    transcript_id text NOT NULL,
    speaker text NOT NULL,
    from_at bigint NOT NULL,
    -- Null for as long as they stay out.
    until_at bigint,
    PRIMARY KEY (transcript_id, speaker, from_at),
    FOREIGN KEY (transcript_id, speaker) REFERENCES transcript_speakers ON DELETE CASCADE
);
INSERT INTO transcript_silences (transcript_id, speaker, from_at)
    SELECT transcript_id, speaker, opted_out_at FROM transcript_speakers
    WHERE opted_out_at IS NOT NULL;
