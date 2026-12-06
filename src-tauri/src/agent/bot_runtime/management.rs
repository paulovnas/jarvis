use super::*;
use crate::bots::management as store;
use crate::persistence::PersistenceError;
use serde::de::DeserializeOwned;

pub(in crate::agent) const CATALOG: &str = "bot_catalog";
pub(super) const EDIT: &str = "bot_edit";
pub(super) const DELETE: &str = "bot_delete";
pub(super) const CREATE_SECTION: &str = "bot_create_section";
pub(super) const MOVE: &str = "bot_move_in_sidebar";
pub(super) const ADD_MEMBER: &str = "bot_add_group_member";
pub(super) const REMOVE_MEMBER: &str = "bot_remove_group_member";
const IMPORT: &str = "bot_import_group_member";
const GROUP: &str = "bot_save_group";
const REPOSITORY: &str = "bot_group_repository";
const LEARNING: &str = "bot_group_learning";
const KNOWLEDGE: &str = "bot_group_knowledge";
const SECTION: &str = "bot_edit_section";
const USER_NAME: &str = "bot_set_user_name";
pub(in crate::agent) const ACTIVITY: &str = "bot_inspect_subagents";

pub(super) fn catalog_tool(name: &str) -> bool {
    matches!(
        name,
        CATALOG | EDIT | DELETE | CREATE_SECTION | MOVE | SECTION | USER_NAME
    )
}

pub(super) fn scope_schema() -> Value {
    json!({"oneOf":[
        {"type":"object","properties":{"kind":{"type":"string","const":"global"}},"required":["kind"],"additionalProperties":false},
        {"type":"object","properties":{"kind":{"type":"string","const":"group"},"projectId":id_schema()},"required":["kind","projectId"],"additionalProperties":false}
    ]})
}

fn edit_definition() -> Value {
    definition(
        EDIT,
        "Update only the supplied fields at the user's request. Resolve IDs with bot_catalog or the current roster. Use bot_models for exact models and reasoning. Only Muti's direct chat can move a profile between scopes. When moving a profile to a group, its previous groups retain independent copies of its prior configuration and keep their conversations. A group administrator can edit a profile owned by the current group.",
        json!({
            "botId":id_schema(), "name":{"type":"string","minLength":1,"maxLength":120},
            "description":{"type":"string","maxLength":2048}, "model":creation::model_schema(), "scope":scope_schema(),
            "subagents":{"type":"object","additionalProperties":false,"properties":{
                "enabled":{"type":"boolean"}, "maxParallel":{"type":"integer","minimum":1,"maximum":crate::bots::MAX_PARALLEL_SUBAGENTS},
                "models":{"type":"array","items":creation::model_schema()}},
                "required":["enabled","maxParallel","models"]},
            "appearance":{"type":"object","additionalProperties":false,"required":["shape","color","eyes"],"properties":{
                "shape":{"type":"string","enum":["round","square","diamond","triangle","hexagon","star","moon","cloud","drop","flame","pebble","seed","petal","comet"]},
                "color":{"type":"string","description":"accent, blue, green, cyan, yellow, purple, red, neutral, or #RRGGBB"},
                "eyes":{"type":"string","enum":["round","wide","sleepy","smiling","focused"]}
            }}
        }),
        &["botId"],
    )
}

