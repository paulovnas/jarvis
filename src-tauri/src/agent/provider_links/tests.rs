use super::*;
use serde_json::json;

fn choice(account: &str, model: &str) -> ModelChoice {
    ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: account.into(),
        model: model.into(),
        reasoning: None,
        service_tier: None,
        fallback: None,
    }
}

fn fixture() -> (Connection, tempfile::TempDir) {
    let mut db = Connection::open_in_memory().unwrap();
    persistence::initialize_database(&mut db).unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(crate::data_dir::root(home.path())).unwrap();
    for name in ["old", "new", "third"] {
        persistence::insert_provider_account(&db, &format!("openai-codex-{name}"), name, None)
            .unwrap();
    }
    db.execute("INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES(1,'openai-codex-old','old-model',0)", []).unwrap();
    std::fs::write(
        crate::data_dir::root(home.path()).join("agents.json"),
        json!({"complete/planner":choice("openai-codex-old", "old-model")}).to_string(),
    )
    .unwrap();
    std::fs::write(crate::data_dir::root(home.path()).join("workflow-catalog.json"), json!({"revision":2,"agents":[{"id":"a".repeat(32),"name":"Analista","description":"","instructions":"Analyze","capability":"read_only","model":choice("openai-codex-old", "old-model")}],"flows":[{"id":"b".repeat(32),"name":"Meu fluxo","description":"","entry":"c".repeat(32),"maxSteps":1,"steps":[{"id":"c".repeat(32),"agentId":"a".repeat(32),"instructions":"","position":{"x":0,"y":0},"next":null,"onRework":null}]}]}).to_string()).unwrap();
    (db, home)
}

#[test]
fn migrated_library_uses_only_bot_profiles_for_model_review_and_replacement() {
    let (db, home) = fixture();
    db.execute_batch(include_str!("../../bots/schema.sql")).unwrap();
    db.execute_batch("INSERT INTO bot_migration VALUES(1,'completed');").unwrap();
    std::fs::write(crate::data_dir::root(home.path()).join("agents.json"), "obsolete").unwrap();
    let mut model = choice("openai-codex-old", "first");
    model.fallback = Some(Box::new(choice("openai-codex-old", "second")));
    db.execute(
        "INSERT INTO bots(id,name,description,instructions,model,shape,color,eyes) VALUES ('new-bot','Bot atual','','Assist',?1,'round','blue','round')",
        [serde_json::to_string(&model).unwrap()],
    ).unwrap();
    let old = "openai-codex-old";
    let review = plan(&db, home.path(), old).unwrap();
    let bots: Vec<_> = review.items.iter().filter(|item| item.kind == Kind::Bot).collect();
    assert_eq!(bots.len(), 2);
    assert!(review.items.iter().all(|item| matches!(item.kind, Kind::Bot | Kind::WebSearch)));
    let moved = apply(&db, home.path(), old, &review.revision, &[
        Replacement { id: bots[0].id.clone(), choice: choice("openai-codex-new", "primary") },
        Replacement { id: bots[1].id.clone(), choice: choice("openai-codex-new", "reserve") },
    ]).unwrap();
    assert_eq!(moved.replaced, 2);
    let current = inventory(&db, home.path()).unwrap();
    assert_eq!(current.iter().filter(|item| item.kind == Kind::Bot && item.choice.account == "openai-codex-new").count(), 2);
}

