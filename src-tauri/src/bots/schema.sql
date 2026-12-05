CREATE TABLE IF NOT EXISTS bot_migration (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    phase TEXT NOT NULL CHECK (phase IN ('cleaning', 'completed'))
);

CREATE TABLE IF NOT EXISTS bot_sections (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS bots (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    instructions TEXT NOT NULL,
    soul TEXT NOT NULL DEFAULT '',
    memory TEXT NOT NULL DEFAULT '',
    model TEXT,
    shape TEXT NOT NULL,
    color TEXT NOT NULL,
    eyes TEXT NOT NULL,
    tool_scope TEXT CHECK (tool_scope IS NULL OR json_valid(tool_scope)),
    section_id TEXT REFERENCES bot_sections(id) ON DELETE SET NULL,
    conversation_id TEXT UNIQUE REFERENCES conversations(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS bot_groups (
    project_id TEXT PRIMARY KEY NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    admin_bot_id TEXT NOT NULL,
    section_id TEXT REFERENCES bot_sections(id) ON DELETE SET NULL,
    conversation_id TEXT UNIQUE REFERENCES conversations(id) ON DELETE SET NULL,
    FOREIGN KEY (project_id, admin_bot_id) REFERENCES bot_group_members(project_id, bot_id)
        DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE IF NOT EXISTS bot_group_members (
    project_id TEXT NOT NULL REFERENCES bot_groups(project_id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id),
    position INTEGER NOT NULL,
    PRIMARY KEY (project_id, bot_id)
);

CREATE INDEX IF NOT EXISTS bot_group_members_bot_idx ON bot_group_members(bot_id);

CREATE TRIGGER IF NOT EXISTS bot_group_for_project
AFTER INSERT ON projects
WHEN NEW.id <> '00000000000000000000000000000002'
    AND EXISTS (SELECT 1 FROM bot_migration WHERE phase = 'completed')
BEGIN
    INSERT INTO bot_groups(project_id, admin_bot_id) VALUES(NEW.id, 'jarvito');
    INSERT INTO bot_group_members(project_id, bot_id, position) VALUES(NEW.id, 'jarvito', 0);
END;
