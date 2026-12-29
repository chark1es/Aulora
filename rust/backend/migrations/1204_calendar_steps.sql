-- How far a series is that is cut in two: the version of the new one as Aulora made it, and
-- whether the old one may have been cut already. Only then can the new one be taken back.
ALTER TABLE calendar_writes ADD COLUMN made_version text;
ALTER TABLE calendar_writes ADD COLUMN cutting boolean NOT NULL DEFAULT false;