#[test]
fn model_inventory_releases_database_during_history_io_and_preserves_bindings_and_fallbacks() {
    use std::sync::mpsc;
    use std::time::Duration;

    let home = tempfile::tempdir().unwrap();
    let state = AppState::default();
    let project = "2".repeat(32);
    let conversation = "3".repeat(32);
    let mut original = choice("openai-codex-old", "historical-model");
    original.fallback = Some(Box::new(choice("openai-codex-old", "historical-secondary")));
    let target = choice("openai-codex-new", "replacement-model");
    state.with_connection(home.path(), |db| {
        persistence::insert_provider_account(db, "openai-codex-old", "old", None)?;
        persistence::insert_provider_account(db, "openai-codex-new", "new", None)?;
        db.execute_batch("INSERT INTO workspaces(id,name) VALUES('w','Workspace');")?;
        db.execute("INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,'w','Project','/tmp/project')", [&project])?;
        db.execute("INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'History snapshot')", params![conversation, project])?;
        model_bindings::replace(db, &format!("chat:{conversation}"), &original, &target)
    }).unwrap();
    let path = library::session_path(home.path(), &project, &conversation, true).unwrap();
    let mut options = super::super::tests::options(super::super::ApprovalMode::Yolo);
    original.apply(&mut options);
    options.model_selection = Some(original.clone());
    std::fs::write(&path, format!("{{}}\n{}\n", json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"saved-turn","options":options},"wire":[{"content":"Confirmed output must remain unchanged"}]}}))).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let reader_state = state.clone();
    let reader_home = home.path().to_owned();
    let reader = std::thread::spawn(move || {
        model_references(&reader_state, &reader_home, |path| {
            started.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            chat_choices(path)
        })
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (read, read_rx) = mpsc::channel();
    let query_state = state.clone();
    let query_home = home.path().to_owned();
    let query = std::thread::spawn(move || {
        let count = query_state
            .with_connection(&query_home, |db| {
                db.query_row("SELECT COUNT(*) FROM conversations", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(persistence::PersistenceError::from)
            })
            .unwrap();
        read.send(count).unwrap();
    });
    let available = read_rx.recv_timeout(Duration::from_secs(2));
    // Always release the simulated slow reader before asserting or joining.
    release.send(()).unwrap();
    let inventory = reader.join().unwrap().unwrap();
    query.join().unwrap();
    assert_eq!(
        available.unwrap(),
        1,
        "System commands must be able to read the DB while history I/O is blocked"
    );
    assert_eq!(inventory.bindings.len(), 1);
    let current = inventory
        .references
        .iter()
        .find(|item| item.item_key == format!("chat:{conversation}"))
        .unwrap();
    assert_eq!(current.choice.model, "replacement-model");
    assert_eq!(current.source, original);
    assert_eq!(
        current.choice.fallback.as_deref().unwrap().model,
        "historical-secondary"
    );
    assert!(inventory.references.iter().any(|item| item.item_key
        == format!("chat:{conversation}:fallback")
        && item.choice.model == "historical-secondary"));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    state.close();
}

#[test]
fn metadata_reader_keeps_latest_turn_and_queue_without_replaying_old_turn_checkpoints() {
    let (_, home) = fixture();
    let path = home.path().join("choices.jsonl");
    let mut first = super::super::tests::options(super::super::ApprovalMode::Yolo);
    first.model = "first".into();
    let mut latest = first.clone();
    latest.model = "latest".into();
    let mut queued = first.clone();
    queued.model = "queued".into();
    let mut records = String::from("{}\n");
    for record in [
        json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"first","options":first}}}),
        json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"latest","options":latest}}}),
        json!({"type":"tool_checkpoint","version":1,"data":{"output":"large irrelevant output".repeat(5000)}}),
        // An old turn's unusable options were always ignored after a newer turn.
        json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"first","options":"retired unused options"}}}),
        json!({"type":"queue_checkpoint","version":1,"data":[{"id":"queued","options":queued,"text":"queued input"}]}),
    ] {
        records.push_str(&format!("{record}\n"));
    }
    std::fs::write(&path, &records).unwrap();
    let choices = chat_choices(&path).unwrap();
    assert_eq!(choices.len(), 2);
    assert_eq!(
        (choices[0].0.model.as_str(), choices[0].1),
        ("latest", false)
    );
    assert_eq!(
        (choices[1].0.model.as_str(), choices[1].1),
        ("queued", true)
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), records);
}

#[test]
fn unsent_chat_models_and_fallbacks_are_independent_dependencies_and_remain_unresolved_without_replacement(
) {
    let (mut db, home) = fixture();
    let conversation = "d".repeat(32);
    db.execute_batch("INSERT INTO workspaces(id,name) VALUES('w','Workspace'); INSERT INTO projects(id,workspace_id,name,path) VALUES('p','w','Project','/tmp/project');").unwrap();
    db.execute(
        "INSERT INTO conversations(id,project_id,title) VALUES(?1,'p','Unsent chat')",
        [&conversation],
    )
    .unwrap();
    let mut model = choice("openai-codex-old", "chat-primary");
    model.fallback = Some(Box::new(choice("openai-codex-old", "chat-secondary")));
    db.execute("INSERT INTO conversation_agent_models(conversation_id,agent_key,choice) VALUES(?1,'complete/planner',?2)", params![conversation,serde_json::to_string(&model).unwrap()]).unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let local: Vec<_> = preview
        .items
        .iter()
        .filter(|item| item.label == "Unsent chat")
        .collect();
    assert_eq!(local.len(), 2);
    assert!(local.iter().any(|item| item.choice.model == "chat-primary"));
    assert!(local
        .iter()
        .any(|item| item.choice.model == "chat-secondary"));
    let tx = db.transaction().unwrap();
    let result = apply(&tx, home.path(), &preview.alias, &preview.revision, &[]).unwrap();
    assert!(result
        .unresolved
        .iter()
        .any(|item| item.label == "Unsent chat"));
    tx.commit().unwrap();
    assert_eq!(
        workflow::settings::chat::read(&db, &conversation).unwrap()["complete/planner"],
        model
    );
}

