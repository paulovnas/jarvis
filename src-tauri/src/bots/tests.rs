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
    }
}

fn create_bot(db: &mut Connection, name: &str) -> String {
    save_profile(db, input(name))
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.name == name)
        .unwrap()
        .id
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
    assert!(creation::create(&mut db, &origin, &request, &choice).is_err());
    origin.actor_id = PRIMARY_BOT_ID;
    assert!(creation::create(&mut db, &origin, &request, &choice).is_err());
    origin.conversation_id = &jarvito_chat;
    assert!(creation::replay(&db, &origin, &request).unwrap().is_none());
    let first = creation::create(&mut db, &origin, &request, &choice).unwrap();
    assert!(first.created);
    assert!(!first.added_to_group);
    assert!(creation::create(&mut db, &origin, &requested_bot("Outro pedido"), &choice).is_err());
    origin.tool_id = "different-call";
    let replay = creation::create(&mut db, &origin, &request, &choice).unwrap();
    assert_eq!(first.bot_id, replay.bot_id);
    assert!(!replay.created);
    assert_eq!(count(&db, "bot_creations"), 1);
    assert!(creation::replay(&db, &origin, &request).unwrap().is_some());
    db.execute("DELETE FROM bots WHERE id=?1", [&first.bot_id])
        .unwrap();
    assert!(creation::create(&mut db, &origin, &request, &choice).is_err());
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
            path: None,
            name: "Equipe criação".into(),
            admin_bot_id: admin.clone(),
            member_bot_ids: vec![admin.clone(), PRIMARY_BOT_ID.into()],
            section_id: None,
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
    assert!(creation::create(&mut db, &origin, &request, &model).is_err());
    origin.actor_id = &admin;
    db.execute_batch("CREATE TEMP TRIGGER fail_join BEFORE INSERT ON bot_group_members BEGIN SELECT RAISE(ABORT, 'fixture'); END;").unwrap();
    assert!(creation::create(&mut db, &origin, &request, &model).is_err());
    assert_eq!(count(&db, "bots"), before);
    db.execute_batch("DROP TRIGGER fail_join;").unwrap();
    let result = creation::create(&mut db, &origin, &request, &model).unwrap();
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
    assert!(creation::create(&mut db, &origin, &requested_bot("Depois da troca"), &model).is_err());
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
    assert_eq!(result.bots[0].name, "Jarvito");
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
    let result = save_profile(&mut db, edited).unwrap();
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
    let result = save_profile(&mut db, serde_json::from_value(selected.clone()).unwrap()).unwrap();
    let bot = result.bots.iter().find(|bot| bot.id == id).unwrap();
    assert_eq!(bot.soul, "Sou metódico.");
    assert!(bot.memory.is_empty());
    assert_eq!(bot.section_id.as_ref(), Some(section));
    selected["appearance"]["color"] = json!("url(https://unsafe.example)");
    assert!(save_profile(&mut db, serde_json::from_value(selected).unwrap()).is_err());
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
            path: None,
            name: "Equipe".into(),
            admin_bot_id: PRIMARY_BOT_ID.into(),
            member_bot_ids: vec![PRIMARY_BOT_ID.into()],
            section_id: None,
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
        save_profile(&mut db, edit).unwrap();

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
            path: None,
            name: "Equipe".into(),
            admin_bot_id: id.clone(),
            member_bot_ids: vec![id.clone()],
            section_id: None,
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
