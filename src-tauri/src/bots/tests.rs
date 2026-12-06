use super::*;
use rusqlite::Connection;
use serde_json::{json, Value};
use tempfile::TempDir;

const WORKSPACE: &str = "11111111111111111111111111111111";
const PROJECT: &str = "22222222222222222222222222222222";
const CONVERSATION: &str = "33333333333333333333333333333333";
const CUSTOM: &str = "44444444444444444444444444444444";

fn fixture() -> (TempDir, Connection) {
    let home = tempfile::tempdir().unwrap();
    let data = crate::data_dir::root(home.path());
    fs::create_dir(&data).unwrap();
    let mut db = Connection::open(crate::persistence::database_path(home.path())).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    (home, db)
}

#[test]
fn mutira_upgrade_renames_the_primary_bot_once_and_keeps_its_conversation() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let conversation = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    let other = create_bot(&mut db, "Jarvito");
    db.execute_batch(
        "UPDATE bots SET name='JaRvInHo', color='blue', description='Descrição editada',
         instructions='Instruções do usuário', memory='Preferência' WHERE id='jarvito';
         PRAGMA user_version=37;",
    )
    .unwrap();

    crate::persistence::initialize_database(&mut db).unwrap();
    let bots = snapshot(&db).unwrap().bots;
    let primary = bots.iter().find(|bot| bot.is_default).unwrap();
    assert_eq!(primary.id, PRIMARY_BOT_ID);
    assert_eq!(primary.name, "Muti");
    assert_eq!(primary.appearance.color, "blue");
    assert_eq!(primary.description, "Descrição editada");
    assert_eq!(primary.instructions, "Instruções do usuário");
    assert_eq!(primary.memory, "Preferência");
    assert_eq!(primary.conversation_id.as_deref(), Some(conversation.as_str()));
    assert_eq!(bots.iter().find(|bot| bot.id == other).unwrap().name, "Jarvito");
    let immutable_title: String = db
        .query_row("SELECT title FROM conversations WHERE id=?1", [&conversation], |row| row.get(0))
        .unwrap();
    assert_eq!(immutable_title, "Jarvito");

    db.execute_batch("UPDATE bots SET name='Jarvinho', color='purple' WHERE id='jarvito';").unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    let primary = &snapshot(&db).unwrap().bots[0];
    assert_eq!(primary.name, "Jarvinho");
    assert_eq!(primary.appearance.color, "purple");
}

#[test]
fn mutira_upgrade_checks_name_collisions_in_the_primary_bots_global_scope() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    db.execute("UPDATE bots SET name='Jarvito' WHERE id=?1", [PRIMARY_BOT_ID]).unwrap();
    let other = create_bot(&mut db, "mUtI");
    migration::update_primary_identity(&db).unwrap();
    assert_eq!(snapshot(&db).unwrap().bots[0].name, "Jarvito");

    db.execute("INSERT INTO workspaces(id,name) VALUES(?1,'Workspace')", [WORKSPACE]).unwrap();
    db.execute("INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,?2,'Project','/project')", params![PROJECT, WORKSPACE]).unwrap();
    db.execute("UPDATE bots SET scope_project_id=?1 WHERE id=?2", params![PROJECT, other]).unwrap();
    migration::update_primary_identity(&db).unwrap();
    let bots = snapshot(&db).unwrap().bots;
    assert_eq!(bots[0].name, "Muti");
    assert_eq!(bots.iter().find(|bot| bot.id == other).unwrap().name, "mUtI");
}

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn stash(root: &Path, name: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "old private history").unwrap();
}

fn input(name: &str) -> SaveBotInput {
    SaveBotInput {
        id: None,
        name: name.into(),
        description: "Descreve a função do bot".into(),
        instructions: "Instrução do usuário".into(),
        soul: None,
        memory: None,
        model: None,
        appearance: BotAppearance::default(),
        section_id: None,
        computer_use_enabled: None,
        subagents: None,
        scope: None,
    }
}

#[test]
fn computer_use_is_opt_in_for_existing_and_new_bots() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    db.execute_batch("ALTER TABLE bots DROP COLUMN computer_use_enabled").unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    assert!(!snapshot(&db).unwrap().bots[0].computer_use_enabled);

    let created = save_profile(&mut db, home.path(), input("Desktop")).unwrap();
    let bot = created.bots.iter().find(|bot| bot.name == "Desktop").unwrap();
    assert!(!bot.computer_use_enabled);
    let id = bot.id.clone();
    let save = |db: &mut Connection, setting| {
        let mut draft = input("Desktop");
        draft.id = Some(id.clone());
        draft.computer_use_enabled = setting;
        save_profile(db, home.path(), draft).unwrap();
        computer_use_enabled(db, &id).unwrap()
    };
    assert!(save(&mut db, Some(true)));
    assert!(save(&mut db, None));
    assert!(!computer_use_enabled(&db, PRIMARY_BOT_ID).unwrap());
    assert!(!save(&mut db, Some(false)));
}

fn create_bot(db: &mut Connection, name: &str) -> String {
    let home = tempfile::tempdir().unwrap();
    save_profile(db, home.path(), input(name))
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.name == name)
        .unwrap()
        .id
}

#[test]
fn subagent_preferences_default_off_and_survive_other_profile_edits() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    db.execute_batch("ALTER TABLE bots DROP COLUMN subagents").unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    assert_eq!(snapshot(&db).unwrap().bots[0].subagents, SubagentSettings::default());

    let mut draft = input("Com subagentes");
    draft.subagents = Some(SubagentSettings {
        enabled: true,
        max_parallel: 3,
        models: vec![creation_model(), serde_json::from_value(json!({"account":"outro-provedor","model":"outro-modelo","reasoning":"low"})).unwrap()],
    });
    let saved = draft.subagents.clone().unwrap();
    let result = save_profile(&mut db, home.path(), draft).unwrap();
    let bot = result.bots.iter().find(|bot| !bot.is_default).unwrap();
    assert_eq!(bot.subagents, saved);
    let mut edit = input("Bot renomeado");
    edit.id = Some(bot.id.clone());
    let result = save_profile(&mut db, home.path(), edit).unwrap();
    assert_eq!(result.bots.iter().find(|bot| bot.name == "Bot renomeado").unwrap().subagents, saved);

    let mut invalid = input("Sem modelos");
    invalid.subagents = Some(SubagentSettings { enabled: true, ..Default::default() });
    assert!(save_profile(&mut db, home.path(), invalid).is_err());
}

fn requested_bot(name: &str) -> creation::Request {
    serde_json::from_value(json!({
        "name":name,"description":"Validação","instructions":"Revise apenas o material fornecido."
    }))
    .unwrap()
}

fn creation_model() -> ModelChoice {
    serde_json::from_value(json!({"account":"provider","model":"catalog-model","reasoning":"high"}))
        .unwrap()
}