#[test]
fn queued_primary_and_secondary_remain_dependencies_after_chat_and_agent_defaults_change() {
    let (db, home) = fixture();
    let project = "2".repeat(32);
    let conversation = "3".repeat(32);
    db.execute_batch("INSERT INTO workspaces(id,name) VALUES('w','Workspace');")
        .unwrap();
    db.execute(
        "INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,'w','Project','/tmp/project')",
        [&project],
    )
    .unwrap();
    db.execute(
        "INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Queued snapshot')",
        params![conversation, project],
    )
    .unwrap();
    let updated = choice("openai-codex-new", "next-model");
    std::fs::write(
        crate::data_dir::root(home.path()).join("agents.json"),
        json!({"standard/builder":updated}).to_string(),
    )
    .unwrap();
    db.execute("INSERT INTO conversation_agent_models(conversation_id,agent_key,choice) VALUES(?1,'standard/builder',?2)", params![conversation,serde_json::to_string(&updated).unwrap()]).unwrap();
    let mut accepted = choice("openai-codex-old", "queued-primary");
    accepted.fallback = Some(Box::new(choice("openai-codex-old", "queued-secondary")));
    let mut options = super::super::tests::options(super::super::ApprovalMode::Yolo);
    options.workflow = Some(workflow::Flow::Standard);
    accepted.apply(&mut options);
    options.model_selection = Some(accepted);
    let path = library::session_path(home.path(), &project, &conversation, true).unwrap();
    std::fs::write(path, format!("{{}}\n{}\n", json!({"type":"queue_checkpoint","version":1,"data":[{"id":"queued-1","options":options}]}))).unwrap();
    let dependencies = plan(&db, home.path(), "openai-codex-old").unwrap().items;
    let queued: Vec<_> = dependencies
        .iter()
        .filter(|item| item.label == "Queued snapshot")
        .collect();
    assert_eq!(queued.len(), 2);
    assert!(queued
        .iter()
        .any(|item| item.choice.model == "queued-primary"));
    assert!(queued
        .iter()
        .any(|item| item.choice.model == "queued-secondary"));
    assert!(queued
        .iter()
        .all(|item| item.details.contains(&"Mensagens na fila".into())));
}

#[test]
fn shared_global_history_is_included_in_model_dependency_review() {
    let (mut db, home) = fixture();
    let before = inventory(&db, home.path()).unwrap();
    library::companion::ensure_global(&mut db, home.path()).unwrap();
    let path = library::session_path(
        home.path(),
        library::companion::GLOBAL_PROJECT_ID,
        library::companion::GLOBAL_CONVERSATION_ID,
        false,
    )
    .unwrap();
    let mut journal = std::fs::read_to_string(&path).unwrap();
    let options = super::super::tests::options(super::super::ApprovalMode::Yolo);
    journal.push_str(&format!("{}\n", json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"global-turn","options":options}}})));
    std::fs::write(&path, journal).unwrap();
    // Shared global conversations participate in model removal review.
    assert_eq!(chat_choices(&path).unwrap().len(), 1);
    let after = inventory(&db, home.path()).unwrap();
    assert_eq!(after.len(), before.len() + 1);
    assert!(after.iter().any(
        |item| item.item_key == format!("chat:{}", library::companion::GLOBAL_CONVERSATION_ID)
    ));
}

