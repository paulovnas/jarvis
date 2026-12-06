use super::*;
use crate::library;
use rusqlite::Connection;

fn publication(key: &str, content: &str) -> store::Publication {
    store::Publication {
        title: "Plano".into(),
        filename: "plano.md".into(),
        bytes: content.as_bytes().to_vec(),
        revision_of: None,
        call_key: Some(key.into()),
    }
}

pub(super) fn create_project(
    db: &mut Connection,
    directory: &Path,
) -> Result<String, library::LibraryError> {
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM workspaces)", [], |row| {
        row.get::<_, bool>(0)
    })? {
        library::insert_workspace(db, "Project workspace")?;
    }
    let space: String = db.query_row(
        "SELECT id FROM workspaces ORDER BY rowid LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    library::insert_project(db, &space, directory)?;
    Ok(
        db.query_row("SELECT project_id FROM navigation_selection", [], |row| {
            row.get(0)
        })?,
    )
}

#[test]
fn project_versions_are_atomic_scoped_and_reopen_after_restart() {
    let home = tempfile::tempdir().unwrap();
    let project_a = tempfile::tempdir().unwrap();
    let project_b = tempfile::tempdir().unwrap();
    let db_path = home.path().join("artifacts.db");
    let mut db = Connection::open(&db_path).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    let project = create_project(&mut db, project_a.path()).unwrap();
    let other = create_project(&mut db, project_b.path()).unwrap();
    let first_chat = library::create_bot_conversation(&db, home.path(), &project)
        .unwrap()
        .0;
    let next_chat = library::create_bot_conversation(&db, home.path(), &project)
        .unwrap()
        .0;
    let other_chat = library::create_bot_conversation(&db, home.path(), &other)
        .unwrap()
        .0;
    let shared = store::scope(&db, &first_chat).unwrap();
    let private = store::scope(&db, &other_chat).unwrap();
    let original = store::publish(&mut db, home.path(), &shared, publication("first", "# Rascunho")).unwrap();
    assert_eq!(
        original,
        store::publish(&mut db, home.path(), &shared, publication("first", "# Rascunho")).unwrap()
    );
    assert_eq!(
        store::publish(&mut db, home.path(), &shared, publication("first", "different"))
            .unwrap_err()
            .code,
        "artifact_conflict"
    );
    assert_eq!(
        store::get(&db, &private, &original.id, None)
            .unwrap_err()
            .code,
        "artifact_not_found"
    );

    let mut change = publication("second", "# Pronto");
    change.revision_of = Some((original.id.clone(), 1));
    let updated = store::publish(&mut db, home.path(), &shared, change).unwrap();
    assert_eq!(updated.revision, 2);
    let mut stale = publication("old", "stale");
    stale.revision_of = Some((original.id.clone(), 1));
    assert_eq!(
        store::publish(&mut db, home.path(), &shared, stale).unwrap_err().code,
        "artifact_conflict"
    );
    db.execute("DELETE FROM conversations WHERE id=?1", [&first_chat])
        .unwrap();
    drop(db);

    let mut db = Connection::open(db_path).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    let scope = store::scope(&db, &next_chat).unwrap();
    assert_eq!(
        store::list(&db, &scope, "plano", 0).unwrap().items,
        [updated]
    );
    assert_eq!(
        store::read(&db, &scope, &original.id, Some(1)).unwrap().1,
        b"# Rascunho"
    );
    assert_eq!(
        store::read(&db, &scope, &original.id, None).unwrap().1,
        b"# Pronto"
    );
    assert_eq!(store::versions(&db, &original.id).unwrap().len(), 2);
    db.execute("DELETE FROM conversations WHERE id=?1", [&next_chat])
        .unwrap();
    db.execute("DELETE FROM projects WHERE id=?1", [&project])
        .unwrap();
    assert!(store::versions(&db, &original.id).unwrap().is_empty());
}

#[test]
fn source_and_preview_respect_format_and_size() {
    let dir = tempfile::tempdir().unwrap();
    let huge = dir.path().join("too-large.html");
    fs::File::create(&huge)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(read_file(&huge).unwrap_err().code, "artifact_size");
    assert!(read_file(dir.path()).is_err());
    assert_eq!(media_type("map.htm", b"<p>map</p>"), "text/html");
    assert_eq!(
        media_type("slides.pptx", b"PK\0\x08"),
        "application/octet-stream"
    );
    assert_eq!(short_text("a🧭b", 3), "a");
}

#[test]
fn direct_chat_artifacts_do_not_leak_to_other_conversations() {
    let home = tempfile::tempdir().unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    let global = library::companion::GLOBAL_PROJECT_ID;
    let chat = library::create_bot_conversation(&db, home.path(), global)
        .unwrap()
        .0;
    let other = library::create_bot_conversation(&db, home.path(), global)
        .unwrap()
        .0;
    let scope = store::scope(&db, &chat).unwrap();
    let another_scope = store::scope(&db, &other).unwrap();
    let saved = store::publish(&mut db, home.path(), &scope, publication("direct", "# Private plan")).unwrap();
    assert!(store::list(&db, &another_scope, "", 0)
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        store::get(&db, &another_scope, &saved.id, None)
            .unwrap_err()
            .code,
        "artifact_not_found"
    );
}

#[cfg(unix)]
#[test]
fn project_import_does_not_follow_aliases_across_assigned_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let restricted = root.join("reserved");
    fs::create_dir(&restricted).unwrap();
    fs::write(restricted.join("report.md"), "# Internal").unwrap();
    std::os::unix::fs::symlink(restricted, root.join("public")).unwrap();
    assert!(library::files::resolve_project_file(&root, "public/report.md").is_err());
}
