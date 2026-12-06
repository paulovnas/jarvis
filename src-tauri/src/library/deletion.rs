use super::*;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum DeleteTarget {
    Workspace(String),
    Project(String),
    Conversation(String),
    Bot(String),
}

impl DeleteTarget {
    fn id(&self) -> &str {
        match self {
            Self::Workspace(id) | Self::Project(id) | Self::Conversation(id) | Self::Bot(id) => id,
        }
    }
}

fn deletion_error() -> LibraryError {
    LibraryError::new("delete_history", "Não foi possível concluir a exclusão dos históricos. Verifique as permissões e tente excluir novamente.")
}

fn recovery_error() -> LibraryError {
    LibraryError::new("delete_recovery", "Não foi possível restaurar um histórico após uma exclusão incompleta. Os arquivos foram preservados; verifique as permissões e tente novamente.")
}

fn is_directory(path: &Path) -> Result<bool, LibraryError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.is_symlink() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(deletion_error()),
    }
}

fn history_root(home: &Path) -> Result<Option<PathBuf>, LibraryError> {
    let root = crate::data_dir::root(home);
    if !is_directory(&root)? {
        return Ok(None);
    }
    let root = root.join("sessions");
    Ok(is_directory(&root)?.then_some(root))
}

// Recognize only Jarvis journals, disposable indexes, and recovery copies.
fn history_id(filename: &str) -> Option<&str> {
    if let Some(id) = filename.strip_suffix(".jarvis-index.json") {
        return valid_id(id).then_some(id);
    }
    let stem = filename.strip_suffix(".jsonl")?;
    if valid_id(stem) {
        return Some(stem);
    }
    let (id, recovery) = stem.split_once(".recovery-")?;
    (valid_id(id) && valid_id(recovery)).then_some(id)
}

fn regular_file(path: &Path) -> Result<(), LibraryError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| deletion_error())?;
    if !metadata.is_file() || metadata.is_symlink() {
        return Err(deletion_error());
    }
    Ok(())
}

fn sync_directory(directory: &Path) -> Result<(), LibraryError> {
    #[cfg(unix)]
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|_| deletion_error())?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

fn restore(staged: &[(PathBuf, PathBuf)]) -> Result<(), LibraryError> {
    for (original, pending) in staged.iter().rev() {
        if !is_directory(pending).unwrap_or(false) {
            regular_file(pending).map_err(|_| recovery_error())?;
        }
        match fs::symlink_metadata(original) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(recovery_error()),
        }
        fs::rename(pending, original).map_err(|_| recovery_error())?;
        sync_directory(original.parent().ok_or_else(recovery_error)?)
            .map_err(|_| recovery_error())?;
    }
    Ok(())
}

fn sync_staged_directories(staged: &[(PathBuf, PathBuf)]) -> Result<(), LibraryError> {
    let directories = staged
        .iter()
        .map(|(path, _)| path.parent().ok_or_else(deletion_error))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    for directory in directories {
        sync_directory(directory)?;
    }
    Ok(())
}

/// SQLite decides whether an interrupted staged deletion must be restored or completed.
pub(super) fn recover(connection: &Connection, home: &Path) -> Result<(), LibraryError> {
    cleanup_context_memory(connection, home)?;
    cleanup_beads_projects(connection, home)?;
    recover_bot_directories(connection, home)?;
    let Some(root) = history_root(home)? else {
        return Ok(());
    };
    for project_entry in fs::read_dir(root).map_err(|_| deletion_error())? {
        let entry = project_entry.map_err(|_| deletion_error())?;
        let project_id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&project_id) {
            continue;
        }
        let kind = entry.file_type().map_err(|_| deletion_error())?;
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        let directory = entry.path();
        for entry in fs::read_dir(&directory).map_err(|_| deletion_error())? {
            let entry = entry.map_err(|_| deletion_error())?;
            let filename = entry.file_name().to_string_lossy().into_owned();
            let Some((original_name, whole_project)) = filename
                .strip_suffix(".project-deleting")
                .map(|name| (name, true))
                .or_else(|| filename.strip_suffix(".deleting").map(|name| (name, false)))
            else {
                continue;
            };
            let Some(id) = history_id(original_name) else {
                continue;
            };
            regular_file(&entry.path())?;
            let exists = if whole_project {
                connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
                    [&project_id],
                    |row| row.get::<_, bool>(0),
                )?
            } else {
                connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1 AND COALESCE(journal_project_id,project_id) = ?2)",
                    params![id, project_id],
                    |row| row.get::<_, bool>(0),
                )?
            };
            if exists {
                restore(&[(directory.join(original_name), entry.path())])?;
            } else {
                fs::remove_file(entry.path()).map_err(|_| deletion_error())?;
                sync_directory(&directory)?;
            }
        }
    }
    Ok(())
}

