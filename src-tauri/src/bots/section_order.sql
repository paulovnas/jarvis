CREATE TABLE bot_sidebar_section_order (
    section_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_sections(id) ON DELETE CASCADE,
    position INTEGER NOT NULL
);

INSERT INTO bot_sidebar_section_order(section_id, position)
SELECT id, ROW_NUMBER() OVER (ORDER BY rowid) - 1 FROM bot_sections;

CREATE TRIGGER bot_sidebar_for_section AFTER INSERT ON bot_sections
BEGIN
    INSERT INTO bot_sidebar_section_order(section_id, position)
    SELECT NEW.id, COALESCE(MAX(position), -1) + 1 FROM bot_sidebar_section_order;
END;
