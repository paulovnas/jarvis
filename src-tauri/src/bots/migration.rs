use super::*;
use crate::agent::workflow::{catalog, settings};
use std::{fs::Metadata, io};

const QUARANTINE: &str = ".legacy-bots-migration";
const PRIMARY_NAME: &str = "Muti";
const PRIMARY_DESCRIPTION: &str = "Bot principal do Mutira.";
const PRIMARY_INSTRUCTIONS: &str = "Preserve a intenção e o idioma do usuário, responda com clareza e use as ferramentas disponíveis quando precisar agir. Em grupos, use os membros disponíveis para coordenar tarefas quando isso ajudar a concluir o pedido.";
const HISTORY: &[&str] = &[
    "sessions",
    "conversations",
    "workflows",
    "attachments",
    "context-mode",
    "terminals",
    "muse/data",
    "muse/state",
];

fn phase(db: &Connection) -> Result<Option<String>, PersistenceError> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='bot_migration')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    Ok(db
        .query_row("SELECT phase FROM bot_migration WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()?)
}

pub(crate) fn completed(db: &Connection) -> Result<bool, PersistenceError> {
    Ok(phase(db)?.as_deref() == Some("completed"))
}

pub(crate) fn update_primary_identity(db: &Connection) -> Result<(), PersistenceError> {
    if phase(db)?.is_none() {
        return Ok(());
    }
    let previous: Option<String> = db
        .query_row(
            "SELECT name FROM bots WHERE id=?1 AND lower(trim(name)) IN ('jarvito','jarvinho')
             AND NOT EXISTS (SELECT 1 FROM bots WHERE id<>?1 AND lower(trim(name))=lower(?2))",
            params![PRIMARY_BOT_ID, PRIMARY_NAME],
            |row| row.get(0),
        )
        .optional()?;
    let Some(previous) = previous else {
        return Ok(());
    };
    db.execute(
        "UPDATE conversations SET title=?1
         WHERE id=(SELECT conversation_id FROM bots WHERE id=?2) AND title=?3",
        params![PRIMARY_NAME, PRIMARY_BOT_ID, previous],
    )?;
    db.execute(
        "UPDATE bots SET name=?1, color='accent',
         description=CASE WHEN description='Assistente principal do Jarvis.' THEN ?2 ELSE description END,
         instructions=CASE WHEN instructions=?3 THEN ?4 ELSE instructions END
         WHERE id=?5",
        params![
            PRIMARY_NAME,
            PRIMARY_DESCRIPTION,
            format!("Você é o Jarvito, o assistente principal do Jarvis. {PRIMARY_INSTRUCTIONS}"),
            format!("Você é o Muti, o bot principal do Mutira. {PRIMARY_INSTRUCTIONS}"),
            PRIMARY_BOT_ID,
        ],
    )?;
    Ok(())
}

pub(super) fn require_completed(db: &Connection) -> Result<(), PersistenceError> {
    if completed(db)? {
        Ok(())
    } else {
        Err(error("Aguarde a migração de bots e grupos."))
    }
}

pub(super) fn create_private_directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    #[cfg(not(unix))]
    let _ = &mut builder;
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(cause) if cause.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(path)?;
            if real_directory(&metadata) {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "O caminho reservado do Jarvis não é uma pasta local.",
                ))
            }
        }
        Err(cause) => Err(cause),
    }
}

