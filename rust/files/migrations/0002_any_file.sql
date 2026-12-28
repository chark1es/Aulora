-- Films, sounds and files that nothing here looks into.
ALTER TABLE files DROP CONSTRAINT files_format_check, ADD CONSTRAINT files_format_check
    CHECK (format IN ('docx','xlsx','pptx','pdf','png','jpeg','gif','webp','text',
                      'film','sound','other'));