#[test]
fn principal_catalog_edits_profiles_and_organizes_bots_and_groups_in_its_direct_chat() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let bot = create_bot(&mut db, "Especialista");
    let direct = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    let other_direct =
        open_conversation(&mut db, home.path(), BotChatTarget::Bot(bot.clone())).unwrap();
    let group = save_group(
        &mut db,
        home.path(),
        SaveBotGroupInput {
            id: None,
            workspace_id: None,
            path: Some(group_folder(home.path(), "Projeto")),
            name: "Projeto".into(),
            admin_bot_id: PRIMARY_BOT_ID.into(),
            member_bot_ids: vec![PRIMARY_BOT_ID.into(), bot.clone()],
            section_id: None,
            import_bot_ids: vec![],
        },
    )
    .unwrap()
    .groups
    .remove(0);
    let group_chat =
        open_conversation(&mut db, home.path(), BotChatTarget::Group(group.id.clone())).unwrap();

    let catalog = management::catalog(
        &db,
        &direct,
        PRIMARY_BOT_ID,
        serde_json::from_value(json!({})).unwrap(),
    )
    .unwrap();
    let rows = catalog["items"].as_array().unwrap();
    assert_eq!(rows.len(), count(&db, "bots") as usize);
    let listed = rows.iter().find(|row| row["id"] == bot).unwrap();
    assert!(listed.get("instructions").is_none());
    assert!(listed.get("memory").is_none());
    for (chat, actor) in [(&group_chat, PRIMARY_BOT_ID), (&other_direct, bot.as_str())] {
        assert!(
            management::catalog(&db, chat, actor, serde_json::from_value(json!({})).unwrap())
                .is_err()
        );
        assert!(management::ensure_section(&mut db, chat, actor, "Recusada").is_err());
    }
    let edit = |name| serde_json::from_value(json!({"botId":bot,"name":name})).unwrap();
    assert!(management::edit(&mut db, home.path(), &group_chat, PRIMARY_BOT_ID, edit("Recusado")).is_err());
    assert_eq!(
        management::edit(&mut db, home.path(), &direct, PRIMARY_BOT_ID, edit("Especialista de catálogo"))
            .unwrap()["name"],
        "Especialista de catálogo"
    );
    let section = management::ensure_section(&mut db, &direct, PRIMARY_BOT_ID, "Trabalho").unwrap();
    let same = management::ensure_section(&mut db, &direct, PRIMARY_BOT_ID, "trabalho").unwrap();
    assert_eq!(section["id"], same["id"]);
    assert_eq!(same["created"], false);
    let section_id = section["id"].as_str().unwrap();
    let movement = |kind, id: &str, section| {
        serde_json::from_value(json!({"target":{"kind":kind,"id":id},"sectionId":section})).unwrap()
    };
    management::move_entry(
        &mut db,
        &direct,
        PRIMARY_BOT_ID,
        movement("bot", &bot, Some(section_id)),
    )
    .unwrap();
    management::move_entry(
        &mut db,
        &direct,
        PRIMARY_BOT_ID,
        movement("group", &group.id, Some(section_id)),
    )
    .unwrap();
    let placed = snapshot(&db).unwrap();
    let profile = placed
        .bots
        .iter()
        .find(|profile| profile.id == bot)
        .unwrap();
    assert_eq!(profile.instructions, "Instrução do usuário");
    assert_eq!(
        profile.conversation_id.as_deref(),
        Some(other_direct.as_str())
    );
    assert_eq!(profile.section_id.as_deref(), Some(section_id));
    assert_eq!(placed.groups[0].section_id.as_deref(), Some(section_id));
    assert_eq!(placed.groups[0].member_bot_ids, group.member_bot_ids);
    management::move_entry(
        &mut db,
        &direct,
        PRIMARY_BOT_ID,
        movement("bot", &bot, None),
    )
    .unwrap();
    assert!(snapshot(&db)
        .unwrap()
        .bots
        .iter()
        .find(|profile| profile.id == bot)
        .unwrap()
        .section_id
        .is_none());
}

#[test]
fn removing_a_group_member_rechecks_the_admin_and_preserves_other_groups_and_direct_chats() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let member = create_bot(&mut db, "Revisor de grupo");
    let bot_count = count(&db, "bots") as usize;
    let direct = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    let member_direct =
        open_conversation(&mut db, home.path(), BotChatTarget::Bot(member.clone())).unwrap();
    let group_input = |name: &str| SaveBotGroupInput {
        id: None,
        workspace_id: None,
        path: Some(group_folder(home.path(), name)),
        name: name.into(),
        admin_bot_id: PRIMARY_BOT_ID.into(),
        member_bot_ids: vec![PRIMARY_BOT_ID.into(), member.clone()],
        section_id: None,
        import_bot_ids: vec![],
    };
    let first = save_group(&mut db, home.path(), group_input("Alfa"))
        .unwrap()
        .groups
        .remove(0);
    let other = save_group(&mut db, home.path(), group_input("Beta"))
        .unwrap()
        .groups
        .remove(1);
    let group_chat =
        open_conversation(&mut db, home.path(), BotChatTarget::Group(first.id.clone())).unwrap();
    let other_chat =
        open_conversation(&mut db, home.path(), BotChatTarget::Group(other.id)).unwrap();
    assert!(management::remove_member(&mut db, &direct, PRIMARY_BOT_ID, &member).is_err());
    assert!(management::remove_member(&mut db, &group_chat, &member, PRIMARY_BOT_ID).is_err());
    assert!(
        management::remove_member(&mut db, &group_chat, PRIMARY_BOT_ID, PRIMARY_BOT_ID).is_err()
    );
    db.execute(
        "UPDATE bot_groups SET admin_bot_id=?1 WHERE project_id=?2",
        params![member, first.id],
    )
    .unwrap();
    assert!(management::remove_member(&mut db, &group_chat, PRIMARY_BOT_ID, &member).is_err());
    db.execute(
        "UPDATE bot_groups SET admin_bot_id=?1 WHERE project_id=?2",
        params![PRIMARY_BOT_ID, first.id],
    )
    .unwrap();
    assert_eq!(
        management::remove_member(&mut db, &group_chat, PRIMARY_BOT_ID, &member).unwrap()
            ["removed"],
        true
    );
    assert_eq!(
        management::remove_member(&mut db, &group_chat, PRIMARY_BOT_ID, &member).unwrap()
            ["removed"],
        false
    );
    let Some(ConversationRoute::Group { members, .. }) =
        conversation_route(&db, &group_chat).unwrap()
    else {
        panic!("expected group")
    };
    assert_eq!(members.len(), 1);
    let Some(ConversationRoute::Group { members, .. }) =
        conversation_route(&db, &other_chat).unwrap()
    else {
        panic!("expected other group")
    };
    assert!(members.iter().any(|profile| profile.id == member));
    assert!(
        matches!(conversation_route(&db, &member_direct).unwrap(), Some(ConversationRoute::Direct(profile)) if profile.id == member)
    );
    assert!(management::add_member(&mut db, &direct, PRIMARY_BOT_ID, "Revisor de grupo").is_err());
    assert_eq!(
        management::add_member(&mut db, &group_chat, PRIMARY_BOT_ID, "revisor de grupo")
            .unwrap()["added"],
        true
    );
    assert_eq!(
        management::add_member(&mut db, &group_chat, PRIMARY_BOT_ID, "Revisor de grupo")
            .unwrap()["added"],
        false
    );
    let added = snapshot(&db).unwrap();
    assert_eq!(added.bots.len(), bot_count);
    assert!(added
        .groups
        .iter()
        .all(|group| group.member_bot_ids.contains(&member)));
}

