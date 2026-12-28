-- Which stored file of 1.x becomes which attachment. Only the import uses these two.
CREATE TABLE attachment_imports (
    storage_id text NOT NULL,
    attachment_id text NOT NULL REFERENCES attachments ON DELETE CASCADE,
    variant text NOT NULL CHECK (variant IN ('original', 'thumbnail')),
    -- What the seal of 1.x is bound to. Null for a picture that it never sealed.
    record text,
    -- 'damaged' could not be opened in 1.x either. 'lost' was gone before the export.
    -- 'drawn' was an SVG and is a PNG now.
    state text NOT NULL DEFAULT 'waiting'
        CHECK (state IN ('waiting', 'copied', 'drawn', 'damaged', 'lost')),
    PRIMARY KEY (storage_id, attachment_id, variant)
);
CREATE INDEX attachment_imports_attachment ON attachment_imports (attachment_id);

-- Part of the name of each object that the import writes. A run that stopped finds what
-- it had written, and another database on the same bucket never does.
CREATE TABLE attachment_import_name (salt text NOT NULL);
INSERT INTO attachment_import_name VALUES (gen_random_uuid()::text);
