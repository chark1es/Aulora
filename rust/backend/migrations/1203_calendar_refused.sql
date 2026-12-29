-- With which role Google refused to say what is in this calendar. The next list of calendars says
-- whether that was another role by then, or whether it can't be read at all.
ALTER TABLE calendars ADD COLUMN refused_role text;
