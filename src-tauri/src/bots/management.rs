//! Catalog administration and group membership are bound to the current chat.
use super::*;
use serde_json::{json, Value};

const PAGE_SIZE: usize = 25;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogView {
    #[default]
    Bots,
    Groups,
    Sections,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CatalogRequest {
    #[serde(default)]
    view: CatalogView,
    query: Option<String>,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EditRequest {
    pub(crate) bot_id: String,
    pub(crate) model: Option<creation::RequestedModel>,
    name: Option<String>,
    description: Option<String>,
    appearance: Option<BotAppearance>,
    scope: Option<ScopeInput>,
    pub(crate) subagents: Option<ManagedEdit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ManagedEdit {
    enabled: bool,
    max_parallel: u8,
    pub(crate) models: Vec<creation::RequestedModel>,
}

impl ManagedEdit {
    fn settings(&self) -> SubagentSettings {
        SubagentSettings {
            enabled: self.enabled,
            max_parallel: self.max_parallel,
            models: self
                .models
                .iter()
                .map(creation::RequestedModel::choice)
                .collect(),
        }
    }
}

pub(crate) fn require_catalog(
    db: &Connection,
    conversation_id: &str,
    actor_id: &str,
) -> Result<(), PersistenceError> {
    if actor_id == PRIMARY_BOT_ID
        && creation::authorize(db, conversation_id, actor_id)?
            .group
            .is_none()
    {
        Ok(())
    } else {
        Err(error(
            "O catálogo é administrado pelo bot principal em seu chat direto.",
        ))
    }
}

fn bot_summary(bot: &BotProfile) -> Value {
    json!({
        "id":bot.id, "name":bot.name, "description":bot.description.chars().take(320).collect::<String>(),
        "isDefault":bot.is_default, "sectionId":bot.section_id, "model":bot.model,
        "appearance":bot.appearance,
        "scopeProjectId":bot.scope_project_id, "subagents":bot.subagents,
    })
}

fn page(items: impl Iterator<Item = Value>, request: &CatalogRequest) -> Value {
    let mut items: Vec<_> = items.skip(request.offset).take(PAGE_SIZE + 1).collect();
    let next_offset = (items.len() > PAGE_SIZE).then(|| request.offset.saturating_add(PAGE_SIZE));
    items.truncate(PAGE_SIZE);
    json!({"view":request.view, "items":items, "nextOffset":next_offset})
}

pub(crate) fn catalog(
    db: &Connection,
    conversation_id: &str,
    actor_id: &str,
    request: CatalogRequest,
) -> Result<Value, PersistenceError> {
    require_catalog(db, conversation_id, actor_id)?;
    let catalog = snapshot(db)?;
    let query = request
        .query
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let matches = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
    Ok(match request.view {
        CatalogView::Bots => page(
            catalog
                .bots
                .iter()
                .filter(|bot| matches(&bot.name))
                .map(bot_summary),
            &request,
        ),
        CatalogView::Groups => page(
            catalog
                .groups
                .iter()
                .filter(|group| matches(&group.name))
                .map(|group| {
                    json!({
                        "id":group.id, "name":group.name, "sectionId":group.section_id,
                        "adminBotId":group.admin_bot_id, "memberBotIds":group.member_bot_ids, "path":group.path,
                    })
                }),
            &request,
        ),
        CatalogView::Sections => page(
            catalog
                .sections
                .iter()
                .filter(|section| matches(&section.name))
                .map(|section| json!(section)),
            &request,
        ),
    })
}

pub(crate) fn edit(
    db: &mut Connection,
    home: &Path,
    conversation_id: &str,
    actor_id: &str,
    request: EditRequest,
) -> Result<Value, PersistenceError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let authorization = creation::authorize(&tx, conversation_id, actor_id)?;
    let profile_sql = format!("SELECT {PROFILE_COLUMNS} FROM bots WHERE id=?1");
    let current = tx
        .query_row(&profile_sql, [&request.bot_id], profile_row)
        .optional()?
        .ok_or_else(missing)?;
    if let Some(project) = authorization.group.as_deref() {
        if current.scope_project_id.as_deref() != Some(project)
            || request
                .scope
                .as_ref()
                .is_some_and(|scope| scope.project() != Some(project))
        {
            return Err(error(
                "No grupo, edite somente os perfis que pertencem a ele.",
            ));
        }
    }
    let model = match request.model {
        None => current.model,
        Some(request) => {
            let mut model = request.choice();
            if let Some(previous) = current.model {
                if (model.executor, &model.account, &model.model)
                    == (previous.executor, &previous.account, &previous.model)
                {
                    model.service_tier = previous.service_tier;
                }
                model.fallback = previous.fallback;
            }
            Some(model)
        }
    };
    write_profile(
        &tx,
        SaveBotInput {
            id: Some(current.id),
            name: request.name.unwrap_or(current.name),
            description: request.description.unwrap_or(current.description),
            instructions: current.instructions,
            soul: None,
            memory: None,
            model,
            appearance: request.appearance.unwrap_or(current.appearance),
            section_id: None,
            computer_use_enabled: None,
            subagents: request.subagents.as_ref().map(ManagedEdit::settings),
            scope: request.scope,
        },
    )?;
    workspace::ensure_profile(&tx, home, &request.bot_id)?;
    let updated = tx.query_row(&profile_sql, [&request.bot_id], profile_row)?;
    tx.commit()?;
    Ok(bot_summary(&updated))
}

pub(crate) fn ensure_section(
    db: &mut Connection,
    conversation_id: &str,
    actor_id: &str,
    name: &str,
) -> Result<Value, PersistenceError> {
    let name = label(name)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_catalog(&tx, conversation_id, actor_id)?;
    let matching = tx
        .prepare("SELECT id,name FROM bot_sections")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let key = name.to_lowercase();
    let mut matches = matching
        .into_iter()
        .filter(|(_, label)| label.to_lowercase() == key);
    let result = match matches.next() {
        Some((id, name)) if matches.next().is_none() => {
            json!({"id":id,"name":name,"created":false})
        }
        Some(_) => {
            return Err(error(
                "Há mais de uma seção com esse nome. Liste as seções e use o ID correto.",
            ))
        }
        None => {
            let id = write_section(
                &tx,
                SaveBotSectionInput {
                    id: None,
                    name: name.into(),
                },
            )?;
            json!({"id":id,"name":name,"created":true})
        }
    };
    tx.commit()?;
    Ok(result)
}

pub(crate) fn move_entry(
    db: &mut Connection,
    conversation_id: &str,
    actor_id: &str,
    placement: navigation::BotMove,
) -> Result<Value, PersistenceError> {
    require_catalog(db, conversation_id, actor_id)?;
    navigation::move_entry(db, placement)?;
    Ok(json!({"moved":true}))
}

pub(crate) fn remove_member(
    db: &mut Connection,
    conversation_id: &str,
    actor_id: &str,
    bot_id: &str,
) -> Result<Value, PersistenceError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let group_id = creation::authorize(&tx, conversation_id, actor_id)?
        .group
        .ok_or_else(|| {
            error("Apenas o administrador do grupo atual pode remover participantes.")
        })?;
    if bot_id == actor_id {
        return Err(error("O grupo precisa manter um administrador. Para removê-lo, escolha outro administrador no grupo primeiro."));
    }
    let removed = tx.execute(
        "DELETE FROM bot_group_members WHERE project_id=?1 AND bot_id=?2",
        params![group_id, bot_id],
    )? == 1;
    tx.commit()?;
    Ok(json!({"botId":bot_id,"removed":removed}))
}

pub(crate) fn add_member(
    db: &mut Connection,
    conversation_id: &str,
    actor_id: &str,
    name: &str,
) -> Result<Value, PersistenceError> {
    let key = label(name)?.to_lowercase();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let group_id = creation::authorize(&tx, conversation_id, actor_id)?
        .group
        .ok_or_else(|| {
            error("Apenas o administrador do grupo atual pode adicionar participantes.")
        })?;
    let bots = tx
        .prepare("SELECT id,name FROM bots WHERE scope_project_id IS NULL OR scope_project_id=?1")?
        .query_map([&group_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut matches = bots
        .into_iter()
        .filter(|(_, name)| name.to_lowercase() == key);
    let (id, name) = matches
        .next()
        .ok_or_else(|| error("Nenhum bot global ou deste grupo tem esse nome. Use a importação para um bot de outro grupo."))?;
    if matches.next().is_some() {
        return Err(error(
            "Há mais de um bot com esse nome. Selecione o bot nos detalhes do grupo.",
        ));
    }
    let added = tx.execute(
        "INSERT INTO bot_group_members(project_id,bot_id,position)
         SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1 FROM bot_group_members WHERE project_id=?1
         ON CONFLICT(project_id, bot_id) DO NOTHING",
        params![group_id, id],
    )? == 1;
    tx.commit()?;
    Ok(json!({"botId":id,"name":name,"added":added}))
}

pub(crate) fn group_id(
    db: &Connection,
    conversation_id: &str,
    actor_id: &str,
    requested: Option<&str>,
) -> Result<String, PersistenceError> {
    match creation::authorize(db, conversation_id, actor_id)?.group {
        Some(current) if requested.is_none_or(|id| current == id) => Ok(current),
        Some(_) => Err(error("O administrador só pode configurar o próprio grupo.")),
        None => {
            let id =
                requested.ok_or_else(|| error("Informe o ID do grupo que quer configurar."))?;
            if !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )? {
                return Err(missing());
            }
            Ok(id.into())
        }
    }
}

pub(crate) fn activity_chats(
    db: &Connection,
    conversation: &str,
    actor: &str,
    group: Option<&str>,
    bot: Option<&str>,
) -> Result<Vec<String>, PersistenceError> {
    let current = creation::authorize(db, conversation, actor)?;
    if current.group.is_some() || group.is_some() {
        let project = group_id(db, conversation, actor, group)?;
        let sql = "SELECT conversation_id FROM bot_groups WHERE project_id=?1 AND conversation_id IS NOT NULL
                   UNION ALL SELECT conversation_id FROM bot_project_chats WHERE project_id=?1 AND (?2 IS NULL OR bot_id=?2)";
        return Ok(db
            .prepare(sql)?
            .query_map(params![project, bot], |row| row.get(0))?
            .collect::<Result<_, _>>()?);
    }
    let chat = db
        .query_row(
            "SELECT conversation_id FROM bots WHERE id=?1 AND scope_project_id IS NULL",
            [bot.unwrap_or(actor)],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .ok_or_else(missing)?;
    Ok(chat.into_iter().collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ImportRequest {
    pub group_id: Option<String>,
    pub source_group: String,
    pub bot_name: String,
    pub name: Option<String>,
}

pub(crate) fn import_bot(
    db: &mut Connection,
    conversation: &str,
    actor: &str,
    request: ImportRequest,
) -> Result<Value, PersistenceError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = group_id(&tx, conversation, actor, request.group_id.as_deref())?;
    let key = label(&request.bot_name)?.to_lowercase();
    let source_group = label(&request.source_group)?.to_lowercase();
    let rows = tx.prepare("SELECT b.id,b.name,p.id,p.name FROM bots b JOIN projects p ON p.id=b.scope_project_id WHERE p.id<>?1")?
        .query_map([&target], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut matches = rows.iter().filter(|(_, name, group_id, group_name)| {
        name.to_lowercase() == key
            && (group_id == &source_group || group_name.to_lowercase() == source_group)
    });
    let (original, _, _, _) = matches
        .next()
        .ok_or_else(|| error("Não encontrei esse bot no grupo de origem."))?;
    if matches.next().is_some() {
        return Err(error(
            "Há mais de um grupo com esse nome. Informe o ID do grupo de origem.",
        ));
    }
    let id = clone_group_profile(&tx, original, &target, request.name.as_deref())?;
    add_member_row(&tx, &target, &id)?;
    tx.commit()?;
    Ok(json!({"botId":id,"groupId":target,"sourceBotId":original}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GroupRequest {
    pub group_id: Option<String>,
    pub name: Option<String>,
    pub path: Option<String>,
    pub admin_bot_id: Option<String>,
    pub member_bot_ids: Option<Vec<String>>,
}

pub(crate) fn save_group_profile(
    db: &mut Connection,
    home: &Path,
    conversation: &str,
    actor: &str,
    request: GroupRequest,
) -> Result<Value, PersistenceError> {
    let authorization = creation::authorize(db, conversation, actor)?;
    let target = if authorization.group.is_some() || request.group_id.is_some() {
        Some(group_id(
            db,
            conversation,
            actor,
            request.group_id.as_deref(),
        )?)
    } else {
        None
    };
    let before = snapshot(db)?;
    let current = target
        .as_ref()
        .and_then(|id| before.groups.iter().find(|group| &group.id == id));
    if current.is_some() && request.path.is_some() {
        return Err(error("A pasta raiz é definida na criação do grupo."));
    }
    let name = request
        .name
        .or_else(|| current.map(|group| group.name.clone()))
        .ok_or_else(|| error("Informe o nome do novo grupo."))?;
    let admin = request
        .admin_bot_id
        .or_else(|| current.map(|group| group.admin_bot_id.clone()))
        .unwrap_or_else(|| PRIMARY_BOT_ID.into());
    let members = request
        .member_bot_ids
        .or_else(|| current.map(|group| group.member_bot_ids.clone()))
        .unwrap_or_else(|| vec![admin.clone()]);
    let roster = save_group(
        db,
        home,
        SaveBotGroupInput {
            id: target.clone(),
            workspace_id: None,
            path: request.path,
            name,
            admin_bot_id: admin,
            member_bot_ids: members,
            section_id: None,
            import_bot_ids: vec![],
        },
    )?;
    let group = roster
        .groups
        .into_iter()
        .find(|group| {
            target.as_ref().map_or_else(
                || !before.groups.iter().any(|old| old.id == group.id),
                |id| &group.id == id,
            )
        })
        .ok_or_else(missing)?;
    Ok(
        json!({"groupId":group.id,"name":group.name,"path":group.path,"adminBotId":group.admin_bot_id,"memberBotIds":group.member_bot_ids}),
    )
}

pub(crate) fn change_section(
    db: &mut Connection,
    conversation: &str,
    actor: &str,
    id: &str,
    name: Option<String>,
    collapsed: Option<bool>,
) -> Result<Value, PersistenceError> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_catalog(&tx, conversation, actor)?;
    if let Some(name) = name {
        write_section(
            &tx,
            SaveBotSectionInput {
                id: Some(id.into()),
                name,
            },
        )?;
    }
    if let Some(collapsed) = collapsed {
        navigation::collapse_section(&tx, id, collapsed)?;
    }
    let section = tx.query_row(
        "SELECT name,collapsed FROM bot_sections WHERE id=?1",
        [id],
        |row| {
            Ok(json!({"id":id,"name":row.get::<_, String>(0)?,"collapsed":row.get::<_, bool>(1)?}))
        },
    )?;
    tx.commit()?;
    Ok(section)
}
