//! Internal persistence scope and silent project handoffs for the primary bot.
use super::*;
use crate::bots::{PRIMARY_BOT_ID, PRIMARY_BOT_NAME};

pub(crate) const GLOBAL_WORKSPACE_ID: &str = "00000000000000000000000000000001";
pub(crate) const GLOBAL_PROJECT_ID: &str = "00000000000000000000000000000002";
pub(crate) const GLOBAL_CONVERSATION_ID: &str = "00000000000000000000000000000003";
const GLOBAL_HEADER_TITLE: &str = "Jarvito";
const V38_GLOBAL_INDEX_TITLE: &str = "Muti";

fn primary_chat_profile(db: &Connection) -> Result<(String, Option<String>), PersistenceError> {
    if crate::bots::migration_completed(db)? {
        let profile = db
            .query_row(
                "SELECT name,conversation_id FROM bots WHERE id=?1 AND scope_project_id IS NULL",
                [PRIMARY_BOT_ID],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some(profile) = profile {
            return Ok(profile);
        }
    }
    Ok((PRIMARY_BOT_NAME.into(), None))
}

pub(crate) fn repair_global_title(
    db: &mut Connection,
    home: &Path,
) -> Result<(), PersistenceError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let indexed = tx
        .query_row(
            "SELECT c.title,c.created_at FROM conversations c JOIN projects p ON p.id=c.project_id
             WHERE c.id=?1 AND c.project_id=?2 AND p.workspace_id=?3
               AND COALESCE(c.journal_project_id,c.project_id)=?2
               AND (c.title=?4 OR (c.title=?5 AND c.display_title IS NULL))",
            params![
                GLOBAL_CONVERSATION_ID,
                GLOBAL_PROJECT_ID,
                GLOBAL_WORKSPACE_ID,
                V38_GLOBAL_INDEX_TITLE,
                GLOBAL_HEADER_TITLE
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((title, created_at)) = indexed else {
        return Ok(());
    };
    let (display_title, bound_conversation) = primary_chat_profile(&tx)?;
    // Only the old v38 upgrade could have replaced the title on this bound chat.
    if title == V38_GLOBAL_INDEX_TITLE
        && bound_conversation.as_deref() != Some(GLOBAL_CONVERSATION_ID)
    {
        return Ok(());
    }
    let Ok(header) = session_path(home, GLOBAL_PROJECT_ID, GLOBAL_CONVERSATION_ID, false)
        .and_then(|path| read_session_header(&path))
    else {
        return Ok(());
    };
    if header.kind != "session"
        || header.version != 1
        || header.id != GLOBAL_CONVERSATION_ID
        || header.project_id != GLOBAL_PROJECT_ID
        || header.title != GLOBAL_HEADER_TITLE
        || header.created_at != created_at
    {
        return Ok(());
    }
    tx.execute(
        "UPDATE conversations SET title=?1,display_title=COALESCE(display_title,?2) WHERE id=?3",
        params![header.title, display_title, GLOBAL_CONVERSATION_ID],
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn ensure_global_project(tx: &Connection, home: &Path) -> Result<Project, LibraryError> {
    let root = global::directory(tx, home)?;
    tx.execute(
        "INSERT OR IGNORE INTO workspaces(id,name) VALUES(?1,?2)",
        params![
            GLOBAL_WORKSPACE_ID,
            "Jarvito · internal-00000000000000000000000000000001"
        ],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO projects(id,workspace_id,name,path,icon,color) VALUES(?1,?2,'Global',?3,'bot','cyan')",
        params![GLOBAL_PROJECT_ID, GLOBAL_WORKSPACE_ID, root.to_string_lossy()],
    )?;
    let mut stored = project(tx, GLOBAL_PROJECT_ID)?;
    if stored.name != "Global" {
        tx.execute(
            "UPDATE projects SET name='Global' WHERE id=?1",
            [GLOBAL_PROJECT_ID],
        )?;
    }
    let legacy = crate::data_dir::root(home).join("companion").join("global");
    if stored.workspace_id != GLOBAL_WORKSPACE_ID {
        return Err(LibraryError::invalid_session());
    }
    if Path::new(&stored.path) != root {
        if fs::canonicalize(&legacy).ok().as_deref() != Some(Path::new(&stored.path)) {
            return Err(LibraryError::invalid_session());
        }
        tx.execute(
            "UPDATE projects SET path=?1 WHERE id=?2",
            params![root.to_string_lossy(), GLOBAL_PROJECT_ID],
        )?;
        stored.path = root.to_string_lossy().into_owned();
    }
    Ok(stored)
}

pub(crate) fn ensure_global(connection: &mut Connection, home: &Path) -> Result<(), LibraryError> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored = ensure_global_project(&tx, home)?;
    let (display_title, _) = primary_chat_profile(&tx)?;
    let mut created_journal = None;
    let exists = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?1)",
        [GLOBAL_CONVERSATION_ID],
        |row| row.get::<_, bool>(0),
    )?;
    if exists {
        read_conversation(&tx, home, GLOBAL_CONVERSATION_ID)?;
        tx.execute(
            "UPDATE conversations SET display_title=?1 WHERE id=?2 AND display_title IS NULL",
            params![display_title, GLOBAL_CONVERSATION_ID],
        )?;
    } else {
        tx.execute(
            "INSERT INTO conversations(id,project_id,title,display_title,title_source) VALUES(?1,?2,?3,?4,'manual')",
            params![GLOBAL_CONVERSATION_ID, GLOBAL_PROJECT_ID, GLOBAL_HEADER_TITLE, display_title],
        )?;
        let record = conversation(&tx, GLOBAL_CONVERSATION_ID)?;
        let path = session_path(home, GLOBAL_PROJECT_ID, GLOBAL_CONVERSATION_ID, true)?;
        let header = SessionHeader {
            kind: "session".into(),
            version: 1,
            id: GLOBAL_CONVERSATION_ID.into(),
            project_id: GLOBAL_PROJECT_ID.into(),
            cwd: stored.path,
            title: GLOBAL_HEADER_TITLE.into(),
            created_at: record.created_at,
        };
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && !metadata.is_symlink() => {
                // A process exit can leave the durable header before SQLite commits.
                // Reattach only the exact reserved journal, never overwrite its history.
                let existing = read_session_header(&path)?;
                if existing.kind != header.kind
                    || existing.version != header.version
                    || existing.id != header.id
                    || existing.project_id != header.project_id
                    || existing.title != header.title
                {
                    return Err(LibraryError::invalid_session());
                }
                tx.execute(
                    "UPDATE conversations SET created_at=?1 WHERE id=?2",
                    params![existing.created_at, GLOBAL_CONVERSATION_ID],
                )?;
                read_conversation(&tx, home, GLOBAL_CONVERSATION_ID)?;
            }
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {
                persist_header(&path, &header)?;
                created_journal = Some(path);
            }
            _ => return Err(LibraryError::invalid_session()),
        }
    }
    let attached = crate::bots::bind_primary_conversation(&tx, GLOBAL_CONVERSATION_ID);
    if attached.is_err() || tx.commit().is_err() {
        if let Some(path) = created_journal {
            let _ = fs::remove_file(path);
        }
        return Err(LibraryError::storage());
    }
    Ok(())
}