fn recover_bot_directories(connection: &Connection, home: &Path) -> Result<(), LibraryError> {
    let root = crate::bots::workspace::directory(home);
    if !crate::bots::migration_completed(connection)? || !is_directory(&root)? {
        return Ok(());
    }
    let names = connection.prepare("SELECT id FROM bots")?
        .query_map([], |row| row.get::<_, String>(0))?
        .map(|id| id.map(|id| crate::bots::workspace::key(&id)))
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    for entry in fs::read_dir(&root).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let filename = entry.file_name();
        let Some(key) = filename.to_str().and_then(|name| name.strip_suffix(".bot-deleting")) else { continue };
        if !(valid_id(key) || key.strip_prefix("legacy-").is_some_and(|id| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())))
            || !is_directory(&entry.path())?
        {
            continue;
        }
        if names.contains(key) {
            restore(&[(root.join(key), entry.path())])?;
        } else {
            fs::remove_dir_all(entry.path()).map_err(|_| deletion_error())?;
            sync_directory(&root)?;
        }
    }
    Ok(())
}

// The database commit is the authority: a crash before commit retains memory,
// and a crash after commit leaves an orphan that the next recovery removes.
fn cleanup_context_memory(connection: &Connection, home: &Path) -> Result<(), LibraryError> {
    cleanup_attachments(connection, home)?;
    let workers = cleanup_workflows(connection, home)?;
    let directory = crate::data_dir::root(home).join("context-mode");
    if !is_directory(&directory)? {
        return Ok(());
    }
    let mut live: std::collections::HashSet<_> = connection
        .prepare("SELECT id FROM conversations")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .map(|id| {
            crate::core::context::storage(home, id)
                .file_name()
                .unwrap()
                .to_os_string()
        })
        .collect();
    for id in workers {
        if let Some(name) = crate::core::context::storage(home, &id).file_name() {
            live.insert(name.to_os_string());
        }
    }
    for entry in fs::read_dir(&directory).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text.len() != 64 || !text.bytes().all(|c| c.is_ascii_hexdigit()) || live.contains(&name)
        {
            continue;
        }
        if is_directory(&entry.path())? {
            fs::remove_dir_all(entry.path()).map_err(|_| deletion_error())?;
        }
    }
    sync_directory(&directory)
}

// Workflow artifacts belong to their conversation, never to the source checkout.
// Retain worker Context-mode stores while the owning conversation still exists.
fn cleanup_attachments(connection: &Connection, home: &Path) -> Result<(), LibraryError> {
    let root = crate::data_dir::root(home).join("attachments");
    if !is_directory(&root)? {
        return Ok(());
    }
    let live: std::collections::HashSet<String> = connection
        .prepare("SELECT id FROM conversations")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for entry in fs::read_dir(&root).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if valid_id(&id) && !live.contains(&id) && is_directory(&entry.path())? {
            fs::remove_dir_all(entry.path()).map_err(|_| deletion_error())?;
        }
    }
    sync_directory(&root)
}

fn cleanup_workflows(connection: &Connection, home: &Path) -> Result<Vec<String>, LibraryError> {
    let root = crate::data_dir::root(home).join("workflows");
    if !is_directory(&root)? {
        return Ok(vec![]);
    }
    let live: std::collections::HashSet<String> = connection
        .prepare("SELECT id FROM conversations")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut workers = vec![];
    for entry in fs::read_dir(&root).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        if !is_directory(&entry.path())? {
            continue;
        }
        if !live.contains(&id) {
            fs::remove_dir_all(entry.path()).map_err(|_| deletion_error())?;
            continue;
        }
        for artifact in fs::read_dir(entry.path()).map_err(|_| deletion_error())? {
            let artifact = artifact.map_err(|_| deletion_error())?;
            let name = artifact.file_name().to_string_lossy().into_owned();
            if let Some(worker) = name.strip_suffix(".jsonl").filter(|id| valid_id(id)) {
                workers.push(worker.to_owned());
            }
        }
    }
    sync_directory(&root)?;
    Ok(workers)
}

fn cleanup_beads_projects(connection: &Connection, home: &Path) -> Result<(), LibraryError> {
    let base = crate::data_dir::root(home).join("beads");
    if !is_directory(&base)? {
        return Ok(());
    }
    let directory = base.join("projects");
    if !is_directory(&directory)? {
        return Ok(());
    }
    let live: std::collections::HashSet<String> = connection
        .prepare("SELECT id FROM projects")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for entry in fs::read_dir(&directory).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if valid_id(&id) && !live.contains(&id) {
            crate::core::beads::cleanup_project(home, &id)
                .map_err(|_| LibraryError::new("delete_history", "O Beads ainda está concluindo uma operação ou seu armazenamento está indisponível. Tente novamente."))?;
        }
    }
    Ok(())
}