#[test]
fn refinement_model_joins_provider_removal_review_and_respects_later_user_changes() {
    let (mut db, home) = fixture();
    let preferences = crate::system::Preferences {
        prompt_refinement_model: Some(choice("openai-codex-old", "old-model")),
        ..crate::system::Preferences::default()
    };
    let path = crate::data_dir::root(home.path()).join("system.json");
    std::fs::write(&path, serde_json::to_vec(&preferences).unwrap()).unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let refinement = preview
        .items
        .iter()
        .find(|item| item.kind == Kind::PromptRefinement)
        .unwrap();
    assert_eq!(
        refinement.item_key,
        crate::system::PROMPT_REFINEMENT_MODEL_KEY
    );
    let replacement = choice("openai-codex-new", "new-model");
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: refinement.id.clone(),
            choice: replacement.clone(),
        }],
    )
    .unwrap();
    transaction.commit().unwrap();
    assert_eq!(
        crate::system::resolved_prompt_refinement_model(&db, &preferences).unwrap(),
        Some(replacement)
    );
    assert_eq!(
        inventory(&db, home.path())
            .unwrap()
            .iter()
            .find(|item| item.kind == Kind::PromptRefinement)
            .unwrap()
            .choice
            .account,
        "openai-codex-new"
    );
    let edited = crate::system::Preferences {
        prompt_refinement_model: Some(choice("openai-codex-third", "third-model")),
        ..preferences
    };
    assert_eq!(
        crate::system::resolved_prompt_refinement_model(&db, &edited).unwrap(),
        edited.prompt_refinement_model
    );
}

#[test]
fn prediction_model_is_included_in_provider_removal_and_preserves_later_user_choices() {
    let (mut db, home) = fixture();
    let preferences = crate::system::Preferences {
        message_prediction_model: Some(choice("openai-codex-old", "old-model")),
        ..crate::system::Preferences::default()
    };
    std::fs::write(
        crate::data_dir::root(home.path()).join("system.json"),
        serde_json::to_vec(&preferences).unwrap(),
    )
    .unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let prediction = preview
        .items
        .iter()
        .find(|item| item.kind == Kind::MessagePrediction)
        .unwrap();
    assert_eq!(
        prediction.item_key,
        crate::system::MESSAGE_PREDICTION_MODEL_KEY
    );
    let replacement = choice("openai-codex-new", "new-model");
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: prediction.id.clone(),
            choice: replacement.clone(),
        }],
    )
    .unwrap();
    transaction.commit().unwrap();
    assert_eq!(
        crate::system::resolved_message_prediction_model(&db, &preferences).unwrap(),
        Some(replacement)
    );
    let edited = crate::system::Preferences {
        message_prediction_model: Some(choice("openai-codex-third", "third-model")),
        ..preferences
    };
    assert_eq!(
        crate::system::resolved_message_prediction_model(&db, &edited).unwrap(),
        edited.message_prediction_model
    );
}

#[test]
fn chat_title_model_is_visible_remapped_and_guarded_against_later_user_edits() {
    let (mut db, home) = fixture();
    let original = choice("openai-codex-old", "old-model");
    let preferences = crate::system::Preferences {
        chat_title_model: Some(original.clone()),
        ..crate::system::Preferences::default()
    };
    let path = crate::data_dir::root(home.path()).join("system.json");
    std::fs::write(&path, serde_json::to_vec(&preferences).unwrap()).unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let title = preview
        .items
        .iter()
        .find(|item| item.kind == Kind::ChatTitle)
        .unwrap();
    assert_eq!(title.item_key, crate::system::CHAT_TITLE_MODEL_KEY);
    assert_eq!(title.label, "Títulos das conversas");
    let replacement = choice("openai-codex-new", "new-model");
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: title.id.clone(),
            choice: replacement.clone(),
        }],
    )
    .unwrap();
    transaction.commit().unwrap();
    assert_eq!(
        crate::system::resolved_chat_title_model(&db, &preferences).unwrap(),
        Some(replacement)
    );
    let current = inventory(&db, home.path()).unwrap();
    assert_eq!(
        current
            .iter()
            .find(|item| item.kind == Kind::ChatTitle)
            .unwrap()
            .choice
            .account,
        "openai-codex-new"
    );
    let edited = crate::system::Preferences {
        chat_title_model: Some(choice("openai-codex-third", "third-model")),
        ..preferences
    };
    std::fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
    assert_eq!(
        crate::system::resolved_chat_title_model(&db, &edited).unwrap(),
        edited.chat_title_model
    );
}

#[test]
fn chat_title_model_cannot_be_remapped_to_a_second_claude_session() {
    let (db, home) = fixture();
    let preferences = crate::system::Preferences {
        chat_title_model: Some(choice("openai-codex-old", "old-model")),
        ..crate::system::Preferences::default()
    };
    std::fs::write(
        crate::data_dir::root(home.path()).join("system.json"),
        serde_json::to_vec(&preferences).unwrap(),
    )
    .unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let title = preview
        .items
        .iter()
        .find(|item| item.kind == Kind::ChatTitle)
        .unwrap();
    let external = ModelChoice {
        executor: crate::claude::Executor::Claude,
        account: String::new(),
        model: "sonnet".into(),
        reasoning: None,
        service_tier: None,
        fallback: None,
    };
    assert!(apply(
        &db,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: title.id.clone(),
            choice: external,
        }]
    )
    .is_err());
    assert_eq!(
        crate::system::resolved_chat_title_model(&db, &preferences).unwrap(),
        preferences.chat_title_model
    );
}