#[test]
fn model_selection_updates_the_saved_bot_without_overwriting_its_profile() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let id = create_bot(&mut db, "Especialista");
    update_self(&db, &id, SelfDocument::Memory, "Preferência registrada").unwrap();
    let before = snapshot(&db)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.id == id)
        .unwrap();
    let reserve = ModelChoice {
        account: "other".into(),
        model: "backup".into(),
        ..creation_model()
    };
    let selected = ModelChoice {
        fallback: Some(Box::new(reserve)),
        ..creation_model()
    };
    let result = update_model(&mut db, &id, Some(&selected)).unwrap();
    assert_eq!(
        result.bots.into_iter().find(|bot| bot.id == id).unwrap(),
        BotProfile {
            model: Some(selected.clone()),
            ..before.clone()
        }
    );
    let invalid = ModelChoice {
        fallback: Some(Box::new(creation_model())),
        ..creation_model()
    };
    assert!(update_model(&mut db, &id, Some(&invalid)).is_err());
    let result = update_model(&mut db, &id, None).unwrap();
    assert_eq!(
        result.bots.into_iter().find(|bot| bot.id == id).unwrap(),
        before
    );
}

#[test]
fn jarvito_creates_once_even_when_the_tool_call_changes_on_retry() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let other = create_bot(&mut db, "Outra pessoa");
    let other_chat =
        open_conversation(&mut db, home.path(), BotChatTarget::Bot(other.clone())).unwrap();
    let jarvito_chat = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    let mut origin = creation::Origin {
        conversation_id: &other_chat,
        turn_id: "turn",
        tool_id: "call",
        actor_id: &other,
    };
    let request = requested_bot("Revisora");
    let choice = creation_model();
    assert!(creation::create(&mut db, home.path(), &origin, &request, &choice).is_err());
    origin.actor_id = PRIMARY_BOT_ID;
    assert!(creation::create(&mut db, home.path(), &origin, &request, &choice).is_err());
    origin.conversation_id = &jarvito_chat;
    assert!(creation::replay(&db, &origin, &request).unwrap().is_none());
    let first = creation::create(&mut db, home.path(), &origin, &request, &choice).unwrap();
    assert!(first.created);
    assert!(!first.added_to_group);
    assert!(creation::create(&mut db, home.path(), &origin, &requested_bot("Outro pedido"), &choice).is_err());
    origin.tool_id = "different-call";
    let replay = creation::create(&mut db, home.path(), &origin, &request, &choice).unwrap();
    assert_eq!(first.bot_id, replay.bot_id);
    assert!(!replay.created);
    assert_eq!(count(&db, "bot_creations"), 1);
    assert!(creation::replay(&db, &origin, &request).unwrap().is_some());
    db.execute("DELETE FROM bots WHERE id=?1", [&first.bot_id])
        .unwrap();
    assert!(creation::create(&mut db, home.path(), &origin, &request, &choice).is_err());
}

#[test]
fn group_creation_checks_the_current_admin_and_rolls_back_if_membership_fails() {
    use crate::agent::workflow::catalog::Capability;
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let admin = create_bot(&mut db, "Admin");
    let scope = BotToolScope {
        capability: Capability::WriteFiles,
        denied_tools: vec!["mcp_*".into()],
    };
    db.execute(
        "UPDATE bots SET tool_scope=?1 WHERE id=?2",
        params![serde_json::to_string(&scope).unwrap(), admin],
    )
    .unwrap();
    let group = save_group(
        &mut db,
        home.path(),
        SaveBotGroupInput {
            id: None,
            workspace_id: None,
            path: Some(group_folder(home.path(), "Equipe criação")),
            name: "Equipe criação".into(),
            admin_bot_id: admin.clone(),
            member_bot_ids: vec![admin.clone(), PRIMARY_BOT_ID.into()],
            section_id: None,
            import_bot_ids: vec![],
        },
    )
    .unwrap()
    .groups
    .remove(0);
    let chat =
        open_conversation(&mut db, home.path(), BotChatTarget::Group(group.id.clone())).unwrap();
    let mut origin = creation::Origin {
        conversation_id: &chat,
        turn_id: "turn",
        tool_id: "call",
        actor_id: PRIMARY_BOT_ID,
    };
    let request = requested_bot("Revisora");
    let model = creation_model();
    let before = count(&db, "bots");
    assert!(creation::create(&mut db, home.path(), &origin, &request, &model).is_err());
    origin.actor_id = &admin;
    db.execute_batch("CREATE TEMP TRIGGER fail_join BEFORE INSERT ON bot_group_members BEGIN SELECT RAISE(ABORT, 'fixture'); END;").unwrap();
    assert!(creation::create(&mut db, home.path(), &origin, &request, &model).is_err());
    assert_eq!(count(&db, "bots"), before);
    db.execute_batch("DROP TRIGGER fail_join;").unwrap();
    let result = creation::create(&mut db, home.path(), &origin, &request, &model).unwrap();
    assert!(result.added_to_group);
    let Some(ConversationRoute::Group { members, .. }) = conversation_route(&db, &chat).unwrap()
    else {
        panic!("the same group remains attached to its chat");
    };
    let created = members.iter().find(|bot| bot.id == result.bot_id).unwrap();
    assert_eq!(created.tool_scope, Some(scope));
    assert_eq!(created.model, Some(model.clone()));
    assert_eq!(created.instructions, request.instructions.unwrap());
    assert!(created.conversation_id.is_none());
    db.execute(
        "UPDATE bot_groups SET admin_bot_id=?1 WHERE project_id=?2",
        params![PRIMARY_BOT_ID, group.id],
    )
    .unwrap();
    origin.tool_id = "another";
    assert!(creation::create(&mut db, home.path(), &origin, &requested_bot("Depois da troca"), &model).is_err());
}

