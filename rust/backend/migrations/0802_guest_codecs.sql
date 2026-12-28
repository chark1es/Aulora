-- What the guest's browser can show, until they are let in: see call_seats.
ALTER TABLE guests ADD COLUMN decodes text[] NOT NULL DEFAULT '{}';