#[test]
fn remaps_primary_and_secondary_independently_and_clears_both_on_explicit_edit() {
    let (mut db, home) = fixture();
    let native = ModelChoice {
        executor: crate::claude::Executor::Claude,
        account: String::new(),
        model: "sonnet".into(),
        reasoning: None,
        service_tier: None,
        fallback: Some(Box::new(choice("openai-codex-old", "old-model"))),
    };
    std::fs::write(
        crate::data_dir::root(home.path()).join("agents.json"),
        json!({"complete/planner":native}).to_string(),
    )
    .unwrap();
    let mut catalog = workflow::catalog::read(home.path()).unwrap();
    catalog.agents[0].model.as_mut().unwrap().fallback =
        Some(Box::new(choice("openai-codex-third", "third-model")));
    std::fs::write(
        crate::data_dir::root(home.path()).join("workflow-catalog.json"),
        serde_json::to_vec(&catalog).unwrap(),
    )
    .unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    assert_eq!(preview.items.len(), 3);
    assert!(preview
        .items
        .iter()
        .any(|item| item.item_key == "builtin:complete/planner:fallback"
            && item.details.contains(&"Modelo secundário".into())));
    let replacements: Vec<_> = preview
        .items
        .iter()
        .map(|item| Replacement {
            id: item.id.clone(),
            choice: choice("openai-codex-new", "new-model"),
        })
        .collect();
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &replacements,
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &preview.alias).unwrap();
    transaction.commit().unwrap();

    let resolved = model_bindings::resolve(&db, "builtin:complete/planner", &native).unwrap();
    assert_eq!(resolved.executor, crate::claude::Executor::Claude);
    assert_eq!(resolved.model, "sonnet");
    assert_eq!(
        resolved.fallback.as_deref(),
        Some(&choice("openai-codex-new", "new-model"))
    );
    let configured = workflow::catalog::read_configured(&db, home.path()).unwrap();
    let custom = configured.agents[0].model.as_ref().unwrap();
    assert_eq!(custom.account, "openai-codex-new");
    assert_eq!(
        custom.fallback.as_deref(),
        Some(&choice("openai-codex-third", "third-model"))
    );

    model_bindings::forget_item(&db, "builtin:complete/planner").unwrap();
    assert_eq!(
        model_bindings::resolve(&db, "builtin:complete/planner", &native).unwrap(),
        native
    );
}

#[test]
fn replacement_cannot_make_secondary_identical_to_primary() {
    let (mut db, home) = fixture();
    let mut native = choice("openai-codex-new", "new-model");
    native.fallback = Some(Box::new(choice("openai-codex-old", "old-model")));
    std::fs::write(
        crate::data_dir::root(home.path()).join("agents.json"),
        json!({"complete/planner":native}).to_string(),
    )
    .unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let secondary = preview
        .items
        .iter()
        .find(|item| item.item_key.ends_with(":fallback"))
        .unwrap();
    let transaction = db.transaction().unwrap();
    assert!(apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: secondary.id.clone(),
            choice: choice("openai-codex-new", "new-model"),
        }]
    )
    .is_err());
    drop(transaction);
    assert_eq!(
        model_bindings::resolve(&db, "builtin:complete/planner", &native).unwrap(),
        native
    );
}

#[test]
fn external_executor_choices_do_not_require_or_reference_a_jarvis_provider() {
    let (db, home) = fixture();
    let external = ModelChoice {
        executor: crate::claude::Executor::Claude,
        account: String::new(),
        model: "sonnet".into(),
        reasoning: Some("high".into()),
        service_tier: None,
        fallback: None,
    };
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let replacements: Vec<_> = preview
        .items
        .iter()
        .filter(|item| matches!(item.kind, Kind::BuiltinAgent | Kind::CustomAgent))
        .map(|item| Replacement {
            id: item.id.clone(),
            choice: external.clone(),
        })
        .collect();
    let result = apply(
        &db,
        home.path(),
        &preview.alias,
        &preview.revision,
        &replacements,
    )
    .unwrap();
    assert_eq!(result.replaced, 2);
    let remaining = inventory(&db, home.path()).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].kind, Kind::WebSearch);
    let mut options = crate::agent::tests::options(crate::agent::ApprovalMode::Manual);
    let source = from_options(&options);
    model_bindings::replace(&db, "chat:existing", &source, &external).unwrap();
    resolve_chat(&db, "existing", &mut options).unwrap();
    assert_eq!(options.executor, crate::claude::Executor::Claude);
    assert!(options.account.is_empty());
    assert_eq!(options.model, "sonnet");
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    assert!(apply(
        &db,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[Replacement {
            id: preview.items[0].id.clone(),
            choice: external
        }]
    )
    .is_err());
}