#[test]
fn migrates_legacy_records_and_app_history_without_losing_project_configuration() {
    let (home, mut db) = fixture();
    let root = crate::data_dir::root(home.path());
    let app_data = home.path().join("app-data");
    let legacy = input("Bot trazido");
    let choices = json!({"account":"provider","model":"old-model","reasoning":null});
    let replacement = json!({"account":"provider","model":"new-model","reasoning":null});
    let catalog = json!({
        "revision": 4,
        "agents": [{
            "id": CUSTOM,
            "name": legacy.name,
            "description": legacy.description,
            "instructions": legacy.instructions,
            "usage": "mixed",
            "capability": "read_only",
            "deniedTools": ["mcp_*"],
            "model": choices,
            "appearance": {"icon":"bot","color":"purple"}
        }],
        "flows": []
    });
    fs::write(root.join("workflow-catalog.json"), catalog.to_string()).unwrap();
    fs::write(
        root.join("agents.json"),
        json!({"complete/planner":choices}).to_string(),
    )
    .unwrap();
    let source = serde_json::from_value(choices).unwrap();
    let target = serde_json::from_value(replacement).unwrap();
    crate::model_bindings::replace(&db, "builtin:complete/planner", &source, &target).unwrap();
    crate::model_bindings::replace(
        &db,
        &format!("chat:{CONVERSATION}:agent:standard/builder"),
        &source,
        &target,
    )
    .unwrap();
    let project_path = home.path().join("source");
    fs::create_dir(&project_path).unwrap();
    stash(&project_path, "AGENTS.md");
    db.execute(
        "INSERT INTO workspaces(id,name) VALUES(?1,'Trabalho')",
        [WORKSPACE],
    )
    .unwrap();
    db.execute(
        "INSERT INTO projects(id,workspace_id,name,path,icon,color) VALUES(?1,?2,'Projeto anterior',?3,'book','green')",
        params![PROJECT, WORKSPACE, project_path.to_str().unwrap()],
    ).unwrap();
    db.execute(
        "INSERT INTO project_repositories(id,project_id,path,name,reference_branch) VALUES('repo',?1,'/work/repo','Repo','main')",
        [PROJECT],
    ).unwrap();
    db.execute(
        "INSERT INTO project_learning(project_id,data) VALUES(?1,'{}')",
        [PROJECT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO http_settings(project_id,payload) VALUES(?1,'keep')",
        [PROJECT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Histórico antigo')",
        params![CONVERSATION, PROJECT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO conversation_unread(conversation_id,event_key) VALUES(?1,'legacy')",
        [CONVERSATION],
    )
    .unwrap();
    db.execute(
        "INSERT INTO http_drafts(id,conversation_id,payload) VALUES('draft',?1,'legacy')",
        [CONVERSATION],
    )
    .unwrap();
    db.execute(
        "INSERT INTO http_runs(id,conversation_id,created_at,payload) VALUES('run',?1,0,'legacy')",
        [CONVERSATION],
    )
    .unwrap();
    db.execute("INSERT INTO conversation_agent_models(conversation_id,agent_key,choice) VALUES(?1,'old','legacy')", [CONVERSATION]).unwrap();
    db.execute(
        "INSERT INTO navigation_selection(id,workspace_id,project_id,conversation_id) VALUES(1,?1,?2,?3)",
        params![WORKSPACE, PROJECT, CONVERSATION],
    ).unwrap();
    library::companion::ensure_global(&mut db, home.path()).unwrap();
    let global = library::companion::GLOBAL_CONVERSATION_ID;
    let global_journal = root.join(format!("sessions/{GLOBAL_PROJECT_ID}/{global}.jsonl"));
    stash(&root, &format!("sessions/{PROJECT}/{CONVERSATION}.jsonl"));
    stash(&root, &format!("workflows/{CONVERSATION}/worker.jsonl"));
    stash(
        &root,
        &format!("attachments/{CONVERSATION}/attachment/content"),
    );
    stash(&root, "context-mode/scoped/data.db");
    stash(&root, "terminals/state.json");
    stash(&root, "muse/data/session.jsonl");
    stash(&root, "muse/config/muse/auth.json");
    stash(&root, &format!("http/{PROJECT}/runs/run/body"));
    stash(&root, &format!("http/{PROJECT}/files/asset"));
    stash(&app_data, "browser-tabs.json");
    stash(&app_data, "extension-preferences.json");

    assert_eq!(snapshot(&db).unwrap().migration, MigrationStatus::Pending);
    migration::migrate(&mut db, home.path(), Some(&app_data)).unwrap();
    let result = snapshot(&db).unwrap();
    assert_eq!(result.migration, MigrationStatus::Completed);
    assert!(result.bots[0].is_default);
    assert_eq!(result.bots[0].name, "Muti");
    assert_eq!(result.bots[0].appearance.color, "accent");
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].id, PROJECT);
    assert_eq!(result.groups[0].workspace_id, WORKSPACE);
    assert_eq!(result.groups[0].name, "Projeto anterior");
    assert_eq!(result.groups[0].member_bot_ids, vec![PRIMARY_BOT_ID]);
    assert_eq!(result.groups[0].admin_bot_id, PRIMARY_BOT_ID);
    let imported = result.bots.iter().find(|bot| bot.id == CUSTOM).unwrap();
    assert_eq!(imported.instructions, "Instrução do usuário");
    assert_eq!(imported.appearance.color, "purple");
    assert_eq!(imported.model, Some(source));
    let scope = imported.tool_scope.as_ref().unwrap();
    assert_eq!(scope.capability, Capability::ReadOnly);
    assert_eq!(scope.denied_tools, vec!["mcp_*"]);
    assert!(serde_json::to_value(imported)
        .unwrap()
        .get("toolScope")
        .is_none());
    let planner = result
        .bots
        .iter()
        .find(|bot| bot.id == "builtin:planner")
        .unwrap();
    assert_eq!(planner.model, Some(target));
    assert!(result.bots.iter().all(|bot| bot.id != "builtin:video"));
    for table in [
        "conversations",
        "conversation_unread",
        "conversation_agent_models",
        "http_drafts",
        "http_runs",
    ] {
        assert_eq!(count(&db, table), 0, "{table}");
    }
    assert_eq!(count(&db, "provider_model_bindings"), 1);
    assert_eq!(count(&db, "project_repositories"), 1);
    assert_eq!(count(&db, "project_learning"), 1);
    assert_eq!(count(&db, "http_settings"), 1);
    let selected: Option<String> = db
        .query_row(
            "SELECT conversation_id FROM navigation_selection WHERE id=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(selected, None);
    for path in [
        "sessions",
        "workflows",
        "context-mode",
        "attachments",
        "terminals",
        "muse/data",
        ".legacy-bots-migration",
    ] {
        assert!(!root.join(path).exists(), "{path}");
    }
    assert!(!app_data.join("browser-tabs.json").exists());
    assert!(app_data.join("extension-preferences.json").exists());
    assert!(root.join("muse/config/muse/auth.json").exists());
    assert!(root.join(format!("http/{PROJECT}/files/asset")).exists());
    assert!(!root.join(format!("http/{PROJECT}/runs")).exists());
    assert!(project_path.join("AGENTS.md").exists());
    assert!(!global_journal.exists());

    let reopened = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    assert_eq!(reopened, global);
    assert!(global_journal.is_file());
    assert!(matches!(
        conversation_route(&db, global).unwrap(),
        Some(ConversationRoute::Direct(bot)) if bot.id == PRIMARY_BOT_ID
    ));
    drop(db);
    let mut db = Connection::open(crate::persistence::database_path(home.path())).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    migration::migrate(&mut db, home.path(), Some(&app_data)).unwrap();
    assert_eq!(count(&db, "conversations"), 1);
    assert!(global_journal.is_file());
    assert_eq!(
        snapshot(&db).unwrap().bots[0].conversation_id.as_deref(),
        Some(global)
    );
}

#[test]
fn resumes_staging_and_never_resets_new_chats_when_finishing_cleanup() {
    let (home, mut db) = fixture();
    let root = crate::data_dir::root(home.path());
    stash(&root, "sessions/private.jsonl");
    stash(&root, "workflows/private.jsonl");
    stash(&root, ".legacy-bots-migration/workflows/conflict");
    assert!(migration::migrate(&mut db, home.path(), None).is_err());
    assert_eq!(snapshot(&db).unwrap().migration, MigrationStatus::Pending);
    assert!(root
        .join(".legacy-bots-migration/sessions/private.jsonl")
        .exists());
    assert!(root.join("workflows/private.jsonl").exists());
    fs::remove_dir_all(root.join(".legacy-bots-migration/workflows")).unwrap();
    migration::migrate(&mut db, home.path(), None).unwrap();
    assert!(!root.join(".legacy-bots-migration").exists());
    let chat = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    let journal = library::conversation_journal_path(&db, home.path(), &chat).unwrap();
    stash(&root, ".legacy-bots-migration/sessions/remaining");
    db.execute("UPDATE bot_migration SET phase='cleaning'", [])
        .unwrap();
    migration::migrate(&mut db, home.path(), None).unwrap();
    assert!(journal.is_file());
    assert!(conversation_route(&db, &chat).unwrap().is_some());
    assert!(!root.join(".legacy-bots-migration").exists());
}

#[cfg(unix)]
#[test]
fn quarantines_a_redirected_history_entry_without_following_it() {
    let (home, mut db) = fixture();
    let external = tempfile::tempdir().unwrap();
    stash(external.path(), "user-owned.jsonl");
    let root = crate::data_dir::root(home.path());
    std::os::unix::fs::symlink(external.path(), root.join("sessions")).unwrap();
    migration::migrate(&mut db, home.path(), None).unwrap();
    assert!(!root.join("sessions").exists());
    assert!(external.path().join("user-owned.jsonl").is_file());
}

#[test]
fn profile_edits_and_self_state_preserve_each_others_fields_and_sections() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let result = save_section(
        &mut db,
        SaveBotSectionInput {
            id: None,
            name: "Equipe".into(),
        },
    )
    .unwrap();
    let section = &result.sections[0].id;
    let id = create_bot(&mut db, "Especialista");
    move_sidebar(&mut db, BotChatTarget::Bot(id.clone()), Some(section), None).unwrap();
    update_self(&db, &id, SelfDocument::Soul, "Sou metódico.").unwrap();
    update_self(&db, &id, SelfDocument::Memory, "Preferência registrada").unwrap();
    let mut edited = input("Especialista");
    edited.id = Some(id.clone());
    edited.section_id = Some("seção de uma edição anterior".into());
    edited.instructions = "Nova instrução do usuário".into();
    edited.appearance.shape = "triangle".into();
    edited.appearance.color = "#1B9F83".into();
    let result = save_profile(&mut db, home.path(), edited).unwrap();
    let bot = result.bots.iter().find(|bot| bot.id == id).unwrap();
    assert_eq!(bot.section_id.as_ref(), Some(section));
    assert_eq!(bot.soul, "Sou metódico.");
    assert_eq!(bot.memory, "Preferência registrada");
    assert_eq!(bot.instructions, "Nova instrução do usuário");
    assert!(result.bots[0].memory.is_empty());

    let mut selected: Value = json!({
        "id":id,"name":"Especialista","description":"",
        "instructions":"Nova instrução do usuário",
        "appearance":{"shape":"hexagon","color":"green","eyes":"sleepy"},"memory":""
    });
    let result = save_profile(&mut db, home.path(), serde_json::from_value(selected.clone()).unwrap()).unwrap();
    let bot = result.bots.iter().find(|bot| bot.id == id).unwrap();
    assert_eq!(bot.soul, "Sou metódico.");
    assert!(bot.memory.is_empty());
    assert_eq!(bot.section_id.as_ref(), Some(section));
    selected["appearance"]["color"] = json!("url(https://unsafe.example)");
    assert!(save_profile(&mut db, home.path(), serde_json::from_value(selected).unwrap()).is_err());
    assert!(update_self(
        &db,
        &id,
        SelfDocument::Memory,
        &"x".repeat(MAX_DOCUMENT + 1)
    )
    .is_err());
}

fn move_sidebar(
    db: &mut Connection,
    target: BotChatTarget,
    section_id: Option<&str>,
    before: Option<BotChatTarget>,
) -> Result<BotsSnapshot, PersistenceError> {
    navigation::move_entry(
        db,
        serde_json::from_value(json!({
            "target": target, "sectionId": section_id, "before": before
        }))
        .unwrap(),
    )
}

fn create_section(db: &mut Connection, name: &str) -> String {
    save_section(
        db,
        SaveBotSectionInput {
            id: None,
            name: name.into(),
        },
    )
    .unwrap()
    .sections
    .into_iter()
    .find(|section| section.name == name)
    .unwrap()
    .id
}

#[test]
fn navigation_upgrades_existing_roster_then_preserves_moves_across_reload_and_creations() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let zulu = create_bot(&mut db, "Zulu");
    let alpha = create_bot(&mut db, "Alfa");
    let group = save_group(
        &mut db,
        home.path(),
        SaveBotGroupInput {
            id: None,
            workspace_id: None,
            path: Some(group_folder(home.path(), "Equipe")),
            name: "Equipe".into(),
            admin_bot_id: PRIMARY_BOT_ID.into(),
            member_bot_ids: vec![PRIMARY_BOT_ID.into()],
            section_id: None,
            import_bot_ids: vec![],
        },
    )
    .unwrap()
    .groups
    .remove(0)
    .id;
    let first = create_section(&mut db, "Primeira");
    let second = create_section(&mut db, "Segunda");
    db.execute_batch("DROP TRIGGER bot_sidebar_for_bot; DROP TRIGGER bot_sidebar_for_group; DROP TABLE bot_sidebar_order;").unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();

    let zulu = BotChatTarget::Bot(zulu);
    let alpha = BotChatTarget::Bot(alpha);
    let group = BotChatTarget::Group(group);
    let custom_order =
        |snapshot: &BotsSnapshot| {
            snapshot.order.iter().filter(|target| {
            !matches!(target, BotChatTarget::Bot(id) if id.starts_with("builtin:"))
        }).cloned().collect::<Vec<_>>()
        };
    let upgraded = snapshot(&db).unwrap();
    assert_eq!(
        upgraded.order.len() + 1,
        upgraded.bots.len() + upgraded.groups.len()
    );
    assert_eq!(
        custom_order(&upgraded),
        [alpha.clone(), zulu.clone(), group.clone()]
    );
    let moved = move_sidebar(&mut db, group.clone(), None, Some(zulu.clone())).unwrap();
    assert_eq!(
        custom_order(&moved),
        [alpha.clone(), group.clone(), zulu.clone()]
    );

    move_sidebar(&mut db, zulu.clone(), Some(&first), None).unwrap();
    move_sidebar(&mut db, zulu.clone(), Some(&second), None).unwrap();
    move_sidebar(&mut db, group.clone(), Some(&second), Some(zulu.clone())).unwrap();
    assert!(move_sidebar(&mut db, alpha.clone(), Some(&first), Some(group.clone())).is_err());
    assert!(move_sidebar(
        &mut db,
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
        Some(&first),
        None
    )
    .is_err());

    let BotChatTarget::Group(id) = &group else {
        unreachable!()
    };
    let edited = save_group(
        &mut db,
        home.path(),
        SaveBotGroupInput {
            id: Some(id.clone()),
            workspace_id: None,
            path: None,
            name: "Grupo renomeado".into(),
            admin_bot_id: PRIMARY_BOT_ID.into(),
            member_bot_ids: vec![PRIMARY_BOT_ID.into()],
            section_id: Some(first),
            import_bot_ids: vec![],
        },
    )
    .unwrap();
    assert_eq!(edited.groups[0].section_id.as_ref(), Some(&second));
    assert_eq!(edited.groups[0].name, "Grupo renomeado");
    drop(db);
    let mut db = Connection::open(crate::persistence::database_path(home.path())).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    assert_eq!(snapshot(&db).unwrap(), edited);

    let detached = navigation::delete_section(&mut db, &second).unwrap();
    assert_eq!(
        custom_order(&detached),
        [alpha.clone(), group.clone(), zulu.clone()]
    );
    assert!(detached.bots.iter().all(|bot| bot.section_id.is_none()));
    assert!(detached.groups[0].section_id.is_none());
    let appended = BotChatTarget::Bot(create_bot(&mut db, "Abelha"));
    assert_eq!(
        custom_order(&snapshot(&db).unwrap()),
        [alpha.clone(), group.clone(), zulu.clone(), appended.clone()]
    );

    db.execute("DELETE FROM projects WHERE id=?1", [id])
        .unwrap();
    assert_eq!(
        custom_order(&snapshot(&db).unwrap()),
        [alpha, zulu, appended]
    );
}

