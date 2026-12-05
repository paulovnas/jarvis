CREATE TABLE bot_sidebar_order (
    bot_id TEXT UNIQUE REFERENCES bots(id) ON DELETE CASCADE CHECK (bot_id <> 'jarvito'),
    group_id TEXT UNIQUE REFERENCES bot_groups(project_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    CHECK ((bot_id IS NULL) <> (group_id IS NULL))
);

CREATE INDEX bot_sidebar_position_idx ON bot_sidebar_order(position);

-- Preserve the previous display order for profiles and groups already in the sidebar.
INSERT INTO bot_sidebar_order(bot_id, group_id, position)
SELECT bot_id, group_id, ROW_NUMBER() OVER (ORDER BY kind, name COLLATE NOCASE, COALESCE(bot_id, group_id)) - 1
FROM (
    SELECT id AS bot_id, NULL AS group_id, name, 0 AS kind FROM bots WHERE id <> 'jarvito'
    UNION ALL
    SELECT NULL, g.project_id, p.name, 1 FROM bot_groups g JOIN projects p ON p.id = g.project_id
);

CREATE TRIGGER bot_sidebar_for_bot AFTER INSERT ON bots WHEN NEW.id <> 'jarvito'
BEGIN
    INSERT INTO bot_sidebar_order(bot_id, position)
    SELECT NEW.id, COALESCE(MAX(position), -1) + 1 FROM bot_sidebar_order;
END;

CREATE TRIGGER bot_sidebar_for_group AFTER INSERT ON bot_groups
BEGIN
    INSERT INTO bot_sidebar_order(group_id, position)
    SELECT NEW.project_id, COALESCE(MAX(position), -1) + 1 FROM bot_sidebar_order;
END;