#[test]
fn previews_all_configured_items_and_preserves_unmapped_choices_after_deletion() {
    let (mut db, home) = fixture();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    assert_eq!(preview.items.len(), 3);
    assert!(preview
        .items
        .iter()
        .any(|item| item.details.contains(&"Fluxo: Meu fluxo".into())));
    let transaction = db.transaction().unwrap();
    let result = apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[],
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &preview.alias).unwrap();
    transaction.commit().unwrap();
    assert_eq!(result.unresolved.len(), 3);
    assert!(inventory(&db, home.path())
        .unwrap()
        .iter()
        .all(|item| item.choice.account == "openai-codex-old"));
    assert!(persistence::list_provider_accounts(&db)
        .unwrap()
        .iter()
        .all(|item| item.alias != "openai-codex-old"));
}

#[test]
fn vision_and_image_settings_remain_visible_when_their_provider_is_removed() {
    let (mut db, home) = fixture();
    db.execute("INSERT INTO vision_config(id,account_alias,model,inherit_chat) VALUES(1,'openai-codex-old','vision-model',0)", []).unwrap();
    db.execute(
        "INSERT INTO image_generation_config(id,account_alias) VALUES(1,'openai-codex-old')",
        [],
    )
    .unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    assert!(preview.items.iter().any(|item| item.kind == Kind::Vision));
    assert!(preview
        .items
        .iter()
        .any(|item| item.kind == Kind::ImageGeneration));
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[],
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &preview.alias).unwrap();
    transaction.commit().unwrap();
    assert_eq!(inventory(&db, home.path()).unwrap().len(), 5);
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
}

#[test]
fn destination_review_detects_account_and_custom_model_changes() {
    let (db, _) = fixture();
    let original = target_stamp(&db, "openai-codex-new").unwrap();
    db.execute(
        "UPDATE provider_accounts SET account_id='changed' WHERE alias='openai-codex-new'",
        [],
    )
    .unwrap();
    assert_ne!(target_stamp(&db, "openai-codex-new").unwrap(), original);
    let account_changed = target_stamp(&db, "openai-codex-new").unwrap();
    db.execute(
        "INSERT INTO custom_provider_configs(alias,config) VALUES('openai-codex-new','{}')",
        [],
    )
    .unwrap();
    assert_ne!(
        target_stamp(&db, "openai-codex-new").unwrap(),
        account_changed
    );
    db.execute(
        "UPDATE provider_accounts SET enabled=0 WHERE alias='openai-codex-new'",
        [],
    )
    .unwrap();
    assert!(target_stamp(&db, "openai-codex-new").is_err());
}

#[test]
fn explicit_model_edits_can_reselect_a_recreated_alias_without_stale_remapping() {
    let (db, _) = fixture();
    let original = choice("openai-codex-old", "old-model");
    let target = choice("openai-codex-new", "new-model");
    for key in [
        "builtin:complete/planner",
        "custom:agent",
        "chat:conversation",
    ] {
        model_bindings::replace(&db, key, &original, &target).unwrap();
        assert_eq!(
            model_bindings::resolve(&db, key, &original).unwrap(),
            target
        );
    }
    model_bindings::forget_item(&db, "builtin:complete/planner").unwrap();
    model_bindings::forget_item(&db, "custom:agent").unwrap();
    model_bindings::forget_choice(
        &db,
        "chat:conversation",
        &choice("openai-codex-old", "another-model"),
    )
    .unwrap();
    assert_eq!(
        model_bindings::resolve(&db, "chat:conversation", &original).unwrap(),
        target
    );
    model_bindings::forget_choice(&db, "chat:conversation", &original).unwrap();
    for key in [
        "builtin:complete/planner",
        "custom:agent",
        "chat:conversation",
    ] {
        assert_eq!(
            model_bindings::resolve(&db, key, &original).unwrap(),
            original
        );
    }
}