#[test]
fn section_order_backfills_and_remains_stable_after_reopening() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let first = create_section(&mut db, "Zulu");
    let second = create_section(&mut db, "Alfa");
    let third = create_section(&mut db, "Equipe");
    let order = |db: &Connection| {
        snapshot(db)
            .unwrap()
            .sections
            .into_iter()
            .map(|section| section.id)
            .collect::<Vec<_>>()
    };
    db.execute_batch("DROP TRIGGER bot_sidebar_for_section; DROP TABLE bot_sidebar_section_order;")
        .unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    assert_eq!(order(&db), [first.clone(), second.clone(), third.clone()]);

    navigation::move_section(&mut db, &third, Some(&first)).unwrap();
    navigation::move_section(&mut db, &first, None).unwrap();
    assert!(navigation::move_section(&mut db, &second, Some("missing")).is_err());
    drop(db);
    let mut db = Connection::open(crate::persistence::database_path(home.path())).unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    assert_eq!(order(&db), [third.clone(), second.clone(), first.clone()]);

    let new = create_section(&mut db, "Aardvark");
    navigation::delete_section(&mut db, &second).unwrap();
    assert_eq!(order(&db), [third, first, new]);
}

#[test]
fn expanded_avatar_shapes_round_trip_with_custom_color_and_eyes() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let id = create_bot(&mut db, "Especialista");
    for (shape, eyes) in [
        ("star", "sleepy"),
        ("moon", "sleepy"),
        ("cloud", "sleepy"),
        ("drop", "sleepy"),
        ("flame", "sleepy"),
        ("pebble", "smiling"),
        ("seed", "focused"),
        ("petal", "smiling"),
        ("comet", "focused"),
    ] {
        let mut edit = input("Especialista");
        edit.id = Some(id.clone());
        edit.appearance = BotAppearance {
            shape: shape.into(),
            color: "#89B4FA".into(),
            eyes: eyes.into(),
        };
        let appearance = edit.appearance.clone();
        save_profile(&mut db, home.path(), edit).unwrap();

        let reopened = Connection::open(crate::persistence::database_path(home.path())).unwrap();
        let bot = snapshot(&reopened)
            .unwrap()
            .bots
            .into_iter()
            .find(|bot| bot.id == id)
            .unwrap();
        assert_eq!(bot.appearance, appearance);
    }
}

