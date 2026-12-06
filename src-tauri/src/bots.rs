//! Native bot profiles and groups backed by the existing project library.
pub(crate) mod creation;
pub(crate) mod management;
mod migration;
pub(crate) mod navigation;
pub(crate) mod workspace;
#[cfg(test)]
mod tests;
pub(crate) use migration::completed as migration_completed;
pub(crate) use migration::update_primary_identity;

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
pub(crate) const PRIMARY_BOT_NAME: &str = "Muti";
pub(crate) const MAX_DOCUMENT: usize = 16 * 1024;
const MAX_LABEL_LENGTH: usize = 120;
const PROFILE_COLUMNS: &str =
    "id,name,description,instructions,soul,memory,model,shape,color,eyes,section_id,conversation_id,tool_scope,computer_use_enabled,subagents,scope_project_id";

pub(crate) const MAX_PARALLEL_SUBAGENTS: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SubagentSettings {
    pub enabled: bool,
    pub max_parallel: u8,
    pub models: Vec<ModelChoice>,
}

impl Default for SubagentSettings {
    fn default() -> Self {
        Self { enabled: false, max_parallel: 2, models: vec![] }
    }
}

impl SubagentSettings {
    fn validate(&self) -> Result<(), PersistenceError> {
        if !(1..=MAX_PARALLEL_SUBAGENTS).contains(&self.max_parallel) {
            return Err(error("Escolha um limite de 1 a 4 subagentes simultâneos."));
        }
        if self.enabled && self.models.is_empty() {
            return Err(error("Adicione pelo menos um modelo para os subagentes."));
        }
        for (index, model) in self.models.iter().enumerate() {
            model.validate_shape().map_err(|cause| error(cause.message()))?;
            if model.fallback.is_some() || self.models[..index].contains(model) {
                return Err(error("Escolha combinações distintas de modelo e raciocínio para os subagentes."));
            }
        }
        Ok(())
    }
}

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
                "accent" | "blue" | "green" | "cyan" | "yellow" | "purple" | "red" | "neutral"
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScopeInput {
    Global,
    Group {
        #[serde(rename = "projectId")]
        project_id: String,
    },
}

impl ScopeInput {
    fn project(&self) -> Option<&str> {
        match self {
            Self::Global => None,
            Self::Group { project_id } => Some(project_id),
        }
    }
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
    pub computer_use_enabled: bool,
    pub subagents: SubagentSettings,
    pub scope_project_id: Option<String>,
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
    bot_chats: Vec<ProjectBotChat>,
    welcome: Option<GroupWelcome>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupWelcome {
    bot_id: String,
    bot_name: String,
    created_at: u64,
    recipient_name: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectBotChat {
    bot_id: String,
    conversation_id: String,
    open: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct BotSection {
    id: String,
    name: String,
    collapsed: bool,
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
    computer_use_enabled: Option<bool>,
    subagents: Option<SubagentSettings>,
    scope: Option<ScopeInput>,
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
    #[serde(default)]
    import_bot_ids: Vec<String>,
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
    if value.is_empty() || value.chars().count() > MAX_LABEL_LENGTH || value.chars().any(char::is_control) {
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
        computer_use_enabled: row.get(13)?,
        subagents: parse_json_column(row, 14)?.unwrap_or_default(),
        scope_project_id: row.get(15)?,
    })
}

pub(crate) fn ensure_schema(db: &Connection) -> Result<(), PersistenceError> {
    db.execute_batch(include_str!("bots/schema.sql"))?;
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bots') WHERE name='computer_use_enabled')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        db.execute_batch(
            "ALTER TABLE bots ADD COLUMN computer_use_enabled INTEGER NOT NULL DEFAULT 0
             CHECK (computer_use_enabled IN (0, 1))",
        )?;
    }
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bots') WHERE name='subagents')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        db.execute_batch("ALTER TABLE bots ADD COLUMN subagents TEXT CHECK (subagents IS NULL OR json_valid(subagents))")?;
    }
    for (table, column, definition) in [
        ("bots", "scope_project_id", "TEXT REFERENCES projects(id) ON DELETE CASCADE"),
        ("bot_sections", "collapsed", "INTEGER NOT NULL DEFAULT 0 CHECK (collapsed IN (0, 1))"),
        ("bot_groups", "welcome", "TEXT CHECK (welcome IS NULL OR json_valid(welcome))"),
    ] {
        let exists = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
            params![table, column],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"))?;
        }
    }
    navigation::ensure_schema(db)
}

