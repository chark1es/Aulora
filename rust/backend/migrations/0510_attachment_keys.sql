-- Which version of the server's key sealed the object. Null if nobody has looked, as
-- for what came before this column and from 1.x. The object itself says it as well.
ALTER TABLE attachment_objects ADD COLUMN key_version text;