#[test]
fn closing_an_individual_project_chat_deletes_its_history_and_returns_to_its_group() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    db.execute_batch("DROP TABLE bot_project_chats").unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    let bot = create_bot(&mut db, "Especialista");
    let direct = open_conversation(&mut db, home.path(), BotChatTarget::Bot(bot.clone())).unwrap();
    let mut group_ids = vec![];
    let mut private_chats = vec![];
    for name in ["Primeiro projeto", "Segundo projeto"] {
        let groups = save_group(
            &mut db,
            home.path(),
            SaveBotGroupInput {
                id: None,
                workspace_id: None,
                path: Some(group_folder(home.path(), name)),
                name: name.into(),
                admin_bot_id: PRIMARY_BOT_ID.into(),
                member_bot_ids: vec![PRIMARY_BOT_ID.into()],
                section_id: None,
                import_bot_ids: vec![],
            },
        )
        .unwrap();
        let project = groups.groups.iter().find(|group| group.name == name).unwrap();
        assert!(open_project_chat(&mut db, home.path(), &project.id, &bot).is_err());
        let group_chat = open_conversation(&mut db, home.path(), BotChatTarget::Group(project.id.clone())).unwrap();
        assert!(open_project_chat(&mut db, home.path(), &project.id, "missing").is_err());
        let chat = open_project_chat(&mut db, home.path(), &project.id, &bot).unwrap();
        assert_ne!(chat, group_chat);
        assert_ne!(chat, direct);
        library::companion::validate_conversation_scope(&db, home.path(), &chat, &project.id).unwrap();
        assert!(matches!(conversation_route(&db, &chat).unwrap(), Some(ConversationRoute::Direct(profile)) if profile.id == bot));
        let group = snapshot(&db).unwrap().groups.into_iter().find(|group| group.id == project.id).unwrap();
        assert_eq!(group.member_bot_ids, [PRIMARY_BOT_ID]);
        assert_eq!(group.bot_chats, [ProjectBotChat { bot_id: bot.clone(), conversation_id: chat.clone(), open: true }]);
        group_ids.push(project.id.clone());
        private_chats.push(chat);
    }
    assert_ne!(private_chats[0], private_chats[1]);
    let chat = &private_chats[0];
    let path = library::conversation_journal_path(&db, home.path(), chat).unwrap();
    let group = snapshot(&db).unwrap().groups.into_iter().find(|group| group.id == group_ids[0]).unwrap();
    db.execute(
        "INSERT INTO navigation_selection (id, workspace_id, project_id, conversation_id) VALUES (1, ?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET workspace_id=excluded.workspace_id, project_id=excluded.project_id, conversation_id=excluded.conversation_id",
        params![group.workspace_id, group.id, chat],
    ).unwrap();
    library::deletion::delete(&mut db, home.path(), &library::deletion::DeleteTarget::Conversation(chat.clone())).unwrap();
    assert!(!path.exists());
    assert!(conversation_route(&db, chat).unwrap().is_none());
    let selected: String = db.query_row("SELECT conversation_id FROM navigation_selection", [], |row| row.get(0)).unwrap();
    assert_eq!(Some(selected), group.conversation_id);
    let reopened = open_project_chat(&mut db, home.path(), &group_ids[0], &bot).unwrap();
    assert_ne!(&reopened, chat);
    assert!(conversation_route(&db, &private_chats[1]).unwrap().is_some());

    library::deletion::delete(&mut db, home.path(), &library::deletion::DeleteTarget::Bot(bot)).unwrap();
    assert!(!path.exists());
    assert!(private_chats.iter().chain([&direct, &reopened]).all(|chat| conversation_route(&db, chat).unwrap().is_none()));
    assert!(snapshot(&db).unwrap().groups.iter().all(|group| group.bot_chats.is_empty() && group.conversation_id.is_some()));
}

