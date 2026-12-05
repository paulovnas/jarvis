//! Native bot profiles and groups backed by the existing project library.
pub(crate) mod creation;
mod migration;
pub(crate) mod navigation;
#[cfg(test)]
mod tests;
pub(crate) use migration::completed as migration_completed;

use crate::{
    agent::{
        workflow::{catalog::Capability, settings::ModelChoice},
        AgentState,
    },
    library::{self, companion::GLOBAL_PROJECT_ID, companion::GLOBAL_WORKSPACE_ID},
    persistence::{AppState, PersistenceError},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{collections::HashSet, fs, path::Path};
use tauri::{AppHandle, Emitter, Manager, State};

pub(crate) const PRIMARY_BOT_ID: &str = "jarvito";
pub(crate) const MAX_DOCUMENT: usize = 16 * 1024;
const PROFILE_COLUMNS: &str =
    "id,name,description,instructions,soul,memory,model,shape,color,eyes,section_id,conversation_id,tool_scope";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BotAppearance {
    shape: String,
    color: String,
    eyes: String,
}

impl Default for BotAppearance {
    fn default() -> Self {
        Self {
            shape: "round".into(),
            color: "cyan".into(),
            eyes: "round".into(),
        }
    }
}

impl BotAppearance {
    fn validate(&self) -> Result<(), PersistenceError> {
        let hex_color = self
            .color
            .strip_prefix('#')
            .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
        if matches!(
            self.shape.as_str(),
            "round"
                | "square"
                | "diamond"
                | "triangle"
                | "hexagon"
                | "star"
                | "moon"
                | "cloud"
                | "drop"
                | "flame"
                | "pebble"
                | "seed"
                | "petal"
                | "comet"
        ) && matches!(
            self.eyes.as_str(),
            "round" | "wide" | "sleepy" | "smiling" | "focused"
        ) && (hex_color
            || matches!(
                self.color.as_str(),
                "blue" | "green" | "cyan" | "yellow" | "purple" | "red" | "neutral"
            ))
        {
            Ok(())
        } else {
            Err(error("Escolha uma aparência válida para o bot."))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BotToolScope {
    pub capability: Capability,
    pub denied_tools: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BotProfile {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub soul: String,
    pub memory: String,
    pub model: Option<ModelChoice>,
    pub appearance: BotAppearance,
    pub section_id: Option<String>,
    pub conversation_id: Option<String>,
    pub is_default: bool,
    #[serde(skip)]
    pub tool_scope: Option<BotToolScope>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct BotGroup {
    id: String,
    workspace_id: String,
    name: String,
    #[serde(serialize_with = "library::serialize_display_path")]
    path: String,
    icon: String,
    color: String,
    section_id: Option<String>,
    admin_bot_id: String,
    member_bot_ids: Vec<String>,
    conversation_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct BotSection {
    id: String,
    name: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MigrationStatus {
    Pending,
    Completed,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotsSnapshot {
    migration: MigrationStatus,
    bots: Vec<BotProfile>,
    groups: Vec<BotGroup>,
    sections: Vec<BotSection>,
    order: Vec<BotChatTarget>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveBotInput {
    id: Option<String>,
    name: String,
    description: String,
    instructions: String,
    soul: Option<String>,
    memory: Option<String>,
    model: Option<ModelChoice>,
    appearance: BotAppearance,
    section_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveBotGroupInput {
    id: Option<String>,
    workspace_id: Option<String>,
    path: Option<String>,
    name: String,
    admin_bot_id: String,
    member_bot_ids: Vec<String>,
    section_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveBotSectionInput {
    id: Option<String>,
    name: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum BotChatTarget {
    Bot(String),
    Group(String),
}

#[derive(Debug)]
pub(crate) enum ConversationRoute {
    Direct(Box<BotProfile>),
    Group {
        admin_bot_id: String,
        members: Vec<BotProfile>,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum SelfDocument {
    Soul,
    Memory,
}

fn error(message: impl Into<String>) -> PersistenceError {
    PersistenceError::new(message)
}

fn library_error(cause: library::LibraryError) -> PersistenceError {
    error(cause.message())
}

fn missing() -> PersistenceError {
    error("O item selecionado não existe mais. Atualize a lista de bots e grupos.")
}

fn label(value: &str) -> Result<&str, PersistenceError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        return Err(error(
            "Informe um nome de até 120 caracteres, sem quebras de linha.",
        ));
    }
    Ok(value)
}

fn validate_document(value: &str, max: usize) -> Result<(), PersistenceError> {
    if value.len() > max || value.contains('\0') {
        return Err(error(format!("O texto precisa ter até {max} bytes.")));
    }
    Ok(())
}

fn parse_json_column<T: DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|source| serde_json::from_str(&source))
        .transpose()
        .map_err(|cause| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(cause),
            )
        })
}

fn profile_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BotProfile> {
    let id: String = row.get(0)?;
    Ok(BotProfile {
        is_default: id == PRIMARY_BOT_ID,
        id,
        name: row.get(1)?,
        description: row.get(2)?,
        instructions: row.get(3)?,
        soul: row.get(4)?,
        memory: row.get(5)?,
        model: parse_json_column(row, 6)?,
        appearance: BotAppearance {
            shape: row.get(7)?,
            color: row.get(8)?,
            eyes: row.get(9)?,
        },
        section_id: row.get(10)?,
        conversation_id: row.get(11)?,
        tool_scope: parse_json_column(row, 12)?,
    })
}

fn section_exists(db: &Connection, section_id: Option<&str>) -> Result<(), PersistenceError> {
    if let Some(id) = section_id {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_sections WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(missing());
        }
    }
    Ok(())
}

fn snapshot(db: &Connection) -> Result<BotsSnapshot, PersistenceError> {
    if !migration::completed(db)? {
        return Ok(BotsSnapshot {
            migration: MigrationStatus::Pending,
            bots: vec![],
            groups: vec![],
            sections: vec![],
            order: vec![],
        });
    }
    let mut bot_query = db.prepare(&format!(
        "SELECT {PROFILE_COLUMNS} FROM bots ORDER BY id<>?1,name COLLATE NOCASE,id"
    ))?;
    let bots = bot_query
        .query_map([PRIMARY_BOT_ID], profile_row)?
        .collect::<Result<_, _>>()?;
    let mut group_query = db.prepare(
        "SELECT p.id,p.workspace_id,p.name,p.path,p.icon,p.color,g.section_id,g.admin_bot_id,g.conversation_id
         FROM bot_groups g JOIN projects p ON p.id=g.project_id ORDER BY p.name COLLATE NOCASE,p.id",
    )?;
    let mut groups = group_query
        .query_map([], |row| {
            Ok(BotGroup {
                id: row.get(0)?,
                workspace_id: row.get(1)?,
                name: row.get(2)?,
                path: row.get(3)?,
                icon: row.get(4)?,
                color: row.get(5)?,
                section_id: row.get(6)?,
                admin_bot_id: row.get(7)?,
                conversation_id: row.get(8)?,
                member_bot_ids: vec![],
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut membership = db.prepare(
        "SELECT bot_id FROM bot_group_members WHERE project_id=?1 ORDER BY position,bot_id",
    )?;
    for group in &mut groups {
        group.member_bot_ids = membership
            .query_map([&group.id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
    }
    let sections = db
        .prepare(
            "SELECT s.id,s.name FROM bot_sections s
            LEFT JOIN bot_sidebar_section_order o ON o.section_id=s.id
            ORDER BY o.position IS NULL,o.position,s.rowid",
        )?
        .query_map([], |row| {
            Ok(BotSection {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(BotsSnapshot {
        migration: MigrationStatus::Completed,
        bots,
        groups,
        sections,
        order: navigation::order(db)?,
    })
}

pub(crate) fn conversation_route(
    db: &Connection,
    conversation_id: &str,
) -> Result<Option<ConversationRoute>, PersistenceError> {
    if !migration::completed(db)? {
        return Ok(None);
    }
    let direct = db
        .query_row(
            &format!("SELECT {PROFILE_COLUMNS} FROM bots WHERE conversation_id=?1"),
            [conversation_id],
            profile_row,
        )
        .optional()?;
    if let Some(bot) = direct {
        return Ok(Some(ConversationRoute::Direct(Box::new(bot))));
    }
    let group = db
        .query_row(
            "SELECT project_id,admin_bot_id FROM bot_groups WHERE conversation_id=?1",
            [conversation_id],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((project_id, admin_bot_id)) = group else {
        return Ok(None);
    };
    let members = db
        .prepare(&format!(
            "SELECT {PROFILE_COLUMNS} FROM bots WHERE id IN
                (SELECT bot_id FROM bot_group_members WHERE project_id=?1)
             ORDER BY (SELECT position FROM bot_group_members WHERE project_id=?1 AND bot_id=bots.id)"
        ))?
        .query_map([project_id], profile_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(ConversationRoute::Group {
        admin_bot_id,
        members,
    }))
}

pub(crate) fn update_self(
    db: &Connection,
    acting_bot_id: &str,
    kind: SelfDocument,
    content: &str,
) -> Result<(), PersistenceError> {
    migration::require_completed(db)?;
    validate_document(content, MAX_DOCUMENT)?;
    let sql = match kind {
        SelfDocument::Soul => "UPDATE bots SET soul=?2 WHERE id=?1",
        SelfDocument::Memory => "UPDATE bots SET memory=?2 WHERE id=?1",
    };
    if db.execute(sql, params![acting_bot_id, content])? != 1 {
        return Err(missing());
    }
    Ok(())
}

pub(crate) fn bind_primary_conversation(db: &Connection, id: &str) -> Result<(), PersistenceError> {
    if migration_completed(db)? {
        db.execute(
            "UPDATE bots SET conversation_id=?2 WHERE id=?1 AND conversation_id IS NULL",
            params![PRIMARY_BOT_ID, id],
        )?;
    }
    Ok(())
}

pub(crate) fn bot_deletion_chat(
    db: &Connection,
    bot_id: &str,
) -> Result<Option<String>, library::LibraryError> {
    migration::require_completed(db)?;
    if bot_id == PRIMARY_BOT_ID {
        return Err(library::LibraryError::new(
            "primary_bot",
            "O Jarvito é o bot principal e não pode ser excluído.",
        ));
    }
    let conversation_id = db
        .query_row(
            "SELECT conversation_id FROM bots WHERE id=?1",
            [bot_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| library::LibraryError::new("bot_missing", "O bot já foi excluído."))?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_group_members WHERE bot_id=?1)",
        [bot_id],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(library::LibraryError::new(
            "bot_in_groups",
            "Remova o bot dos grupos antes de excluí-lo.",
        ));
    }
    Ok(conversation_id)
}

fn save_profile(db: &mut Connection, bot: SaveBotInput) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let name = label(&bot.name)?;
    validate_document(&bot.description, 2 * 1024)?;
    validate_document(&bot.instructions, MAX_DOCUMENT)?;
    for content in bot.soul.iter().chain(bot.memory.iter()) {
        validate_document(content, MAX_DOCUMENT)?;
    }
    bot.appearance.validate()?;
    let model = encode_model(bot.model.as_ref())?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let initial_section = if bot.id.is_none() {
        bot.section_id.as_deref()
    } else {
        None
    };
    section_exists(&tx, initial_section)?;
    let current_name = bot
        .id
        .as_ref()
        .map(|id| {
            tx.query_row("SELECT name FROM bots WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .ok_or_else(missing)
        })
        .transpose()?;
    if current_name.as_deref() != Some(name) {
        require_available_name(&tx, name, bot.id.as_deref())?;
    }
    let id = match bot.id {
        Some(id) => id,
        None => library::new_id().map_err(library_error)?,
    };
    tx.execute(
        "INSERT INTO bots(id,name,description,instructions,soul,memory,model,shape,color,eyes,section_id)
         VALUES(?1,?2,?3,?4,COALESCE(?5,''),COALESCE(?6,''),?7,?8,?9,?10,?11)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,description=excluded.description,
         instructions=excluded.instructions,soul=COALESCE(?5,soul),memory=COALESCE(?6,memory),
         model=excluded.model,shape=excluded.shape,color=excluded.color,eyes=excluded.eyes",
        params![
            id, name, bot.description, bot.instructions, bot.soul, bot.memory, model,
            bot.appearance.shape, bot.appearance.color, bot.appearance.eyes, initial_section,
        ],
    )?;
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn require_available_name(
    db: &Connection,
    name: &str,
    except: Option<&str>,
) -> Result<(), PersistenceError> {
    let name_key = name.to_lowercase();
    let mut names = db.prepare("SELECT name FROM bots WHERE id<>COALESCE(?1,'')")?;
    let taken = names
        .query_map([except], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .any(|other| other.to_lowercase() == name_key);
    if taken {
        return Err(error("Já existe um bot com esse nome."));
    }
    Ok(())
}

fn encode_model(model: Option<&ModelChoice>) -> Result<Option<String>, PersistenceError> {
    if let Some(model) = model {
        model
            .validate_shape()
            .map_err(|cause| error(cause.message()))?;
    }
    model
        .map(serde_json::to_string)
        .transpose()
        .map_err(|cause| error(format!("Não foi possível salvar o modelo do bot: {cause}")))
}

fn update_model(
    db: &mut Connection,
    bot_id: &str,
    model: Option<&ModelChoice>,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let model = encode_model(model)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE bots SET model=?2 WHERE id=?1",
        params![bot_id, model],
    )? != 1
    {
        return Err(missing());
    }
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn save_group(
    db: &mut Connection,
    home: &Path,
    mut group: SaveBotGroupInput,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let name = label(&group.name)?;
    let creating = group.id.is_none();
    if creating && !group.member_bot_ids.iter().any(|id| id == PRIMARY_BOT_ID) {
        group.member_bot_ids.insert(0, PRIMARY_BOT_ID.into());
    }
    let names: HashSet<_> = group.member_bot_ids.iter().collect();
    if !names.contains(&group.admin_bot_id) || names.len() != group.member_bot_ids.len() {
        return Err(error(
            "Escolha membros distintos e defina um deles como administrador.",
        ));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if creating {
        section_exists(&tx, group.section_id.as_deref())?;
    }
    for id in &group.member_bot_ids {
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(missing());
        }
    }
    let id = match group.id {
        Some(id) => id,
        None => library::new_id().map_err(library_error)?,
    };
    let mut created_dir = None;
    let result = (|| {
        if creating {
            let workspace = group_workspace(&tx, group.workspace_id.as_deref())?;
            let folder = if let Some(path) = group.path {
                let directory = Path::new(&path);
                if !directory.is_absolute() {
                    return Err(error("Escolha uma pasta local para o grupo."));
                }
                library::canonical_directory(directory).map_err(library_error)?
            } else {
                let base = crate::data_dir::root(home).join("bot-groups");
                migration::create_private_directory(&base)?;
                let folder = base.join(&id);
                migration::create_private_directory(&folder)?;
                created_dir = Some(folder.clone());
                library::canonical_directory(&folder).map_err(library_error)?
            };
            let folder = folder
                .to_str()
                .ok_or_else(|| error("O caminho da pasta contém caracteres não compatíveis."))?;
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE path=?1 AND id<>?2)",
                params![folder, GLOBAL_PROJECT_ID],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(error("Esta pasta já pertence a um grupo."));
            }
            tx.execute(
                "INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,?2,?3,?4)",
                params![id, workspace, name, folder],
            )?;
        } else if tx.execute(
            "UPDATE projects SET name=?2 WHERE id=?1 AND EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1)",
            params![id, name],
        )? != 1 {
            return Err(missing());
        }
        tx.execute(
            "UPDATE bot_groups SET admin_bot_id=?2,
             section_id=CASE WHEN ?3 THEN ?4 ELSE section_id END WHERE project_id=?1",
            params![id, group.admin_bot_id, creating, group.section_id],
        )?;
        tx.execute("DELETE FROM bot_group_members WHERE project_id=?1", [&id])?;
        for (position, bot_id) in (0_i64..).zip(&group.member_bot_ids) {
            tx.execute(
                "INSERT INTO bot_group_members(project_id,bot_id,position) VALUES(?1,?2,?3)",
                params![id, bot_id, position],
            )?;
        }
        let result = snapshot(&tx)?;
        tx.commit()?;
        Ok(result)
    })();
    if result.is_err() {
        if let Some(path) = created_dir {
            let _ = fs::remove_dir(path);
        }
    }
    result
}

fn group_workspace(db: &Connection, requested: Option<&str>) -> Result<String, PersistenceError> {
    if let Some(id) = requested {
        if id == GLOBAL_WORKSPACE_ID
            || !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(missing());
        }
        return Ok(id.into());
    }
    let existing = db
        .query_row(
            "SELECT id FROM workspaces WHERE id<>?1 ORDER BY
             id<>(SELECT workspace_id FROM navigation_selection WHERE id=1),created_at,rowid LIMIT 1",
            [GLOBAL_WORKSPACE_ID],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = library::new_id().map_err(library_error)?;
    db.execute(
        "INSERT INTO workspaces(id,name) VALUES(?1,'Pessoal')",
        [&id],
    )?;
    Ok(id)
}

fn save_section(
    db: &mut Connection,
    section: SaveBotSectionInput,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let name = label(&section.name)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(id) = section.id {
        if tx.execute(
            "UPDATE bot_sections SET name=?2 WHERE id=?1",
            params![id, name],
        )? != 1
        {
            return Err(missing());
        }
    } else {
        let id = library::new_id().map_err(library_error)?;
        tx.execute(
            "INSERT INTO bot_sections(id,name) VALUES(?1,?2)",
            params![id, name],
        )?;
    }
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn open_conversation(
    db: &mut Connection,
    home: &Path,
    target: BotChatTarget,
) -> Result<String, PersistenceError> {
    migration::require_completed(db)?;
    if matches!(&target, BotChatTarget::Bot(id) if id == PRIMARY_BOT_ID) {
        library::companion::ensure_global(db, home).map_err(library_error)?;
    }
    let (id, project_id, read, attach) = match &target {
        BotChatTarget::Bot(id) => (
            id,
            GLOBAL_PROJECT_ID,
            "SELECT conversation_id FROM bots WHERE id=?1",
            "UPDATE bots SET conversation_id=?2 WHERE id=?1",
        ),
        BotChatTarget::Group(id) => (
            id,
            id.as_str(),
            "SELECT conversation_id FROM bot_groups WHERE project_id=?1",
            "UPDATE bot_groups SET conversation_id=?2 WHERE project_id=?1",
        ),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored = tx
        .query_row(read, [id], |row| row.get::<_, Option<String>>(0))
        .optional()?
        .ok_or_else(missing)?;
    if let Some(existing) = stored {
        return Ok(existing);
    }
    let (conversation, path) =
        library::create_bot_conversation(&tx, home, project_id).map_err(library_error)?;
    if let Err(cause) = tx
        .execute(attach, params![id, conversation])
        .and_then(|_| tx.commit())
    {
        let _ = fs::remove_file(path);
        return Err(cause.into());
    }
    Ok(conversation)
}

async fn run<T: Send + 'static>(
    app: &AppHandle,
    state: AppState,
    operation: impl FnOnce(&mut Connection, &Path) -> Result<T, PersistenceError> + Send + 'static,
) -> Result<T, PersistenceError> {
    let home = app
        .path()
        .home_dir()
        .map_err(|_| error("Não foi possível localizar a pasta de dados do Jarvis."))?;
    tauri::async_runtime::spawn_blocking(move || {
        state.with_connection(&home, |db| operation(db, &home))
    })
    .await
    .map_err(|_| error("Não foi possível concluir a operação. Tente novamente."))?
}

#[tauri::command]
pub async fn get_bots_snapshot(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BotsSnapshot, PersistenceError> {
    run(&app, state.inner().clone(), |db, _| snapshot(db)).await
}

#[tauri::command]
pub async fn migrate_bots(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BotsSnapshot, PersistenceError> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|_| error("Não foi possível localizar o armazenamento das abas do navegador."))?;
    let result = run(&app, state.inner().clone(), move |db, home| {
        migration::migrate(db, home, Some(&directory))?;
        snapshot(db)
    })
    .await?;
    crate::activate_bot_services(&app).map_err(error)?;
    Ok(result)
}

#[tauri::command]
pub async fn save_bot(
    app: AppHandle,
    state: State<'_, AppState>,
    bot: SaveBotInput,
) -> Result<BotsSnapshot, PersistenceError> {
    run(&app, state.inner().clone(), |db, _| save_profile(db, bot)).await
}

#[tauri::command]
pub async fn save_bot_model(
    app: AppHandle,
    state: State<'_, AppState>,
    bot_id: String,
    model: Option<ModelChoice>,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), move |db, _| {
        update_model(db, &bot_id, model.as_ref())
    })
    .await?;
    let _ = app.emit("bots:changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn save_bot_group(
    app: AppHandle,
    state: State<'_, AppState>,
    group: SaveBotGroupInput,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), |db, home| {
        save_group(db, home, group)
    })
    .await?;
    let _ = app.emit("library:changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn save_bot_section(
    app: AppHandle,
    state: State<'_, AppState>,
    section: SaveBotSectionInput,
) -> Result<BotsSnapshot, PersistenceError> {
    run(&app, state.inner().clone(), |db, _| {
        save_section(db, section)
    })
    .await
}

#[tauri::command]
pub async fn delete_bot_section(
    app: AppHandle,
    state: State<'_, AppState>,
    section_id: String,
) -> Result<BotsSnapshot, PersistenceError> {
    let result = run(&app, state.inner().clone(), move |db, _| {
        navigation::delete_section(db, &section_id)
    })
    .await?;
    let _ = app.emit("bots:changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn delete_bot(
    app: AppHandle,
    state: State<'_, AppState>,
    agent: State<'_, AgentState>,
    bot_id: String,
) -> Result<BotsSnapshot, PersistenceError> {
    library::delete_library_item(
        app.clone(),
        state.clone(),
        agent,
        library::deletion::DeleteTarget::Bot(bot_id),
        true,
    )
    .await
    .map_err(library_error)?;
    run(&app, state.inner().clone(), |db, _| snapshot(db)).await
}

#[tauri::command]
pub async fn open_bot_conversation(
    app: AppHandle,
    state: State<'_, AppState>,
    target: BotChatTarget,
) -> Result<String, PersistenceError> {
    run(&app, state.inner().clone(), |db, home| {
        open_conversation(db, home, target)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DockRoster {
    bots: Vec<DockBot>,
    groups: Vec<DockGroup>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DockBot {
    id: String,
    name: String,
    appearance: BotAppearance,
    conversation_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DockGroup {
    id: String,
    name: String,
    conversation_id: Option<String>,
    admin_bot_id: String,
    member_bot_ids: Vec<String>,
}

#[tauri::command]
pub(crate) async fn get_companion_roster(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DockRoster, PersistenceError> {
    run(&app, state.inner().clone(), |db, _| {
        let roster = snapshot(db)?;
        Ok(DockRoster {
            bots: roster
                .bots
                .into_iter()
                .map(|bot| DockBot {
                    id: bot.id,
                    name: bot.name,
                    appearance: bot.appearance,
                    conversation_id: bot.conversation_id,
                })
                .collect(),
            groups: roster
                .groups
                .into_iter()
                .map(|group| DockGroup {
                    id: group.id,
                    name: group.name,
                    conversation_id: group.conversation_id,
                    admin_bot_id: group.admin_bot_id,
                    member_bot_ids: group.member_bot_ids,
                })
                .collect(),
        })
    })
    .await
}