fn real_directory(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return false;
        }
    }
    metadata.is_dir() && !metadata.is_symlink()
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(value) => Ok(Some(value)),
        Err(cause) if cause.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(cause) => Err(cause),
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn stage(root: &Path, relative: &Path, key: &str) -> Result<(), PersistenceError> {
    let source = root.join(relative);
    let parent = source
        .parent()
        .ok_or_else(|| error("Caminho de migração inválido."))?;
    // Reject redirected parent directories before inspecting their children.
    let mut cursor = root.to_owned();
    for part in relative.parent().into_iter().flat_map(Path::components) {
        cursor.push(part);
        match metadata(&cursor)? {
            Some(value) if real_directory(&value) => {}
            Some(_) => return Err(error("A pasta de histórico foi redirecionada.")),
            None => return Ok(()),
        }
    }
    if metadata(&source)?.is_none() {
        return Ok(());
    }
    let quarantine = root.join(QUARANTINE);
    create_private_directory(&quarantine)?;
    let target = quarantine.join(key);
    if metadata(&target)?.is_some() {
        return Err(error("O histórico antigo foi recriado durante a migração. Feche outras instâncias do Jarvis e tente novamente."));
    }
    fs::rename(&source, &target)?;
    sync_directory(parent)?;
    sync_directory(&quarantine)?;
    sync_directory(root)?;
    Ok(())
}

fn stage_history(root: &Path, app_data: Option<&Path>) -> Result<(), PersistenceError> {
    for source in HISTORY {
        stage(root, Path::new(source), &source.replace('/', "-"))?;
    }
    let http = root.join("http");
    if let Some(meta) = metadata(&http)? {
        if !real_directory(&meta) {
            return Err(error("A pasta de histórico HTTP foi redirecionada."));
        }
        for entry in fs::read_dir(http)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(project) = name.to_str() else {
                continue;
            };
            if project.len() != 32
                || !project.bytes().all(|byte| byte.is_ascii_hexdigit())
                || !real_directory(&fs::symlink_metadata(entry.path())?)
            {
                continue;
            }
            stage(
                root,
                &Path::new("http").join(project).join("runs"),
                &format!("http-{project}"),
            )?;
        }
    }
    if let Some(root) = app_data {
        stage(root, Path::new("browser-tabs.json"), "browser-tabs")?;
    }
    Ok(())
}

fn delete_quarantine(root: &Path) -> Result<(), PersistenceError> {
    let path = root.join(QUARANTINE);
    match metadata(&path)? {
        None => {}
        Some(value) if real_directory(&value) => {
            // remove_dir_all does not follow symbolic links within the quarantine.
            fs::remove_dir_all(path)?;
            sync_directory(root)?;
        }
        Some(_) => return Err(error("A pasta de limpeza da migração foi redirecionada.")),
    }
    Ok(())
}

fn profile_seed(db: &Connection, bot: BotProfile) -> Result<(), PersistenceError> {
    let scope = bot
        .tool_scope
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|cause| error(cause.to_string()))?;
    db.execute(
        "INSERT INTO bots(id,name,description,instructions,model,shape,color,eyes,tool_scope)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            bot.id,
            bot.name,
            bot.description,
            bot.instructions,
            encode_model(bot.model.as_ref())?,
            bot.appearance.shape,
            bot.appearance.color,
            bot.appearance.eyes,
            scope,
        ],
    )?;
    Ok(())
}

fn legacy_appearance(
    value: Option<catalog::Appearance>,
) -> Result<BotAppearance, PersistenceError> {
    let mut appearance = BotAppearance::default();
    if let Some(legacy) = value {
        appearance.color = serde_json::from_value(
            serde_json::to_value(legacy.color).map_err(|cause| error(cause.to_string()))?,
        )
        .map_err(|cause| error(cause.to_string()))?;
    }
    Ok(appearance)
}