#[test]
fn group_admin_must_stay_a_member_and_project_chat_only_routes_current_members() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let id = create_bot(&mut db, "Especialista");
    let result = save_group(
        &mut db,
        home.path(),
        SaveBotGroupInput {
            id: None,
            workspace_id: None,
            path: Some(group_folder(home.path(), "Equipe")),
            name: "Equipe".into(),
            admin_bot_id: id.clone(),
            member_bot_ids: vec![id.clone()],
            section_id: None,
            import_bot_ids: vec![],
        },
    )
    .unwrap();
    let group = &result.groups[0];
    assert!(Path::new(&group.path).is_dir());
    assert_eq!(group.member_bot_ids, vec![PRIMARY_BOT_ID, id.as_str()]);
    assert_eq!(&group.admin_bot_id, &id);
    let group_id = group.id.clone();
    let group_input = |members| SaveBotGroupInput {
        id: Some(group_id.clone()),
        workspace_id: None,
        path: None,
        name: "Equipe".into(),
        admin_bot_id: id.clone(),
        member_bot_ids: members,
        section_id: None,
        import_bot_ids: vec![],
    };
    assert!(save_group(
        &mut db,
        home.path(),
        group_input(vec![PRIMARY_BOT_ID.into()])
    )
    .is_err());
    assert!(save_group(
        &mut db,
        home.path(),
        group_input(vec![id.clone(), "stale".into()])
    )
    .is_err());
    save_group(&mut db, home.path(), group_input(vec![id.clone()])).unwrap();
    let target = || BotChatTarget::Group(group_id.clone());
    let group_chat = open_conversation(&mut db, home.path(), target()).unwrap();
    assert_eq!(
        open_conversation(&mut db, home.path(), target()).unwrap(),
        group_chat
    );
    library::companion::validate_conversation_scope(&db, home.path(), &group_chat, &group_id)
        .unwrap();
    assert!(matches!(
        conversation_route(&db, &group_chat).unwrap(),
        Some(ConversationRoute::Group { admin_bot_id, members })
            if admin_bot_id == id && members.iter().map(|bot| &bot.id).eq([&id])
    ));
    assert!(library::deletion::delete(
        &mut db,
        home.path(),
        &library::deletion::DeleteTarget::Bot(id.clone())
    )
    .is_err());
    library::deletion::delete(
        &mut db,
        home.path(),
        &library::deletion::DeleteTarget::Project(group_id),
    )
    .unwrap();
    assert_eq!(snapshot(&db).unwrap().groups.len(), 0);

    let specialist =
        open_conversation(&mut db, home.path(), BotChatTarget::Bot(id.clone())).unwrap();
    let jarvito = open_conversation(
        &mut db,
        home.path(),
        BotChatTarget::Bot(PRIMARY_BOT_ID.into()),
    )
    .unwrap();
    assert_ne!(specialist, jarvito);
    let journal = library::conversation_journal_path(&db, home.path(), &specialist).unwrap();
    library::deletion::delete(
        &mut db,
        home.path(),
        &library::deletion::DeleteTarget::Bot(id.clone()),
    )
    .unwrap();
    assert!(!journal.exists());
    assert!(conversation_route(&db, &specialist).unwrap().is_none());
    assert!(conversation_route(&db, &jarvito).unwrap().is_some());
    assert!(library::deletion::delete(
        &mut db,
        home.path(),
        &library::deletion::DeleteTarget::Bot(PRIMARY_BOT_ID.into())
    )
    .is_err());
}

fn group_folder(home: &Path, name: &str) -> String {
    let root = home.join(name);
    fs::create_dir_all(&root).unwrap();
    fs::canonicalize(&root).unwrap().to_str().unwrap().into()
}

