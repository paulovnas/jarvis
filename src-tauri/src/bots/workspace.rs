//! Managed working directories for chats outside a project.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;

pub(crate) fn directory(home: &Path) -> PathBuf {
    crate::data_dir::root(home).join("bots")
}

pub(crate) fn key(id: &str) -> String {
    if id == PRIMARY_BOT_ID || library::valid_id(id) {
        return id.to_owned();
    }
    format!("legacy-{:x}", Sha256::digest(id.as_bytes()))
}

pub(crate) fn ensure(home: &Path, id: &str) -> Result<PathBuf, PersistenceError> {
    migration::create_private_directory(&crate::data_dir::root(home))?;
    let base = directory(home);
    migration::create_private_directory(&base)?;
    let root = base.join(key(id));
    migration::create_private_directory(&root)?;
    migration::create_private_directory(&root.join("artifacts"))?;
    Ok(fs::canonicalize(root)?)
}

pub(crate) fn mirror_artifact(
    home: &Path,
    bot: &str,
    id: &str,
    revision: u32,
    filename: &str,
    content: &[u8],
) -> Result<(), PersistenceError> {
    if !library::valid_id(id)
        || filename.contains(['/', '\\', ':'])
        || matches!(filename, "" | "." | "..")
    {
        return Err(error("O caminho do artefato não é válido."));
    }
    let root = ensure(home, bot)?.join("artifacts").join(id);
    migration::create_private_directory(&root)?;
    let version = root.join(revision.to_string());
    migration::create_private_directory(&version)?;
    let mut temp = tempfile::NamedTempFile::new_in(&version)?;
    temp.write_all(content)?;
    temp.as_file().sync_all()?;
    temp.persist(version.join(filename))
        .map_err(|cause| cause.error)?;
    Ok(())
}

pub(super) fn ensure_profile(
    db: &Connection,
    home: &Path,
    id: &str,
) -> Result<(), PersistenceError> {
    if db.query_row(
        "SELECT scope_project_id IS NULL FROM bots WHERE id=?1",
        [id],
        |row| row.get::<_, bool>(0),
    )? {
        ensure(home, id)?;
    }
    Ok(())
}

pub(super) fn ensure_all(db: &Connection, home: &Path) -> Result<(), PersistenceError> {
    if migration::completed(db)? {
        let mut query = db.prepare("SELECT id FROM bots WHERE scope_project_id IS NULL")?;
        for id in query.query_map([], |row| row.get::<_, String>(0))? {
            ensure_library(db, home, &id?)?;
        }
    }
    Ok(())
}

fn ensure_library(db: &Connection, home: &Path, bot: &str) -> Result<PathBuf, PersistenceError> {
    let root = ensure(home, bot)?;
    let artifacts = root.join("artifacts");
    let marker = artifacts.join(".library-imported");
    if fs::symlink_metadata(&marker)
        .is_ok_and(|metadata| metadata.is_file() && !metadata.is_symlink())
    {
        return Ok(root);
    }
    let mut query = db.prepare(
        "SELECT a.id,v.revision,v.filename,v.content FROM artifacts a
         JOIN artifact_versions v ON v.artifact_id=a.id
         WHERE a.project_id=?1 AND a.private_owner=?2",
    )?;
    let mut rows = query.query(params![GLOBAL_PROJECT_ID, format!("bot:{bot}")])?;
    while let Some(row) = rows.next()? {
        let (id, revision, filename, content) = (
            row.get::<_, String>(0)?,
            row.get(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Vec<u8>>(3)?,
        );
        mirror_artifact(home, bot, &id, revision, &filename, &content)?;
    }
    tempfile::NamedTempFile::new_in(&artifacts)?
        .persist(marker)
        .map_err(|cause| cause.error)?;
    Ok(root)
}

pub(crate) fn direct(
    db: &Connection,
    home: &Path,
    conversation: &str,
) -> Result<Option<PathBuf>, PersistenceError> {
    if !migration::completed(db)? {
        return Ok(None);
    }
    db.query_row(
        "SELECT id, scope_project_id FROM bots WHERE conversation_id=?1",
        [conversation],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
    )
    .optional()?
    .map(|(id, project)| {
        if project.is_some() {
            Err(error(
                "Este bot pertence a um grupo. Abra a conversa dentro do projeto.",
            ))
        } else {
            ensure_library(db, home, &id)
        }
    })
    .transpose()
}