fn populate(db: &Connection, home: &Path) -> Result<(), PersistenceError> {
    let agents = catalog::read_configured(db, home).map_err(|cause| error(cause.message()))?;
    let selections = settings::read(home).map_err(|cause| error(cause.message()))?;
    let initial_model: Option<String> =
        db.query_row("SELECT initial_bot_model FROM app_config WHERE id=1", [], |row| row.get(0))?;
    let model = match initial_model {
        Some(value) => Some(serde_json::from_str(&value).map_err(|cause| error(cause.to_string()))?),
        None => selections.get("standard/builder").cloned(),
    };
    profile_seed(
        db,
        BotProfile {
            id: PRIMARY_BOT_ID.into(),
            name: PRIMARY_NAME.into(),
            model,
            description: PRIMARY_DESCRIPTION.into(),
            instructions: format!("Você é o Muti, o bot principal do Mutira. {PRIMARY_INSTRUCTIONS}"),
            appearance: BotAppearance {
                shape: "diamond".into(),
                color: "accent".into(),
                eyes: "wide".into(),
            },
            ..Default::default()
        },
    )?;
    for builtin in catalog::builtin_agents() {
        let role = builtin.id.strip_prefix("builtin:").ok_or_else(missing)?;
        let flows: &[&str] = match role {
            "builder" => &["standard", "complete", "planned"],
            "designer" => &["designer", "complete", "planned"],
            "github" => &["publication", "complete"],
            "image_generator" => &["image_generator"],
            _ => &["complete", "planned"],
        };
        let selection = flows.iter().find_map(|flow| {
            let key = format!("{flow}/{role}");
            selections.get(&key).map(|model| (key, model))
        });
        let model = selection
            .map(|(key, source)| {
                crate::model_bindings::resolve(db, &format!("builtin:{key}"), source)
            })
            .transpose()?;
        profile_seed(
            db,
            BotProfile {
                id: builtin.id,
                name: builtin.name.into(),
                description: builtin.description.into(),
                instructions: builtin.instructions.into(),
                model,
                appearance: legacy_appearance(Some(builtin.appearance))?,
                tool_scope: Some(BotToolScope {
                    capability: builtin.capability,
                    denied_tools: vec![],
                }),
                ..Default::default()
            },
        )?;
    }
    for agent in agents.agents {
        profile_seed(
            db,
            BotProfile {
                id: agent.id,
                name: agent.name,
                description: agent.description,
                instructions: agent.instructions,
                model: agent.model,
                appearance: legacy_appearance(agent.appearance)?,
                tool_scope: Some(BotToolScope {
                    capability: agent.capability,
                    denied_tools: agent.denied_tools,
                }),
                ..Default::default()
            },
        )?;
    }
    db.execute(
        "INSERT INTO bot_groups(project_id,admin_bot_id)
         SELECT id,?1 FROM projects WHERE id<>?2 AND workspace_id<>?3",
        params![PRIMARY_BOT_ID, GLOBAL_PROJECT_ID, GLOBAL_WORKSPACE_ID],
    )?;
    db.execute(
        "INSERT INTO bot_group_members(project_id,bot_id,position)
         SELECT project_id,admin_bot_id,0 FROM bot_groups",
        [],
    )?;
    crate::persistence::remove_retired_bot_models(db)?;
    Ok(())
}

pub(super) fn migrate(
    db: &mut Connection,
    home: &Path,
    app_data: Option<&Path>,
) -> Result<(), PersistenceError> {
    let root = crate::data_dir::root(home);
    match phase(db)?.as_deref() {
        Some("completed") => return Ok(()),
        Some("cleaning") => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            ensure_schema(&tx)?;
            tx.commit()?;
        }
        _ => {
            db.pragma_update(None, "secure_delete", true)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("schema.sql"))?;
            populate(&tx, home)?;
            ensure_schema(&tx)?;
            tx.execute_batch(
                "UPDATE navigation_selection SET conversation_id=NULL;
                 DELETE FROM conversations;
                 DELETE FROM provider_model_bindings WHERE item_key LIKE 'chat:%';
                 UPDATE provider_bindings_revision SET revision=revision+1 WHERE id=1 AND changes()>0;
                 INSERT INTO bot_migration(id,phase) VALUES(1,'cleaning');",
            )?;
            // Keep files out of every recovery path until SQLite has committed. A
            // retry after a crash before commit can continue the same staging.
            stage_history(&root, app_data)?;
            tx.commit()?;
        }
    }
    delete_quarantine(&root)?;
    if let Some(root) = app_data {
        delete_quarantine(root)?;
    }
    db.execute("UPDATE bot_migration SET phase='completed' WHERE id=1", [])?;
    Ok(())
}