pub(crate) fn computer_use_enabled(db: &Connection, id: &str) -> Result<bool, PersistenceError> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND computer_use_enabled=1)",
        [id],
        |row| row.get(0),
    )?)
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
        "SELECT p.id,p.workspace_id,p.name,p.path,p.icon,p.color,g.section_id,g.admin_bot_id,g.conversation_id,g.welcome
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
                welcome: parse_json_column(row, 9)?,
                member_bot_ids: vec![],
                bot_chats: vec![],
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut membership = db.prepare(
        "SELECT bot_id FROM bot_group_members WHERE project_id=?1 ORDER BY position,bot_id",
    )?;
    let mut bot_chats = db.prepare(
        "SELECT bot_id,conversation_id,open FROM bot_project_chats WHERE project_id=?1 ORDER BY rowid",
    )?;
    for group in &mut groups {
        group.member_bot_ids = membership
            .query_map([&group.id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        group.bot_chats = bot_chats
            .query_map([&group.id], |row| {
                Ok(ProjectBotChat {
                    bot_id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    open: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
    }
    let sections = db
        .prepare(
            "SELECT s.id,s.name,s.collapsed FROM bot_sections s
            LEFT JOIN bot_sidebar_section_order o ON o.section_id=s.id
            ORDER BY o.position IS NULL,o.position,s.rowid",
        )?
        .query_map([], |row| {
            Ok(BotSection {
                id: row.get(0)?,
                name: row.get(1)?,
                collapsed: row.get(2)?,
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
            &format!(
                "SELECT {PROFILE_COLUMNS} FROM bots WHERE (conversation_id=?1 AND scope_project_id IS NULL) OR id=(
                 SELECT bot_id FROM bot_project_chats WHERE conversation_id=?1)"
            ),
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

pub(crate) fn bot_deletion_chats(
    db: &Connection,
    bot_id: &str,
) -> Result<Vec<String>, library::LibraryError> {
    migration::require_completed(db)?;
    if bot_id == PRIMARY_BOT_ID {
        return Err(library::LibraryError::new(
            "primary_bot",
            "O bot principal não pode ser excluído.",
        ));
    }
    let conversation_id: Option<String> = db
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
    let mut chats: Vec<_> = conversation_id.into_iter().collect();
    chats.extend(
        db.prepare("SELECT conversation_id FROM bot_project_chats WHERE bot_id=?1")?
            .query_map([bot_id], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?,
    );
    Ok(chats)
}

fn save_profile(db: &mut Connection, home: &Path, bot: SaveBotInput) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = write_profile(&tx, bot)?;
    workspace::ensure_profile(&tx, home, &id)?;
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn write_profile(db: &Connection, bot: SaveBotInput) -> Result<String, PersistenceError> {
    let name = label(&bot.name)?;
    validate_document(&bot.description, 2 * 1024)?;
    validate_document(&bot.instructions, MAX_DOCUMENT)?;
    for content in bot.soul.iter().chain(bot.memory.iter()) {
        validate_document(content, MAX_DOCUMENT)?;
    }
    bot.appearance.validate()?;
    let model = encode_model(bot.model.as_ref())?;
    let subagents = bot.subagents.as_ref().map(|settings| {
        settings.validate()?;
        serde_json::to_string(settings).map_err(|_| error("Não foi possível salvar os subagentes do bot."))
    }).transpose()?;
    let initial_section = if bot.id.is_none() {
        bot.section_id.as_deref()
    } else {
        None
    };
    section_exists(db, initial_section)?;
    let current = bot
        .id
        .as_ref()
        .map(|id| {
            db.query_row("SELECT name,scope_project_id FROM bots WHERE id=?1", [id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .optional()?
            .ok_or_else(missing)
        })
        .transpose()?;
    let current_scope = current.as_ref().and_then(|(_, scope)| scope.as_deref());
    let scope = bot.scope.as_ref().map_or(current_scope, ScopeInput::project);
    if current.as_ref().is_none_or(|(previous, _)| previous != name || current_scope != scope) {
        require_available_name(db, name, bot.id.as_deref(), scope)?;
    }
    let id = match bot.id {
        Some(id) => id,
        None => library::new_id().map_err(library_error)?,
    };
    if let Some(project) = scope {
        if id == PRIMARY_BOT_ID {
            return Err(error("O bot principal precisa permanecer no escopo global."));
        }
        require_group(db, project)?;
        if let Some((previous_name, _)) = current.as_ref().filter(|_| current_scope != scope) {
            retain_other_group_profiles(db, &id, previous_name, project)?;
        }
    }
    db.execute(
        "INSERT INTO bots(id,name,description,instructions,soul,memory,model,shape,color,eyes,section_id,computer_use_enabled,subagents,scope_project_id)
         VALUES(?1,?2,?3,?4,COALESCE(?5,''),COALESCE(?6,''),?7,?8,?9,?10,?11,COALESCE(?12,0),?13,?14)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,description=excluded.description,
         instructions=excluded.instructions,soul=COALESCE(?5,soul),memory=COALESCE(?6,memory),
         model=excluded.model,shape=excluded.shape,color=excluded.color,eyes=excluded.eyes,
         computer_use_enabled=COALESCE(?12,computer_use_enabled),subagents=COALESCE(?13,subagents),scope_project_id=?14",
        params![
            id, name, bot.description, bot.instructions, bot.soul, bot.memory, model,
            bot.appearance.shape, bot.appearance.color, bot.appearance.eyes, initial_section, bot.computer_use_enabled, subagents, scope,
        ],
    )?;
    if let Some(project) = scope.filter(|_| current.is_none() || current_scope != scope) {
        add_member_row(db, project, &id)?;
    }
    Ok(id)
}

fn require_available_name(
    db: &Connection,
    name: &str,
    except: Option<&str>,
    scope: Option<&str>,
) -> Result<(), PersistenceError> {
    if bot_name_keys(db, except, scope)?.contains(&name.to_lowercase()) {
        return Err(error("Já existe um bot com esse nome."));
    }
    Ok(())
}

fn bot_name_keys(
    db: &Connection,
    except: Option<&str>,
    project: Option<&str>,
) -> Result<HashSet<String>, PersistenceError> {
    let mut query = db.prepare(
        "SELECT name FROM bots WHERE id<>COALESCE(?1,'') AND scope_project_id IS ?2",
    )?;
    let names = query
        .query_map(params![except, project], |row| {
            row.get::<_, String>(0).map(|name| name.to_lowercase())
        })?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

fn require_group(db: &Connection, project: &str) -> Result<(), PersistenceError> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1)",
        [project],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(missing());
    }
    Ok(())
}

fn retain_other_group_profiles(
    db: &Connection,
    bot: &str,
    name: &str,
    destination: &str,
) -> Result<(), PersistenceError> {
    let projects = db
        .prepare(
            "SELECT project_id FROM bot_group_members WHERE bot_id=?1 AND project_id<>?2
             UNION SELECT project_id FROM bot_project_chats WHERE bot_id=?1 AND project_id<>?2",
        )?
        .query_map(params![bot, destination], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for project in projects {
        let name = retained_profile_name(name, &bot_name_keys(db, None, Some(&project))?);
        let replacement = copy_group_profile(db, bot, &project, &name)?;
        // Keep the project journals and the member's place and role in the group.
        let args = params![project, bot, replacement];
        db.execute("UPDATE bot_group_members SET bot_id=?3 WHERE project_id=?1 AND bot_id=?2", args)?;
        db.execute("UPDATE bot_project_chats SET bot_id=?3 WHERE project_id=?1 AND bot_id=?2", args)?;
        db.execute("UPDATE bot_groups SET admin_bot_id=?3 WHERE project_id=?1 AND admin_bot_id=?2", args)?;
        db.execute(
            "UPDATE bot_groups SET welcome=json_set(welcome, '$.botId', ?3)
             WHERE project_id=?1 AND json_extract(welcome, '$.botId')=?2",
            args,
        )?;
    }
    Ok(())
}

fn retained_profile_name(name: &str, taken: &HashSet<String>) -> String {
    let mut candidate = name.to_owned();
    let mut number = 2;
    while taken.contains(&candidate.to_lowercase()) {
        let suffix = format!(" ({number})");
        let prefix: String = name.chars().take(MAX_LABEL_LENGTH - suffix.len()).collect();
        candidate = format!("{}{suffix}", prefix.trim_end());
        number += 1;
    }
    candidate
}

fn add_member_row(db: &Connection, project_id: &str, bot_id: &str) -> Result<(), PersistenceError> {
    db.execute(
        "INSERT OR IGNORE INTO bot_group_members(project_id,bot_id,position)
         SELECT ?1,?2,COALESCE(MAX(position),-1)+1 FROM bot_group_members WHERE project_id=?1",
        params![project_id, bot_id],
    )?;
    Ok(())
}

fn clone_group_profile(db: &Connection, source: &str, destination: &str, name: Option<&str>) -> Result<String, PersistenceError> {
    let original = db.query_row(
        "SELECT name FROM bots WHERE id=?1 AND scope_project_id IS NOT NULL AND scope_project_id<>?2",
        params![source, destination],
        |row| row.get::<_, String>(0),
    ).optional()?.ok_or_else(|| error("Escolha um bot de outro grupo para importar."))?;
    let name = label(name.unwrap_or(&original))?;
    require_available_name(db, name, None, Some(destination))?;
    copy_group_profile(db, source, destination, name)
}

fn copy_group_profile(
    db: &Connection,
    source: &str,
    destination: &str,
    name: &str,
) -> Result<String, PersistenceError> {
    let id = library::new_id().map_err(library_error)?;
    db.execute(
        "INSERT INTO bots(id,name,description,instructions,soul,model,shape,color,eyes,tool_scope,computer_use_enabled,subagents,scope_project_id)
         SELECT ?1,?2,description,instructions,soul,model,shape,color,eyes,tool_scope,computer_use_enabled,subagents,?3 FROM bots WHERE id=?4",
        params![id, name, destination, source],
    )?;
    Ok(id)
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
    let id = match group.id {
        Some(id) => id,
        None => library::new_id().map_err(library_error)?,
    };
    for bot in &group.member_bot_ids {
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND (scope_project_id IS NULL OR scope_project_id=?2))",
            params![bot, id],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(error("Adicione bots globais ou bots deste grupo. Para reutilizar um bot de outro grupo, importe uma cópia."));
        }
    }
    if creating {
        section_exists(&tx, group.section_id.as_deref())?;
        let directory = group.path.as_deref().map(Path::new).filter(|path| path.is_absolute())
            .ok_or_else(|| error("Selecione a pasta raiz do grupo."))?;
        let folder = library::canonical_directory(directory).map_err(library_error)?;
        if fs::canonicalize(crate::data_dir::root(home)).is_ok_and(|data| folder.starts_with(data)) {
            return Err(error("Selecione uma pasta de projeto fora do armazenamento interno do Mutira."));
        }
        let folder = folder.to_str().ok_or_else(|| error("O caminho da pasta contém caracteres não compatíveis."))?;
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE path=?1 AND id<>?2)", params![folder, GLOBAL_PROJECT_ID], |row| row.get::<_, bool>(0))? {
            return Err(error("Esta pasta já pertence a um grupo."));
        }
        let workspace = library::ensure_workspace(&tx).map_err(library_error)?;
        if group.workspace_id.is_some_and(|requested| requested != workspace) {
            return Err(missing());
        }
        tx.execute("INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,?2,?3,?4)", params![id, workspace, name, folder])?;
        let welcome = GroupWelcome {
            bot_id: group.admin_bot_id.clone(),
            bot_name: tx.query_row("SELECT name FROM bots WHERE id=?1", [&group.admin_bot_id], |row| row.get(0))?,
            created_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
            recipient_name: crate::system::user_display_name(home),
        };
        tx.execute(
            "UPDATE bot_groups SET section_id=?2,welcome=?3 WHERE project_id=?1",
            params![id, group.section_id, serde_json::to_string(&welcome).map_err(|_| error("Não foi possível preparar a primeira mensagem do grupo."))?],
        )?;
    } else if tx.execute(
        "UPDATE projects SET name=?2 WHERE id=?1 AND EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1)",
        params![id, name],
    )? != 1 {
        return Err(missing());
    }
    for source in group.import_bot_ids {
        group.member_bot_ids.push(clone_group_profile(&tx, &source, &id, None)?);
    }
    tx.execute("UPDATE bot_groups SET admin_bot_id=?2 WHERE project_id=?1", params![id, group.admin_bot_id])?;
    tx.execute("DELETE FROM bot_group_members WHERE project_id=?1", [&id])?;
    for (position, bot_id) in (0_i64..).zip(&group.member_bot_ids) {
        tx.execute("INSERT INTO bot_group_members(project_id,bot_id,position) VALUES(?1,?2,?3)", params![id, bot_id, position])?;
    }
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn register_group_from_path(db: &mut Connection, home: &Path, directory: &Path) -> Result<(), PersistenceError> {
    let path = directory.to_str().ok_or_else(|| error("O caminho da pasta contém caracteres não compatíveis."))?;
    let name = directory.file_name().and_then(|name| name.to_str()).filter(|name| !name.trim().is_empty()).unwrap_or("Projeto");
    save_group(db, home, SaveBotGroupInput {
        id: None, workspace_id: None, path: Some(path.into()), name: name.into(),
        admin_bot_id: PRIMARY_BOT_ID.into(), member_bot_ids: vec![PRIMARY_BOT_ID.into()],
        section_id: None, import_bot_ids: vec![],
    })?;
    Ok(())
}

fn save_section(
    db: &mut Connection,
    section: SaveBotSectionInput,
) -> Result<BotsSnapshot, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    write_section(&tx, section)?;
    let result = snapshot(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn write_section(db: &Connection, section: SaveBotSectionInput) -> Result<String, PersistenceError> {
    let name = label(&section.name)?;
    if let Some(id) = section.id {
        if db.execute(
            "UPDATE bot_sections SET name=?2 WHERE id=?1",
            params![&id, name],
        )? != 1
        {
            return Err(missing());
        }
        Ok(id)
    } else {
        let id = library::new_id().map_err(library_error)?;
        db.execute(
            "INSERT INTO bot_sections(id,name) VALUES(?1,?2)",
            params![&id, name],
        )?;
        Ok(id)
    }
}

pub(crate) fn open_conversation(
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
            "SELECT conversation_id FROM bots WHERE id=?1 AND scope_project_id IS NULL",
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

fn open_project_chat(
    db: &mut Connection,
    home: &Path,
    project_id: &str,
    bot_id: &str,
) -> Result<String, PersistenceError> {
    migration::require_completed(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1 AND conversation_id IS NOT NULL)
            AND EXISTS(SELECT 1 FROM bots WHERE id=?2 AND (scope_project_id IS NULL OR scope_project_id=?1))",
        params![project_id, bot_id],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(missing());
    }
    let existing = tx
        .query_row(
            "SELECT conversation_id FROM bot_project_chats WHERE project_id=?1 AND bot_id=?2",
            params![project_id, bot_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(conversation) = existing {
        tx.execute(
            "UPDATE bot_project_chats SET open=1 WHERE project_id=?1 AND bot_id=?2",
            params![project_id, bot_id],
        )?;
        tx.commit()?;
        return Ok(conversation);
    }
    let (conversation, path) =
        library::create_bot_conversation(&tx, home, project_id).map_err(library_error)?;
    if let Err(cause) = tx
        .execute(
            "INSERT INTO bot_project_chats(project_id,bot_id,conversation_id) VALUES(?1,?2,?3)",
            params![project_id, bot_id, conversation],
        )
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
        .map_err(|_| error("Não foi possível localizar a pasta de dados do Mutira."))?;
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
    run(&app, state.inner().clone(), |db, home| {
        workspace::ensure_all(db, home)?;
        snapshot(db)
    }).await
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
        workspace::ensure_all(db, home)?;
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
    let updated = run(&app, state.inner().clone(), |db, home| save_profile(db, home, bot)).await?;
    let _ = app.emit("bots:changed", ());
    Ok(updated)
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

#[tauri::command]
pub async fn open_project_bot_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    bot_id: String,
) -> Result<BotsSnapshot, PersistenceError> {
    run(&app, state.inner().clone(), move |db, home| {
        open_project_chat(db, home, &project_id, &bot_id)?;
        snapshot(db)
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
    scope_project_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DockGroup {
    id: String,
    name: String,
    conversation_id: Option<String>,
    admin_bot_id: String,
    member_bot_ids: Vec<String>,
    welcome: Option<GroupWelcome>,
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
                    scope_project_id: bot.scope_project_id,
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
                    welcome: group.welcome,
                })
                .collect(),
        })
    })
    .await
}