pub(crate) fn conversation_ids(
    connection: &Connection,
    target: &DeleteTarget,
) -> Result<Vec<String>, LibraryError> {
    if let DeleteTarget::Bot(id) = target {
        return crate::bots::bot_deletion_chats(connection, id);
    }
    if !valid_id(target.id()) {
        return Err(LibraryError::missing());
    }
    let sql = match target {
        DeleteTarget::Workspace(_) => "SELECT c.id FROM conversations c JOIN projects p ON p.id = c.project_id WHERE p.workspace_id = ?1",
        DeleteTarget::Project(_) => "SELECT id FROM conversations WHERE project_id = ?1",
        DeleteTarget::Conversation(_) => "SELECT id FROM conversations WHERE id = ?1",
        DeleteTarget::Bot(_) => unreachable!("Bot conversations are read above"),
    };
    let mut chats = connection
        .prepare(sql)?
        .query_map([target.id()], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    for bot in owned_bots(connection, target)? {
        if let Some(id) = connection.query_row("SELECT conversation_id FROM bots WHERE id=?1", [&bot], |row| row.get::<_, Option<String>>(0))? {
            if !chats.contains(&id) {
                chats.push(id);
            }
        }
    }
    Ok(chats)
}

fn owned_bots(connection: &Connection, target: &DeleteTarget) -> Result<Vec<String>, LibraryError> {
    let sql = match target {
        DeleteTarget::Bot(id) => return Ok(vec![id.clone()]),
        DeleteTarget::Project(_) => "SELECT id FROM bots WHERE scope_project_id=?1",
        DeleteTarget::Workspace(_) => "SELECT b.id FROM bots b JOIN projects p ON p.id=b.scope_project_id WHERE p.workspace_id=?1",
        DeleteTarget::Conversation(_) => return Ok(vec![]),
    };
    if !crate::bots::migration_completed(connection)? {
        return Ok(vec![]);
    }
    Ok(connection.prepare(sql)?.query_map([target.id()], |row| row.get(0))?.collect::<Result<_, _>>()?)
}
pub(super) fn files_to_delete(
    home: &Path,
    project_id: &str,
    conversation_id: Option<&str>,
) -> Result<Vec<PathBuf>, LibraryError> {
    if !valid_id(project_id) {
        return Err(deletion_error());
    }
    let Some(root) = history_root(home)? else {
        return Ok(vec![]);
    };
    let directory = root.join(project_id);
    if !is_directory(&directory)? {
        return Ok(vec![]);
    }
    let mut files = vec![];
    for entry in fs::read_dir(directory).map_err(|_| deletion_error())? {
        let entry = entry.map_err(|_| deletion_error())?;
        let filename = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = history_id(&filename) else {
            continue;
        };
        if conversation_id.is_some_and(|selected| selected != id) {
            continue;
        }
        regular_file(&entry.path())?;
        files.push(entry.path());
    }
    Ok(files)
}

pub(crate) fn delete(
    connection: &mut Connection,
    home: &Path,
    target: &DeleteTarget,
) -> Result<LibrarySnapshot, LibraryError> {
    if !matches!(target, DeleteTarget::Bot(_)) && !valid_id(target.id()) {
        return Err(LibraryError::missing());
    }
    recover(connection, home)?;
    let sql = match target {
        DeleteTarget::Workspace(_) => Some("SELECT id FROM projects WHERE workspace_id = ?1"),
        DeleteTarget::Project(_) => Some("SELECT id FROM projects WHERE id = ?1"),
        DeleteTarget::Conversation(_) => {
            Some("SELECT COALESCE(journal_project_id,project_id) FROM conversations WHERE id = ?1")
        }
        DeleteTarget::Bot(_) => None,
    };
    let project_ids = if let Some(sql) = sql {
        connection
            .prepare(sql)?
            .query_map([target.id()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![]
    };
    let selected_conversation = match target {
        DeleteTarget::Conversation(id) => Some(id.as_str()),
        DeleteTarget::Bot(_) | DeleteTarget::Project(_) | DeleteTarget::Workspace(_) => None,
    };
    let mut files = vec![];
    for project_id in &project_ids {
        files.extend(files_to_delete(home, project_id, selected_conversation)?);
    }
    let chat_ids = conversation_ids(connection, target)?;
    for id in &chat_ids {
        let storage: String = connection.query_row(
            "SELECT COALESCE(journal_project_id,project_id) FROM conversations WHERE id=?1",
            [&id],
            |row| row.get(0),
        )?;
        if !project_ids.contains(&storage) {
            files.extend(files_to_delete(home, &storage, Some(id))?);
        }
    }
    let mut staged = vec![];
    let bot_ids = owned_bots(connection, target)?;
    let result = (|| {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bot_root = crate::bots::workspace::directory(home);
        if !bot_ids.is_empty() && is_directory(&bot_root)? {
            for id in &bot_ids {
                let original = bot_root.join(crate::bots::workspace::key(id));
                if is_directory(&original)? {
                    files.push(original);
                }
            }
        }
        for original in files {
            let own_directory = original
                .parent()
                .and_then(|path| path.file_name())
                .and_then(|name| name.to_str())
                .is_some_and(|id| project_ids.iter().any(|project| project == id));
            let suffix = if original.parent() == Some(bot_root.as_path()) {
                "bot-deleting"
            } else if matches!(
                target,
                DeleteTarget::Workspace(_) | DeleteTarget::Project(_)
            ) && own_directory
            {
                "project-deleting"
            } else {
                "deleting"
            };
            let pending = original.with_file_name(format!(
                "{}.{suffix}",
                original
                    .file_name()
                    .ok_or_else(deletion_error)?
                    .to_string_lossy()
            ));
            match fs::symlink_metadata(&pending) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(deletion_error()),
            }
            fs::rename(&original, &pending).map_err(|_| deletion_error())?;
            staged.push((original, pending));
        }
        sync_staged_directories(&staged)?;
        for id in &bot_ids {
            tx.execute(
                "DELETE FROM artifacts WHERE project_id=?1 AND private_owner=?2",
                params![companion::GLOBAL_PROJECT_ID, format!("bot:{id}")],
            )?;
        }
        if matches!(target, DeleteTarget::Bot(_) | DeleteTarget::Project(_) | DeleteTarget::Workspace(_)) {
            for id in chat_ids {
                tx.execute("UPDATE navigation_selection SET conversation_id=NULL WHERE conversation_id=?1", [&id])?;
                tx.execute("DELETE FROM conversations WHERE id=?1", [&id])?;
            }
        }
        match target {
            DeleteTarget::Workspace(id) => {
                tx.execute("UPDATE navigation_selection SET workspace_id = NULL, project_id = NULL, conversation_id = NULL WHERE workspace_id = ?1", [id])?;
                tx.execute("DELETE FROM conversations WHERE project_id IN (SELECT id FROM projects WHERE workspace_id = ?1)", [id])?;
                tx.execute("DELETE FROM projects WHERE workspace_id = ?1", [id])?;
                tx.execute("DELETE FROM workspaces WHERE id = ?1", [id])?;
                tx.execute("UPDATE navigation_selection SET workspace_id = (SELECT id FROM workspaces ORDER BY created_at, rowid LIMIT 1) WHERE workspace_id IS NULL", [])?;
            }
            DeleteTarget::Conversation(id) => {
                let group_chat = if crate::bots::migration_completed(&tx)? {
                    tx.query_row(
                        "SELECT g.conversation_id FROM bot_project_chats c JOIN bot_groups g USING (project_id) WHERE c.conversation_id=?1",
                        [id],
                        |row| row.get::<_, Option<String>>(0),
                    ).optional()?.flatten()
                } else {
                    None
                };
                tx.execute("UPDATE navigation_selection SET conversation_id=?2 WHERE conversation_id=?1", params![id, group_chat])?;
                tx.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
            }
            DeleteTarget::Bot(id) => {
                tx.execute("DELETE FROM bots WHERE id = ?1", [id])?;
            }
            DeleteTarget::Project(id) => {
                tx.execute("UPDATE navigation_selection SET project_id = NULL, conversation_id = NULL WHERE project_id = ?1", [id])?;
                tx.execute("DELETE FROM conversations WHERE project_id = ?1", [id])?;
                tx.execute("DELETE FROM projects WHERE id = ?1", [id])?;
            }
        }
        let result = snapshot(&tx)?;
        tx.commit()?;
        Ok(result)
    })();
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            restore(&staged)?;
            return Err(error);
        }
    };
    for (_, pending) in &staged {
        if pending.extension().is_some_and(|suffix| suffix == "bot-deleting") {
            fs::remove_dir_all(pending).map_err(|_| deletion_error())?;
        } else {
            fs::remove_file(pending).map_err(|_| deletion_error())?;
        }
    }
    sync_staged_directories(&staged)?;
    if matches!(
        target,
        DeleteTarget::Workspace(_) | DeleteTarget::Project(_)
    ) {
        // Remove an empty history directory only; unknown files and project source are never traversed.
        for project_id in project_ids {
            let _ = fs::remove_dir(
                crate::data_dir::root(home)
                    .join("sessions")
                    .join(project_id),
            );
        }
    }
    cleanup_context_memory(connection, home)?;
    cleanup_beads_projects(connection, home)?;
    Ok(result)
}