pub(super) fn catalog_definitions(mode: Mode) -> Vec<Value> {
    let mut definitions = vec![definition(
        CATALOG,
        "List the Mutira catalog for the user. Default view: bots. Use groups or sections to resolve sidebar IDs. Query filters names. Follow nextOffset to inspect more results. The catalog is configuration data; it does not run any listed Bot.",
        json!({"view":{"type":"string","enum":["bots","groups","sections"]},"query":{"type":"string","maxLength":120},"offset":{"type":"integer","minimum":0}}),
        &[],
    )];
    if mode == Mode::Build {
        let target = json!({"type":"object","additionalProperties":false,"required":["kind","id"],"properties":{
            "kind":{"type":"string","enum":["bot","group"]},"id":id_schema()
        }});
        definitions.extend([
            edit_definition(),
            definition(
                DELETE,
                "Permanently delete one Bot, its chat history, and its managed folder including its private artifacts when the user explicitly requests deletion. Resolve its exact botId via bot_catalog. The principal Bot and Bots still in groups are protected.",
                json!({"botId":id_schema()}),
                &["botId"],
            ),
            definition(
                CREATE_SECTION,
                "Create a section in the sidebar at the user's request. A section with the same unique name is reused.",
                json!({"name":{"type":"string","minLength":1,"maxLength":120}}),
                &["name"],
            ),
            definition(
                MOVE,
                "Move an existing Bot or group to a sidebar section without changing its membership. Use bot_catalog for IDs. Set sectionId to null to remove the item from its section. Omit before to place it last.",
                json!({"target":target,"sectionId":{"type":["string","null"],"minLength":1,"maxLength":120},"before":target}),
                &["target", "sectionId"],
            ),
            definition(SECTION, "Rename a sidebar section or set its persisted collapsed state. Resolve sectionId with bot_catalog and supply only the requested changes.",
                json!({"sectionId":id_schema(),"name":{"type":"string","minLength":1,"maxLength":120},"collapsed":{"type":"boolean"}}), &["sectionId"]),
            definition(USER_NAME, "Save the person's chosen display name when they explicitly ask to be addressed by it. Mutira uses it for mentions in groups.",
                json!({"name":{"type":"string","minLength":1,"maxLength":60}}), &["name"]),
        ]);
        definitions.extend(shared_group_definitions());
    }
    definitions
}

pub(super) fn group_tool(name: &str) -> bool {
    matches!(name, ADD_MEMBER | REMOVE_MEMBER) || shared_group_tool(name)
}

pub(super) fn shared_group_tool(name: &str) -> bool {
    matches!(
        name,
        IMPORT | GROUP | REPOSITORY | LEARNING | KNOWLEDGE | ACTIVITY
    )
}

pub(super) fn activity_definition() -> Value {
    definition(ACTIVITY, "Inspect temporary subagents of the current project or, from Muti's direct chat, of a chosen group or global Bot. Returns current status, model and handoffs. Use bot_catalog to find groupId or botId.", json!({"groupId":id_schema(),"botId":id_schema()}), &[])
}

fn shared_group_definitions() -> [Value; 5] {
    let kind = json!({"type":"string","enum":["product","technical","rules","design"]});
    [
        definition(GROUP, "Configure the current group as its administrator, or create or configure a group from Muti's direct chat. For a new group supply its name and an existing absolute root path explicitly chosen by the user. Existing groups keep their root. Supply the full member list only when changing members. The selected administrator welcomes the user in a new group.", json!({"groupId":id_schema(),"name":{"type":"string","minLength":1,"maxLength":120},"path":{"type":"string","minLength":1,"maxLength":4096},"adminBotId":id_schema(),"memberBotIds":{"type":"array","items":id_schema()}}), &[]),
        definition(IMPORT, "Make a new Bot owned by the destination group by copying the configuration of a Bot from another group. Supply the exact source group name or ID and Bot name. History and learned memory are not copied. Set groupId in Muti's direct chat. Use the group membership command for a global Bot.", json!({"groupId":id_schema(),"sourceGroup":id_schema(),"botName":id_schema(),"name":id_schema()}), &["sourceGroup","botName"]),
        definition(REPOSITORY, "List configured Git repositories of the group, or save a repository requested by the user. Set groupId in Muti's direct chat. A saved directory must name an existing Git repository within the group's root.", json!({"groupId":id_schema(),"repository":{"type":"object","properties":{"id":id_schema(),"directory":{"type":"string","minLength":1,"maxLength":4096},"name":{"type":"string","minLength":1,"maxLength":80},"description":{"type":"string","maxLength":500},"referenceBranch":{"type":["string","null"]}},"required":["directory","name","description"],"additionalProperties":false}}), &[]),
        definition(LEARNING, "Inspect the group's learning setting or change it when the user asks. Omit enabled to read. Set groupId in Muti's direct chat.", json!({"groupId":id_schema(),"enabled":{"type":"boolean"}}), &[]),
        definition(KNOWLEDGE, "Read the group's knowledge document, or update it when requested. Read first for its exact revision and source fingerprints. Choose the current group's root (.) or configured repository path. Set groupId in Muti's direct chat.", json!({
            "groupId":id_schema(),"kind":kind,"scope":{"type":"string","maxLength":512},
            "document":{"type":"object","properties":{
                "kind":kind,"scope":{"type":"string","minLength":1,"maxLength":512},
                "content":{"type":"string","maxLength":65536},"essential":{"type":"string","maxLength":2000},
                "revision":{"type":"string","maxLength":64},"sources":{"type":"array","maxItems":32,"items":{
                    "type":"object","properties":{"path":{"type":"string","maxLength":512},"fingerprint":{"type":"string","maxLength":64}},
                    "required":["path","fingerprint"],"additionalProperties":false
                }}},
                "required":["kind","scope","content","essential","revision","sources"],"additionalProperties":false}
        }), &[]),
    ]
}