#[test]
fn remaps_tools_and_agents_atomically_without_rewriting_builtin_or_custom_definitions() {
    let (mut db, home) = fixture();
    let agents = std::fs::read(crate::data_dir::root(home.path()).join("agents.json")).unwrap();
    let catalog =
        std::fs::read(crate::data_dir::root(home.path()).join("workflow-catalog.json")).unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let replacements: Vec<_> = preview
        .items
        .iter()
        .map(|item| Replacement {
            id: item.id.clone(),
            choice: choice("openai-codex-new", "new-model"),
        })
        .collect();
    let transaction = db.transaction().unwrap();
    let result = apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &replacements,
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &preview.alias).unwrap();
    transaction.commit().unwrap();
    assert_eq!(result.replaced, 3);
    assert!(result.unresolved.is_empty());
    assert!(inventory(&db, home.path())
        .unwrap()
        .iter()
        .all(|item| item.choice == choice("openai-codex-new", "new-model")));
    assert_eq!(
        agents,
        std::fs::read(crate::data_dir::root(home.path()).join("agents.json")).unwrap()
    );
    assert_eq!(
        catalog,
        std::fs::read(crate::data_dir::root(home.path()).join("workflow-catalog.json")).unwrap()
    );
    assert_eq!(
        model_bindings::resolve(
            &db,
            "builtin:complete/planner",
            &choice("openai-codex-third", "edited-model")
        )
        .unwrap(),
        choice("openai-codex-third", "edited-model")
    );
    // A second removal resolves the original saved choice to the latest explicit replacement.
    let second = plan(&db, home.path(), "openai-codex-new").unwrap();
    let next: Vec<_> = second
        .items
        .iter()
        .map(|item| Replacement {
            id: item.id.clone(),
            choice: choice("openai-codex-third", "third-model"),
        })
        .collect();
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &second.alias,
        &second.revision,
        &next,
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &second.alias).unwrap();
    transaction.commit().unwrap();
    assert!(inventory(&db, home.path())
        .unwrap()
        .iter()
        .all(|item| item.choice.account == "openai-codex-third"));
}

#[test]
fn stale_review_and_invalid_replacements_leave_every_selection_untouched() {
    let (mut db, home) = fixture();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    db.execute("UPDATE web_search_config SET model='changed'", [])
        .unwrap();
    let transaction = db.transaction().unwrap();
    assert!(apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[]
    )
    .is_err());
    drop(transaction);
    let current = plan(&db, home.path(), &preview.alias).unwrap();
    let replacement = Replacement {
        id: current.items[0].id.clone(),
        choice: choice("openai-codex-new", "new-model"),
    };
    let transaction = db.transaction().unwrap();
    assert!(apply(
        &transaction,
        home.path(),
        &preview.alias,
        &current.revision,
        &[replacement.clone(), replacement]
    )
    .is_err());
    drop(transaction);
    assert_eq!(model_bindings::revision(&db).unwrap(), 0);
    assert!(inventory(&db, home.path())
        .unwrap()
        .iter()
        .all(|item| item.choice.account == "openai-codex-old"));
}

