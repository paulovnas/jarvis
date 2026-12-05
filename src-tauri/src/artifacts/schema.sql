CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    private_owner TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS artifacts_project_owner ON artifacts(project_id, private_owner);

CREATE TABLE IF NOT EXISTS artifact_versions (
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK(revision > 0),
    title TEXT NOT NULL,
    filename TEXT NOT NULL,
    mime TEXT NOT NULL,
    content BLOB NOT NULL,
    updated_at INTEGER NOT NULL,
    call_key TEXT UNIQUE,
    call_digest TEXT,
    PRIMARY KEY(artifact_id, revision)
);
