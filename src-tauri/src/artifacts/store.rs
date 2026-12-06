use super::{error, ArtifactError};
use crate::library::companion::GLOBAL_PROJECT_ID;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

const COLUMNS: &str = "a.id,v.revision,v.title,v.filename,v.mime,length(v.content),v.updated_at";
const CURRENT: &str =
    "v.revision=(SELECT max(revision) FROM artifact_versions WHERE artifact_id=a.id)";
const PAGE: u32 = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    project: String,
    private_owner: String,
}

impl Scope {
    pub(super) fn project(&self) -> Option<&str> {
        (self.project != GLOBAL_PROJECT_ID).then_some(self.project.as_str())
    }

    pub(super) fn bot(&self) -> Option<&str> {
        self.private_owner.strip_prefix("bot:")
    }
}

pub(super) fn scope(db: &Connection, conversation: &str) -> Result<Scope, ArtifactError> {
    let project: String = db
        .query_row(
            "SELECT project_id FROM conversations WHERE id=?1",
            [conversation],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| {
            error(
                "artifact_scope",
                "A conversa deste artefato não está disponível.",
            )
        })?;
    let private_owner = if project != GLOBAL_PROJECT_ID {
        String::new()
    } else {
        let bot_id = if crate::bots::migration_completed(db)? {
            db.query_row(
                "SELECT id FROM bots WHERE conversation_id=?1",
                [conversation],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        } else {
            None
        };
        bot_id.map_or_else(
            || format!("conversation:{conversation}"),
            |id| format!("bot:{id}"),
        )
    };
    Ok(Scope {
        project,
        private_owner,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub(super) id: String,
    pub(super) revision: u32,
    pub(super) title: String,
    pub(super) filename: String,
    pub(super) mime: String,
    pub(super) size: u32,
    pub(super) updated_at: i64,
}

fn entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        revision: row.get(1)?,
        title: row.get(2)?,
        filename: row.get(3)?,
        mime: row.get(4)?,
        size: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub(super) items: Vec<Entry>,
    pub(super) has_more: bool,
}

pub(super) fn list(
    db: &Connection,
    scope: &Scope,
    query: &str,
    page: u32,
) -> Result<Page, ArtifactError> {
    let mut statement = db.prepare(&format!(
        "SELECT {COLUMNS} FROM artifacts a JOIN artifact_versions v ON a.id=v.artifact_id
         WHERE a.project_id=?1 AND a.private_owner=?2 AND {CURRENT}
         AND (instr(lower(v.title),lower(?3))>0 OR instr(lower(v.filename),lower(?3))>0)
         ORDER BY v.updated_at DESC,v.rowid DESC LIMIT ?4 OFFSET ?5"
    ))?;
    let mut items = statement
        .query_map(
            params![
                scope.project,
                scope.private_owner,
                query.trim(),
                PAGE + 1,
                i64::from(page) * i64::from(PAGE)
            ],
            entry,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let has_more = items.len() > PAGE as usize;
    items.truncate(PAGE as usize);
    Ok(Page { items, has_more })
}

fn not_found() -> ArtifactError {
    error(
        "artifact_not_found",
        "O artefato ou a versão não existe nesta biblioteca.",
    )
}

fn select(revision: Option<u32>, extra: &str) -> String {
    let version = if revision.is_some() {
        "v.revision=?4"
    } else {
        CURRENT
    };
    format!(
        "SELECT {COLUMNS}{extra} FROM artifacts a JOIN artifact_versions v ON a.id=v.artifact_id
         WHERE a.project_id=?1 AND a.private_owner=?2 AND a.id=?3 AND {version}"
    )
}

pub(super) fn get(
    db: &Connection,
    scope: &Scope,
    id: &str,
    revision: Option<u32>,
) -> Result<Entry, ArtifactError> {
    let query = select(revision, "");
    let data = if let Some(revision) = revision {
        db.query_row(
            &query,
            params![scope.project, scope.private_owner, id, revision],
            entry,
        )
    } else {
        db.query_row(
            &query,
            params![scope.project, scope.private_owner, id],
            entry,
        )
    };
    data.optional()?.ok_or_else(not_found)
}

pub(super) fn read(
    db: &Connection,
    scope: &Scope,
    id: &str,
    revision: Option<u32>,
) -> Result<(Entry, Vec<u8>), ArtifactError> {
    let query = select(revision, ",v.content");
    let row = |row: &rusqlite::Row<'_>| Ok((entry(row)?, row.get(7)?));
    let data = if let Some(revision) = revision {
        db.query_row(
            &query,
            params![scope.project, scope.private_owner, id, revision],
            row,
        )
    } else {
        db.query_row(&query, params![scope.project, scope.private_owner, id], row)
    };
    data.optional()?.ok_or_else(not_found)
}

pub(super) fn versions(db: &Connection, id: &str) -> Result<Vec<Entry>, ArtifactError> {
    let mut statement = db.prepare(&format!(
        "SELECT {COLUMNS} FROM artifacts a JOIN artifact_versions v ON a.id=v.artifact_id
         WHERE a.id=?1 ORDER BY v.revision DESC"
    ))?;
    let versions = statement
        .query_map([id], entry)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(versions)
}

pub(super) struct Publication {
    pub(super) title: String,
    pub(super) filename: String,
    pub(super) bytes: Vec<u8>,
    pub(super) revision_of: Option<(String, u32)>,
    pub(super) call_key: Option<String>,
}

fn validate_label(value: &str, max: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

pub(super) fn publish(
    db: &mut Connection,
    home: &Path,
    scope: &Scope,
    publication: Publication,
) -> Result<Entry, ArtifactError> {
    let title = publication.title.trim();
    let filename = publication.filename.trim();
    if !validate_label(title, 120) {
        return Err(error(
            "artifact_arguments",
            "Informe um título de até 120 caracteres.",
        ));
    }
    if !validate_label(filename, 160)
        || filename.len() > 240
        || filename.contains(['/', '\\', ':'])
        || matches!(filename, "." | "..")
    {
        return Err(error(
            "artifact_arguments",
            "Informe um nome de arquivo simples, como relatorio.md.",
        ));
    }
    let bytes = publication.bytes;
    if bytes.len() > super::MAX_BYTES {
        return Err(super::too_large());
    }
    let digest = publication.call_key.as_ref().map(|_| {
        let mut digest = Sha256::new();
        digest.update(serde_json::json!([title, filename, publication.revision_of]).to_string());
        digest.update(&bytes);
        format!("{:x}", digest.finalize())
    });
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(key) = &publication.call_key {
        let existing = tx
            .query_row(
                "SELECT artifact_id,revision,call_digest FROM artifact_versions WHERE call_key=?1",
                [key],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((id, revision, original_digest)) = existing {
            if Some(&original_digest) != digest.as_ref() {
                return Err(error(
                    "artifact_conflict",
                    "Esta chamada já publicou conteúdo diferente.",
                ));
            }
            let saved = get(&tx, scope, &id, Some(revision))?;
            if let Some(bot) = scope.bot() {
                crate::bots::workspace::mirror_artifact(home, bot, &id, revision, filename, &bytes)?;
            }
            return Ok(saved);
        }
    }
    let (id, revision) = if let Some((id, expected)) = publication.revision_of {
        let latest = get(&tx, scope, &id, None)?;
        if latest.revision != expected {
            return Err(error(
                "artifact_conflict",
                "O artefato mudou. Leia a versão atual antes de publicar novamente.",
            ));
        }
        let next = expected.checked_add(1).ok_or_else(|| {
            error(
                "artifact_conflict",
                "O artefato atingiu o limite de versões.",
            )
        })?;
        (id, next)
    } else {
        let id = crate::library::new_id().map_err(|_| super::storage())?;
        tx.execute(
            "INSERT INTO artifacts (id,project_id,private_owner) VALUES (?1,?2,?3)",
            params![id, scope.project, scope.private_owner],
        )?;
        (id, 1)
    };
    let mime = super::media_type(filename, &bytes);
    tx.execute(
        "INSERT INTO artifact_versions (artifact_id,revision,title,filename,mime,content,updated_at,call_key,call_digest)
         VALUES (?1,?2,?3,?4,?5,?6,unixepoch(),?7,?8)",
        params![id, revision, title, filename, mime, bytes, publication.call_key, digest],
    )?;
    let saved = get(&tx, scope, &id, Some(revision))?;
    if let Some(bot) = scope.bot() {
        crate::bots::workspace::mirror_artifact(home, bot, &id, revision, filename, &bytes)?;
    }
    tx.commit()?;
    Ok(saved)
}