#[test]
fn configured_standalone_models_do_not_create_obsolete_chat_references() {
    let (db, home) = fixture();
    let workspace = "1".repeat(32);
    let project = "2".repeat(32);
    db.execute(
        "INSERT INTO workspaces(id,name) VALUES(?1,'Workspace')",
        [&workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,?2,'Projeto','/project')",
        params![project, workspace],
    )
    .unwrap();
    let profiles_path = crate::data_dir::root(home.path()).join("agents.json");
    std::fs::write(
        &profiles_path,
        json!({
            "publication/github":choice("openai-codex-new", "gpt-6-luna")
        })
        .to_string(),
    )
    .unwrap();
    let catalog_path = crate::data_dir::root(home.path()).join("workflow-catalog.json");
    let mut catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog_path).unwrap()).unwrap();
    catalog["agents"][0]["usage"] = json!("mixed");
    catalog["agents"][0]["model"] = json!(choice("openai-codex-new", "gpt-6-luna"));
    std::fs::write(&catalog_path, catalog.to_string()).unwrap();
    let agent = "a".repeat(32);
    let flow = "b".repeat(32);
    let missing = "d".repeat(32);
    let cases = [
        (Some("builtin:github"), None, false, false),
        // A queued native GitHub turn still uses the choice submitted with it.
        (Some("builtin:github"), None, true, true),
        (Some(agent.as_str()), None, false, false),
        (Some(agent.as_str()), None, true, true),
        // Custom graphs retain the composer fallback for unassigned step models.
        (None, Some(flow.as_str()), false, true),
        (Some(missing.as_str()), None, false, true),
    ];
    let mut histories = Vec::new();
    for (index, (agent_id, flow_id, queued, visible)) in cases.into_iter().enumerate() {
        let conversation = format!("{:032x}", index + 10);
        db.execute(
            "INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Chat antigo')",
            params![conversation, project],
        )
        .unwrap();
        let path = library::session_path(home.path(), &project, &conversation, true).unwrap();
        let options = json!({
            "account":"openai-codex-old","model":"gpt-5.6-luna","reasoning":null,
            "mode":"build","workflow":"custom","customAgentId":agent_id,
            "customWorkflowId":flow_id,"approvalMode":"yolo"
        });
        let queue = if queued {
            json!([{"id":"queued-1","options":options}])
        } else {
            json!([])
        };
        let history = format!(
            "{{}}\n{}\n{}\n",
            json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"turn-1","options":options}}}),
            json!({"type":"queue_checkpoint","version":1,"data":queue})
        );
        std::fs::write(&path, &history).unwrap();

        let references = inventory(&db, home.path()).unwrap();
        let chat = references
            .iter()
            .find(|item| item.item_key == format!("chat:{conversation}"));
        assert_eq!(chat.is_some(), visible, "case {index}");
        if index == 1 {
            let chat = chat.unwrap();
            assert!(chat.details.contains(&"Mensagens na fila".into()));
            assert!(!chat.details.contains(&"Modelo do chat".into()));
        }
        assert!(references
            .iter()
            .any(|item| item.item_key == "builtin:publication/github"
                && item.choice.model == "gpt-6-luna"));
        histories.push((path, history));
    }

    // Without a configured override, the saved chat choice still needs review.
    std::fs::write(profiles_path, "{}").unwrap();
    catalog["agents"][0]["model"] = serde_json::Value::Null;
    std::fs::write(catalog_path, catalog.to_string()).unwrap();
    assert_eq!(
        inventory(&db, home.path())
            .unwrap()
            .iter()
            .filter(|item| item.kind == Kind::Conversation)
            .count(),
        histories.len()
    );
    for (path, history) in histories {
        assert_eq!(std::fs::read_to_string(path).unwrap(), history);
    }
}

#[test]
fn chat_replacements_change_future_choices_and_queue_metadata_without_editing_history() {
    let (mut db, home) = fixture();
    let workspace = "1".repeat(32);
    let project = "2".repeat(32);
    let conversation = "3".repeat(32);
    db.execute(
        "INSERT INTO workspaces(id,name) VALUES(?1,'Workspace')",
        [&workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,?2,'Projeto','/project')",
        params![project, workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Chat de teste')",
        params![conversation, project],
    )
    .unwrap();
    let path = library::session_path(home.path(), &project, &conversation, true).unwrap();
    let options: TurnOptions = serde_json::from_value(json!({"account":"openai-codex-old","model":"old-model","reasoning":null,"mode":"build","workflow":"standard","approvalMode":"yolo"})).unwrap();
    let history = format!(
        "{{}}\n{}\n{}\n",
        json!({"type":"turn_checkpoint","version":1,"data":{"turn":{"id":"turn-1","options":options}}}),
        json!({"type":"queue_checkpoint","version":1,"data":[{"id":"queued-1","options":options}]})
    );
    std::fs::write(&path, &history).unwrap();
    let preview = plan(&db, home.path(), "openai-codex-old").unwrap();
    let item = preview
        .items
        .iter()
        .find(|item| item.kind == Kind::Conversation)
        .unwrap();
    assert!(item.details.contains(&"Mensagens na fila".into()));
    let replacement = Replacement {
        id: item.id.clone(),
        choice: choice("openai-codex-new", "new-model"),
    };
    let transaction = db.transaction().unwrap();
    apply(
        &transaction,
        home.path(),
        &preview.alias,
        &preview.revision,
        &[replacement],
    )
    .unwrap();
    persistence::delete_provider_account(&transaction, &preview.alias).unwrap();
    transaction.commit().unwrap();
    let mut future = options;
    resolve_chat(&db, &conversation, &mut future).unwrap();
    assert_eq!(future.account, "openai-codex-new");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), history);
}