#[test]
fn groups_have_owned_profiles_and_import_configuration_without_sharing_conversations() {
    let (home, mut db) = fixture();
    let home = home.path();
    migration::migrate(&mut db, home, None).unwrap();
    fs::write(crate::data_dir::root(home).join("system.json"), r#"{"userDisplayName":"Paulo"}"#).unwrap();
    let direct = open_conversation(&mut db, home, BotChatTarget::Bot(PRIMARY_BOT_ID.into())).unwrap();
    let create_group = |db: &mut Connection, name: &str, path: Option<String>| {
        management::save_group_profile(db, home, &direct, PRIMARY_BOT_ID, serde_json::from_value(
            json!({"name":name,"path":path})
        ).unwrap())
    };
    assert!(create_group(&mut db, "Sem raiz", None).is_err());
    let create = |db: &mut Connection, name: &str| {
        create_group(db, name, Some(group_folder(home, name))).unwrap()["groupId"].as_str().unwrap().to_owned()
    };
    let source = create(&mut db, "Pesquisa");
    let target = create(&mut db, "Produto");
    let root = |db: &mut Connection, id: &str| open_conversation(db, home, BotChatTarget::Group(id.into())).unwrap();
    let source_chat = root(&mut db, &source);
    let target_chat = root(&mut db, &target);
    let welcome = snapshot(&db).unwrap().groups.into_iter().find(|group| group.id == source).unwrap().welcome.unwrap();
    assert_eq!(welcome.bot_id, PRIMARY_BOT_ID);
    assert_eq!(welcome.recipient_name, "Paulo");

    let global = save_profile(&mut db, home, input("Construtor global")).unwrap().bots.into_iter().find(|bot| bot.name == "Construtor global").unwrap();
    let group_bot = |db: &mut Connection, project: &str, name: &str| {
        let mut draft = input(name);
        draft.scope = Some(ScopeInput::Group { project_id: project.into() });
        save_profile(db, home, draft).unwrap().bots.into_iter().find(|bot| bot.name == name && bot.scope_project_id.as_deref() == Some(project)).unwrap()
    };
    let local = group_bot(&mut db, &source, "Construtor");
    let distinct = group_bot(&mut db, &target, "Construtor");
    let original = group_bot(&mut db, &source, "Revisor fiscal");
    update_self(&db, &original.id, SelfDocument::Memory, "Conhecimento que fica no grupo de origem").unwrap();
    assert_ne!(local.id, distinct.id);
    assert!(!workspace::directory(home).join(workspace::key(&local.id)).exists());
    assert!(workspace::directory(home).join(workspace::key(&global.id)).join("artifacts").is_dir());
    assert!(open_conversation(&mut db, home, BotChatTarget::Bot(local.id.clone())).is_err());
    assert!(open_project_chat(&mut db, home, &target, &local.id).is_err());
    assert!(open_project_chat(&mut db, home, &target, &global.id).is_ok());
    assert!(open_project_chat(&mut db, home, &source, &local.id).is_ok());
    assert!(management::add_member(&mut db, &target_chat, PRIMARY_BOT_ID, "Revisor fiscal").is_err());

    let request = || serde_json::from_value(json!({"sourceGroup":"Pesquisa","botName":"Revisor fiscal","groupId":target})).unwrap();
    assert!(management::import_bot(&mut db, &source_chat, PRIMARY_BOT_ID, request()).is_err());
    let copied = management::import_bot(&mut db, &target_chat, PRIMARY_BOT_ID, request()).unwrap();
    let copied_id = copied["botId"].as_str().unwrap();
    assert_ne!(copied_id, original.id);
    let roster = snapshot(&db).unwrap();
    let profile = roster.bots.into_iter().find(|bot| bot.id == copied_id).unwrap();
    assert_eq!(profile.instructions, original.instructions);
    assert!(profile.memory.is_empty());
    assert!(profile.conversation_id.is_none());
    assert!(roster.groups.iter().find(|group| group.id == target).unwrap().member_bot_ids.contains(&profile.id));
    library::deletion::delete(&mut db, home, &library::deletion::DeleteTarget::Project(source.clone())).unwrap();
    let saved = snapshot(&db).unwrap();
    assert!(saved.bots.iter().any(|bot| bot.id == copied_id));
    assert!(!saved.bots.iter().any(|bot| bot.id == original.id));
    assert!(home.join("Pesquisa").is_dir());
}

#[test]
fn moving_a_global_profile_preserves_other_groups_and_their_conversations() {
    let (home, mut db) = fixture();
    let home = home.path();
    migration::migrate(&mut db, home, None).unwrap();

    let name = "Planejador de entregas";
    let mut planner = input(name);
    planner.memory = Some("Memória do chat direto".into());
    planner.computer_use_enabled = Some(true);
    let original = save_profile(&mut db, home, planner)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.name == name)
        .unwrap();
    let direct_chat =
        open_conversation(&mut db, home, BotChatTarget::Bot(original.id.clone())).unwrap();
    let create_group = |db: &mut Connection, name: &str, admin: &str| {
        save_group(db, home, SaveBotGroupInput {
            id: None,
            workspace_id: None,
            path: Some(group_folder(home, name)),
            name: name.into(),
            admin_bot_id: admin.into(),
            member_bot_ids: vec![admin.into()],
            section_id: None,
            import_bot_ids: vec![],
        }).unwrap().groups.into_iter().find(|group| group.name == name).unwrap()
    };
    let source = create_group(&mut db, "Bug Report", &original.id);
    let destination = create_group(&mut db, "Movarte", PRIMARY_BOT_ID);
    let tab_only = create_group(&mut db, "Pesquisa", PRIMARY_BOT_ID);
    for group in [&source, &destination, &tab_only] {
        open_conversation(&mut db, home, BotChatTarget::Group(group.id.clone())).unwrap();
    }
    let mut same_name = input(name);
    same_name.scope = Some(ScopeInput::Group { project_id: source.id.clone() });
    save_profile(&mut db, home, same_name).unwrap();

    let prior_chat = open_project_chat(&mut db, home, &source.id, &original.id).unwrap();
    let separate_chat = open_project_chat(&mut db, home, &tab_only.id, &original.id).unwrap();
    let journal = library::session_path(home, &source.id, &prior_chat, false).unwrap();
    let prior_history = fs::read(&journal).unwrap();
    let move_to_destination = |db: &mut Connection| {
        let mut edit = input(name);
        edit.id = Some(original.id.clone());
        edit.description = "Planeja o projeto Movarte".into();
        edit.scope = Some(ScopeInput::Group { project_id: destination.id.clone() });
        save_profile(db, home, edit).unwrap()
    };
    let moved = move_to_destination(&mut db);

    let group = |id: &str| moved.groups.iter().find(|group| group.id == id).unwrap();
    let profile = |id: &str| moved.bots.iter().find(|bot| bot.id == id).unwrap();
    let destination_group = group(&destination.id);
    assert!(destination_group.member_bot_ids.contains(&original.id));
    assert_eq!(profile(&original.id).scope_project_id.as_deref(), Some(destination.id.as_str()));
    assert_eq!(profile(&original.id).memory, "Memória do chat direto");
    assert_eq!(profile(&original.id).conversation_id.as_deref(), Some(direct_chat.as_str()));
    assert!(open_conversation(&mut db, home, BotChatTarget::Bot(original.id.clone())).is_err());

    let source_group = group(&source.id);
    let replacement = profile(&source_group.admin_bot_id);
    assert_eq!(source_group.member_bot_ids[1], replacement.id);
    assert_eq!(source_group.welcome.as_ref().unwrap().bot_id, replacement.id);
    assert_eq!(replacement.name, format!("{name} (2)"));
    assert_eq!(replacement.scope_project_id.as_deref(), Some(source.id.as_str()));
    assert_eq!(replacement.description, original.description);
    assert!(replacement.computer_use_enabled);
    assert!(replacement.memory.is_empty());
    assert_eq!(source_group.bot_chats, [ProjectBotChat { bot_id: replacement.id.clone(), conversation_id: prior_chat.clone(), open: true }]);
    assert!(matches!(conversation_route(&db, &prior_chat).unwrap(), Some(ConversationRoute::Direct(bot)) if bot.id == replacement.id));
    assert_eq!(fs::read(journal).unwrap(), prior_history);

    let tab_only_group = group(&tab_only.id);
    let private_tab = &tab_only_group.bot_chats[0];
    assert_eq!(private_tab.conversation_id, separate_chat);
    assert_eq!(profile(&private_tab.bot_id).scope_project_id.as_deref(), Some(tab_only.id.as_str()));
    assert!(!tab_only_group.member_bot_ids.contains(&private_tab.bot_id));
    assert!(open_project_chat(&mut db, home, &source.id, &original.id).is_err());
    assert_eq!(move_to_destination(&mut db).bots.len(), moved.bots.len());
}

#[test]
fn direct_bot_directories_are_isolated_and_deleted_with_their_artifacts() {
    let (home, mut db) = fixture();
    let home = home.path();
    migration::migrate(&mut db, home, None).unwrap();
    let state = AppState::default();
    let direct = open_conversation(&mut db, home, BotChatTarget::Bot(PRIMARY_BOT_ID.into())).unwrap();
    let other = save_profile(&mut db, home, input("Direto")).unwrap().bots.into_iter().find(|bot| bot.name == "Direto").unwrap();
    let chat = open_conversation(&mut db, home, BotChatTarget::Bot(other.id.clone())).unwrap();
    let (_, main_root) = library::agent_location(&state, home, &direct).unwrap();
    let (_, other_root) = library::agent_location(&state, home, &chat).unwrap();
    assert_ne!(main_root, other_root);
    fs::write(other_root.join("mcp-output.txt"), "output").unwrap();
    let artifact = library::new_id().unwrap();
    workspace::mirror_artifact(home, &other.id, &artifact, 1, "entrega.txt", b"entrega").unwrap();
    let file = other_root.join("artifacts").join(artifact).join("1").join("entrega.txt");
    assert_eq!(fs::read(file).unwrap(), b"entrega");
    library::deletion::delete(&mut db, home, &library::deletion::DeleteTarget::Bot(other.id)).unwrap();
    assert!(!other_root.exists());
    assert!(main_root.join("artifacts").is_dir());
}

#[test]
fn a_section_keeps_its_folded_state_across_database_connections() {
    let (home, mut db) = fixture();
    migration::migrate(&mut db, home.path(), None).unwrap();
    let roster = save_section(&mut db, SaveBotSectionInput { id: None, name: "Trabalho".into() }).unwrap();
    let section = &roster.sections[0].id;
    let chat = open_conversation(&mut db, home.path(), BotChatTarget::Bot(PRIMARY_BOT_ID.into())).unwrap();
    management::change_section(&mut db, &chat, PRIMARY_BOT_ID, section, Some("Entregas".into()), Some(true)).unwrap();
    drop(db);
    let db = Connection::open(crate::persistence::database_path(home.path())).unwrap();
    let roster = snapshot(&db).unwrap();
    assert!(roster.sections[0].collapsed);
    assert_eq!(roster.sections[0].name, "Entregas");
}