pub(crate) fn create_conversation_silently(
    connection: &mut Connection,
    home: &Path,
    project_id: &str,
) -> Result<String, LibraryError> {
    if project_id == GLOBAL_PROJECT_ID {
        return Err(LibraryError::missing());
    }
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let project = project(&tx, project_id)?;
    let root = project_location(&tx, project_id)?;
    if let Some(existing) = latest_empty_conversation(&tx, home, project_id, "Nova Conversa")? {
        tx.commit()?;
        return Ok(existing.id);
    }
    let id = new_id()?;
    tx.execute("INSERT INTO conversations(id,project_id,title,title_source) VALUES(?1,?2,'Nova Conversa','default')", params![id,project_id])?;
    let record = conversation(&tx, &id)?;
    let path = session_path(home, project_id, &id, true)?;
    persist_header(
        &path,
        &SessionHeader {
            kind: "session".into(),
            version: 1,
            id: id.clone(),
            project_id: project.id,
            cwd: root.to_string_lossy().into_owned(),
            title: "Nova Conversa".into(),
            created_at: record.created_at,
        },
    )?;
    if tx.commit().is_err() {
        let _ = fs::remove_file(path);
        return Err(LibraryError::storage());
    }
    Ok(id)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Scope {
    pub project_id: String,
    pub project_name: String,
    pub workspace_name: String,
}

pub(crate) fn scope(connection: &Connection, id: &str) -> Result<Scope, LibraryError> {
    let project = project(connection, id)?;
    if project.workspace_id == GLOBAL_WORKSPACE_ID {
        return Err(LibraryError::missing());
    }
    let workspace = workspace(connection, &project.workspace_id)?;
    Ok(Scope {
        project_id: project.id,
        project_name: project.name,
        workspace_name: workspace.name,
    })
}

pub(crate) fn conversation_scope(connection: &Connection, id: &str) -> Result<Scope, LibraryError> {
    scope(connection, &conversation(connection, id)?.project_id)
}

pub(crate) fn validate_conversation_scope(
    connection: &Connection,
    home: &Path,
    id: &str,
    project_id: &str,
) -> Result<(), LibraryError> {
    let details = read_conversation(connection, home, id)?;
    if details.project.id != project_id || project_id == GLOBAL_PROJECT_ID {
        return Err(LibraryError::missing());
    }
    project_location(connection, project_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_chat_is_shared_without_exposing_the_internal_project_or_changing_selection() {
        let home = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        let selected = insert_workspace(&mut db, "Meu workspace")
            .unwrap()
            .selection;
        ensure_global(&mut db, home.path()).unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        let visible = snapshot(&db).unwrap();
        assert_eq!(visible.selection, selected);
        assert_eq!(visible.workspaces.len(), 1);
        assert!(visible.projects.is_empty());
        assert_eq!(visible.conversations.len(), 1);
        assert_eq!(visible.conversations[0].id, GLOBAL_CONVERSATION_ID);
        assert_eq!(visible.conversations[0].title, "Muti");
        assert!(serde_json::to_value(&visible).unwrap()["conversations"][0]["projectId"].is_null());
        assert_eq!(
            read_conversation(&db, home.path(), GLOBAL_CONVERSATION_ID)
                .unwrap()
                .project
                .id,
            GLOBAL_PROJECT_ID
        );
        assert!(scope(&db, GLOBAL_PROJECT_ID).is_err());
    }

    #[test]
    fn profile_open_repairs_v38_title_and_preserves_journal_and_explicit_title() {
        for explicit_title in [None, Some("Conversa particular")] {
            let home = tempfile::tempdir().unwrap();
            let state = AppState::default();
            let (path, original) = state
                .with_connection(home.path(), |db| -> Result<_, LibraryError> {
                    crate::bots::ensure_schema(db)?;
                    db.execute_batch(
                        "INSERT INTO bot_migration(id,phase) VALUES(1,'completed');
                        INSERT INTO bots(id,name,description,instructions,shape,color,eyes)
                        VALUES('jarvito','Farol','','','diamond','accent','wide');",
                    )?;
                    ensure_global(db, home.path())?;
                    assert_eq!(conversation(db, GLOBAL_CONVERSATION_ID)?.title, "Farol");
                    if let Some(title) = explicit_title {
                        rename_conversation_record(db, home.path(), GLOBAL_CONVERSATION_ID, title)?;
                    } else {
                        db.execute(
                            "UPDATE conversations SET display_title=NULL WHERE id=?1",
                            [GLOBAL_CONVERSATION_ID],
                        )?;
                    }
                    db.execute(
                        "UPDATE conversations SET title='Muti' WHERE id=?1",
                        [GLOBAL_CONVERSATION_ID],
                    )?;
                    let path = conversation_journal_path(db, home.path(), GLOBAL_CONVERSATION_ID)?;
                    let mut original = fs::read(&path).unwrap();
                    original.extend_from_slice(
                        b"{\"type\":\"message\",\"role\":\"user\",\"content\":\"Historico\"}\n",
                    );
                    fs::write(&path, &original).unwrap();
                    Ok((path, original))
                })
                .unwrap();

            for _ in 0..2 {
                state.close();
                state
                    .with_connection(home.path(), |db| -> Result<_, LibraryError> {
                        let details = read_conversation(db, home.path(), GLOBAL_CONVERSATION_ID)?;
                        assert_eq!(
                            details.conversation.title,
                            explicit_title.unwrap_or("Farol")
                        );
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(fs::read(&path).unwrap(), original);
            }
        }
    }

    #[test]
    fn v38_title_repair_leaves_an_unverified_header_invalid() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::default();
        state
            .with_connection(home.path(), |db| -> Result<_, LibraryError> {
                crate::bots::ensure_schema(db)?;
                db.execute_batch(
                    "INSERT INTO bot_migration(id,phase) VALUES(1,'completed');
                INSERT INTO bots(id,name,description,instructions,shape,color,eyes)
                VALUES('jarvito','Muti','','','diamond','accent','wide');",
                )?;
                ensure_global(db, home.path())?;
                db.execute(
                    "UPDATE conversations SET title='Muti',created_at=created_at + 1 WHERE id=?1",
                    [GLOBAL_CONVERSATION_ID],
                )?;
                Ok(())
            })
            .unwrap();
        state.close();
        state
            .with_connection(home.path(), |db| -> Result<_, LibraryError> {
                assert_eq!(
                    conversation(db, GLOBAL_CONVERSATION_ID)?.initial_title,
                    "Muti"
                );
                assert_eq!(
                    read_conversation(db, home.path(), GLOBAL_CONVERSATION_ID)
                        .unwrap_err()
                        .code,
                    "invalid_session"
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn historical_hidden_selections_recover_to_the_first_visible_workspace_without_changing_history(
    ) {
        let home = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        let first = insert_workspace(&mut db, "Primeiro workspace")
            .unwrap()
            .selection;
        insert_workspace(&mut db, "Segundo workspace").unwrap();
        let history = session_path(
            home.path(),
            GLOBAL_PROJECT_ID,
            GLOBAL_CONVERSATION_ID,
            false,
        )
        .unwrap();
        let original = fs::read(&history).unwrap();
        for hidden in [
            Selection {
                workspace_id: Some(GLOBAL_WORKSPACE_ID.into()),
                ..Selection::default()
            },
            Selection {
                workspace_id: Some(GLOBAL_WORKSPACE_ID.into()),
                project_id: Some(GLOBAL_PROJECT_ID.into()),
                ..Selection::default()
            },
            Selection {
                workspace_id: Some(GLOBAL_WORKSPACE_ID.into()),
                project_id: Some(GLOBAL_PROJECT_ID.into()),
                conversation_id: Some(GLOBAL_CONVERSATION_ID.into()),
            },
        ] {
            save_selection(&db, &hidden).unwrap();
            let visible = snapshot(&db).unwrap();
            let expected = Selection {
                conversation_id: hidden.conversation_id.clone(),
                ..first.clone()
            };
            assert_eq!(visible.selection, expected);
            assert_eq!(visible.workspaces.len(), 2);
            assert!(visible.projects.is_empty());
            assert_eq!(visible.conversations.len(), 1);
            let stored: (Option<String>, Option<String>, Option<String>) = db
                .query_row(
                    "SELECT workspace_id, project_id, conversation_id FROM navigation_selection WHERE id=1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(
                stored,
                (
                    first.workspace_id.clone(),
                    None,
                    hidden.conversation_id.clone()
                )
            );
        }
        assert_eq!(fs::read(&history).unwrap(), original);
        assert_eq!(
            read_conversation(&db, home.path(), GLOBAL_CONVERSATION_ID)
                .unwrap()
                .project
                .id,
            GLOBAL_PROJECT_ID
        );
    }

    #[test]
    fn hidden_selection_recovers_to_an_empty_selection_when_no_workspace_is_visible() {
        let home = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        save_selection(
            &db,
            &Selection {
                workspace_id: Some(GLOBAL_WORKSPACE_ID.into()),
                project_id: Some(GLOBAL_PROJECT_ID.into()),
                conversation_id: Some(GLOBAL_CONVERSATION_ID.into()),
            },
        )
        .unwrap();
        let visible = snapshot(&db).unwrap();
        assert!(visible.workspaces.is_empty());
        assert!(visible.projects.is_empty());
        assert_eq!(visible.conversations.len(), 1);
        assert_eq!(
            visible.selection.conversation_id.as_deref(),
            Some(GLOBAL_CONVERSATION_ID)
        );
        assert!(visible.selection.project_id.is_none());
        assert!(visible.selection.workspace_id.is_none());
        let stored: (Option<String>, Option<String>, Option<String>) = db
            .query_row(
                "SELECT workspace_id, project_id, conversation_id FROM navigation_selection WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(stored, (None, None, Some(GLOBAL_CONVERSATION_ID.into())));
    }

    #[test]
    fn hidden_targets_cannot_replace_a_visible_conversation_selection() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        let workspace = insert_workspace(&mut db, "Workspace").unwrap();
        let library = insert_project(&mut db, &workspace.workspaces[0].id, root.path()).unwrap();
        let expected =
            insert_conversation(&mut db, home.path(), &library.projects[0].id, "Trabalho").unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        let shared = snapshot(&db).unwrap();
        assert_eq!(shared.selection, expected.selection);
        for target in [
            LibraryTarget::Workspace(GLOBAL_WORKSPACE_ID.into()),
            LibraryTarget::Project(GLOBAL_PROJECT_ID.into()),
        ] {
            assert_eq!(
                select_item(&mut db, home.path(), target).unwrap_err().code,
                "not_found"
            );
            assert_eq!(snapshot(&db).unwrap(), shared);
        }
        let selected = select_item(
            &mut db,
            home.path(),
            LibraryTarget::Conversation(GLOBAL_CONVERSATION_ID.into()),
        )
        .unwrap();
        assert_eq!(
            selected.selection.conversation_id.as_deref(),
            Some(GLOBAL_CONVERSATION_ID)
        );
        assert!(selected.selection.project_id.is_none());
    }

    #[test]
    fn interrupted_global_indexing_recovers_the_same_journal_without_overwriting() {
        let home = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        let next = tempfile::tempdir().unwrap();
        global::change_directory(&mut db, next.path()).unwrap();
        let path = session_path(
            home.path(),
            GLOBAL_PROJECT_ID,
            GLOBAL_CONVERSATION_ID,
            false,
        )
        .unwrap();
        let original = fs::read(&path).unwrap();
        db.execute(
            "DELETE FROM conversations WHERE id=?1",
            [GLOBAL_CONVERSATION_ID],
        )
        .unwrap();
        ensure_global(&mut db, home.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(
            read_conversation(&db, home.path(), GLOBAL_CONVERSATION_ID)
                .unwrap()
                .conversation
                .id,
            GLOBAL_CONVERSATION_ID
        );
    }

    #[test]
    fn project_handoff_creates_a_real_journal_without_navigating_main() {
        let home = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        let workspace = insert_workspace(&mut db, "Workspace").unwrap();
        let library = insert_project(&mut db, &workspace.workspaces[0].id, root.path()).unwrap();
        let selected = library.selection;
        let project_id = &library.projects[0].id;
        let id = create_conversation_silently(&mut db, home.path(), project_id).unwrap();
        assert_eq!(snapshot(&db).unwrap().selection, selected);
        validate_conversation_scope(&db, home.path(), &id, project_id).unwrap();
        assert_eq!(
            create_conversation_silently(&mut db, home.path(), project_id).unwrap(),
            id
        );
        assert!(validate_conversation_scope(&db, home.path(), &id, GLOBAL_PROJECT_ID).is_err());
    }
}