pub(super) fn group_definitions() -> Vec<Value> {
    let mut definitions = vec![
        edit_definition(),
        definition(
            ADD_MEMBER,
            "Add one existing Bot to this group. Copy its name from the user's request. This changes membership without starting an assignment. Use bot_create when the user wants a new Bot.",
            json!({"name":{"type":"string","minLength":1,"maxLength":120}}),
            &["name"],
        ),
        definition(
            REMOVE_MEMBER,
            "Remove one participant from this group at the user's request. Use its exact member botId. The Bot, other groups and its direct chat are preserved. The group administrator stays in the group.",
            json!({"botId":id_schema()}),
            &["botId"],
        ),
    ];
    definitions.extend(shared_group_definitions());
    definitions
}

fn id_schema() -> Value {
    json!({"type":"string","minLength":1,"maxLength":120})
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BotId {
    bot_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Section {
    section_id: String,
    name: Option<String>,
    collapsed: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Repository {
    group_id: Option<String>,
    repository: Option<library::repositories::RepositoryInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Learning {
    group_id: Option<String>,
    enabled: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Knowledge {
    group_id: Option<String>,
    kind: Option<super::super::knowledge::Kind>,
    scope: Option<String>,
    document: Option<super::super::knowledge::SaveRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Activity {
    group_id: Option<String>,
    bot_id: Option<String>,
}

pub(super) async fn call(
    context: &Context,
    runtime: TurnRuntime<'_>,
    execution: Option<&workflow::Execution>,
    tool: &ToolCall,
    signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    if !context.allows(&tool.name) {
        return Err(AgentError::new(
            "bot_management_forbidden",
            "Esta conversa não tem permissão para administrar esses bots.",
        ));
    }
    if *signal.borrow() {
        return Err(AgentError::cancelled());
    }
    let conversation = context.conversation_id.as_str();
    let actor = context.profile.id.as_str();
    if tool.name == CATALOG {
        let request = parse(tool)?;
        let result = runtime
            .state
            .with_connection(runtime.home, |db| {
                store::catalog(db, conversation, actor, request)
            })
            .map_err(management_error)?;
        return Ok(result.to_string());
    }
    let execution = execution.ok_or_else(AgentError::internal)?;
    let app = execution.native_app().ok_or_else(AgentError::internal)?;
    creation::current_turn(execution.root(), conversation, actor, None)?;
    let result = match tool.name.as_str() {
        EDIT => {
            let request: store::EditRequest = parse(tool)?;
            if let Some(model) = &request.model {
                workflow::settings::validate_choice(
                    runtime.state,
                    runtime.oauth,
                    runtime.home,
                    &model.choice(),
                )?;
            }
            if let Some(subagents) = &request.subagents {
                for model in &subagents.models {
                    workflow::settings::validate_choice(
                        runtime.state,
                        runtime.oauth,
                        runtime.home,
                        &model.choice(),
                    )?;
                }
            }
            if *signal.borrow() {
                return Err(AgentError::cancelled());
            }
            creation::current_turn(execution.root(), conversation, actor, None)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::edit(db, runtime.home, conversation, actor, request)
            })
        }
        DELETE => {
            let BotId { bot_id } = parse(tool)?;
            let state = runtime.state.clone();
            let home = runtime.home.to_owned();
            let conversation = conversation.to_owned();
            let actor = actor.to_owned();
            let agent = app.state::<AgentState>().inner().clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                let target = library::deletion::DeleteTarget::Bot(bot_id);
                agent.delete_checked_library_item(&state, &home, &target, |db| {
                    if *signal.borrow() {
                        return Err(library::LibraryError::new(
                            "cancelled",
                            "Execução interrompida.",
                        ));
                    }
                    store::require_catalog(db, &conversation, &actor).map_err(|_| {
                        library::LibraryError::new(
                            "bot_management_forbidden",
                            "O catálogo é administrado pelo bot principal em seu chat direto.",
                        )
                    })
                })
            })
            .await
            .map_err(|_| AgentError::internal())?;
            library::refresh_after_deletion(app).await;
            result.map_err(|error| AgentError::new(error.code(), error.message()))?;
            return Ok(json!({"botId":tool.args["botId"],"deleted":true}).to_string());
        }
        CREATE_SECTION => {
            let Name { name } = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::ensure_section(db, conversation, actor, &name)
            })
        }
        MOVE => {
            let request = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::move_entry(db, conversation, actor, request)
            })
        }
        SECTION => {
            let request: Section = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::change_section(
                    db,
                    conversation,
                    actor,
                    &request.section_id,
                    request.name,
                    request.collapsed,
                )
            })
        }
        GROUP => {
            let request: store::GroupRequest = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::save_group_profile(db, runtime.home, conversation, actor, request)
            })
        }
        IMPORT => {
            let request = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::import_bot(db, conversation, actor, request)
            })
        }
        REPOSITORY => {
            let request: Repository = parse(tool)?;
            let id = runtime
                .state
                .with_connection(runtime.home, |db| {
                    store::group_id(db, conversation, actor, request.group_id.as_deref())
                })
                .map_err(management_error)?;
            return if let Some(repository) = request.repository {
                let result = library::repositories::save_project_repository(
                    app.clone(),
                    app.state(),
                    id,
                    repository,
                )
                .await?;
                serde_json::to_string(&result).map_err(|_| AgentError::internal())
            } else {
                let result = library::repositories::get_project_repositories(
                    app.clone(),
                    app.state(),
                    id,
                    Some(false),
                )
                .await?;
                serde_json::to_string(&result).map_err(|_| AgentError::internal())
            };
        }
        LEARNING => {
            let request: Learning = parse(tool)?;
            let id = runtime
                .state
                .with_connection(runtime.home, |db| {
                    store::group_id(db, conversation, actor, request.group_id.as_deref())
                })
                .map_err(management_error)?;
            let current =
                super::super::learning::get_project_learning(app.clone(), app.state(), id.clone())
                    .await?;
            let value = serde_json::to_value(current).map_err(|_| AgentError::internal())?;
            if let Some(enabled) = request.enabled {
                if *signal.borrow() {
                    return Err(AgentError::cancelled());
                }
                creation::current_turn(execution.root(), conversation, actor, None)?;
                let revision = value["revision"]
                    .as_u64()
                    .ok_or_else(AgentError::internal)?;
                let changed = super::super::learning::set_project_learning(
                    app.clone(),
                    app.state(),
                    id,
                    enabled,
                    revision,
                )
                .await?;
                return serde_json::to_string(&changed).map_err(|_| AgentError::internal());
            }
            return Ok(value.to_string());
        }
        ACTIVITY => {
            let request: Activity = parse(tool)?;
            let chats = runtime
                .state
                .with_connection(runtime.home, |db| {
                    store::activity_chats(
                        db,
                        conversation,
                        actor,
                        request.group_id.as_deref(),
                        request.bot_id.as_deref(),
                    )
                })
                .map_err(management_error)?;
            return Ok(workflow::managed_activity(&app.state::<AgentState>(), &chats)?.to_string());
        }
        KNOWLEDGE => {
            let request: Knowledge = parse(tool)?;
            let id = runtime
                .state
                .with_connection(runtime.home, |db| {
                    store::group_id(db, conversation, actor, request.group_id.as_deref())
                })
                .map_err(management_error)?;
            if let Some(document) = request.document {
                let saved = super::super::knowledge::save_project_knowledge(
                    app.clone(),
                    app.state(),
                    id,
                    document,
                )
                .await?;
                return serde_json::to_string(&saved).map_err(|_| AgentError::internal());
            }
            let scope = request.scope.unwrap_or_else(|| ".".into());
            let kind = request.kind.ok_or_else(|| {
                AgentError::new(
                    "bot_management_input",
                    "Escolha o tipo de documento de conhecimento.",
                )
            })?;
            let snapshot = super::super::knowledge::get_project_knowledge(
                app.clone(),
                app.state(),
                id,
                Some(scope.clone()),
            )
            .await?;
            let data = serde_json::to_value(snapshot).map_err(|_| AgentError::internal())?;
            let kind = serde_json::to_value(kind).map_err(|_| AgentError::internal())?;
            let found = data["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|document| document["kind"] == kind && document["scope"] == scope);
            return Ok(json!({"document":found,"scopes":data["scopes"]}).to_string());
        }
        USER_NAME => {
            let Name { name } = parse(tool)?;
            creation::current_turn_with_excerpt(
                execution.root(),
                conversation,
                actor,
                Some((
                    &name,
                    AgentError::new(
                        "bot_management",
                        "Use o nome informado pelo usuário no pedido atual.",
                    ),
                )),
            )?;
            let display = app.state::<crate::system::SystemState>();
            display
                .save_user_display_name(app, &name)
                .await
                .map_err(|cause| AgentError::new("bot_management", &cause))?;
            return Ok(json!({"userDisplayName":name.trim()}).to_string());
        }
        ADD_MEMBER => {
            let Name { name } = parse(tool)?;
            creation::current_turn_with_excerpt(
                execution.root(),
                conversation,
                actor,
                Some((
                    &name,
                    AgentError::new(
                        "bot_group_member",
                        "Use o nome do bot exatamente como aparece no pedido do usuário.",
                    ),
                )),
            )?;
            runtime.state.with_connection(runtime.home, |db| {
                store::add_member(db, conversation, actor, &name)
            })
        }
        REMOVE_MEMBER => {
            let BotId { bot_id } = parse(tool)?;
            runtime.state.with_connection(runtime.home, |db| {
                store::remove_member(db, conversation, actor, &bot_id)
            })
        }
        _ => return Err(AgentError::internal()),
    }
    .map_err(management_error)?;
    let _ = app.emit("bots:changed", ());
    Ok(result.to_string())
}

fn parse<T: DeserializeOwned>(tool: &ToolCall) -> Result<T, AgentError> {
    serde_json::from_value(tool.args.clone()).map_err(|_| {
        AgentError::new(
            "bot_management_input",
            "Informe dados válidos para administrar os bots.",
        )
    })
}

fn management_error(error: PersistenceError) -> AgentError {
    AgentError::new("bot_management", &error.message)
}
