-- Somebody ended the link. That is for good: whoever wants the file linked again
-- picks it again, and gets a link of its own. The ledger, the digests, the pins
-- and the gaps of an ended link stay as they are.
ALTER TABLE drive_links
    ADD COLUMN ended_at bigint,
    ADD COLUMN ended_by text,
    ADD CHECK ((ended_at IS NULL) = (ended_by IS NULL));
CREATE FUNCTION refuse_link_revival() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.ended_at IS NOT NULL AND NEW.ended_at IS DISTINCT FROM OLD.ended_at THEN
        RAISE EXCEPTION 'an ended link never goes on';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER drive_links_ended BEFORE UPDATE OF ended_at ON drive_links
    FOR EACH ROW EXECUTE FUNCTION refuse_link_revival();
