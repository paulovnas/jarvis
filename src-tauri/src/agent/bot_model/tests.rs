use super::*;
use crate::agent::tests::{options, session, Fixture};
use rusqlite::{params, Connection};

fn choice(account: &str, model: &str, reasoning: &str) -> ModelChoice {
    ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: account.into(),
        model: model.into(),
        reasoning: Some(reasoning.into()),
        service_tier: None,
        fallback: None,
    }
}

#[test]
fn admission_requires_only_one_available_route_for_the_bot() {
    let reserve = choice("other", "backup", "low");
    let owner = ModelChoice {
        fallback: Some(Box::new(reserve.clone())),
        ..choice("preferred", "main", "high")
    };
    validate_routes(&owner, |target| {
        assert_eq!(target.account, "preferred");
        Ok(())
    })
    .unwrap();
    validate_routes(&owner, |target| {
        if target == &reserve {
            Ok(())
        } else {
            Err(AgentError::new("account_disabled", "Unavailable"))
        }
    })
    .unwrap();
    for (primary_error, secondary_available) in [("account_disabled", false), ("storage", true)] {
        let error = validate_routes(&owner, |target| {
            if target == &reserve && secondary_available {
                Ok(())
            } else if target == &reserve {
                Err(AgentError::new("invalid_model", "Unavailable"))
            } else {
                Err(AgentError::new(primary_error, "Failure"))
            }
        })
        .unwrap_err();
        assert_eq!(error.code, primary_error);
    }
}

#[test]
fn direct_admin_and_mentions_use_the_owners_choices_with_conflicting_chat_models() {
    let mut db = Connection::open_in_memory().unwrap();
    crate::persistence::initialize_database(&mut db).unwrap();
    db.execute_batch(include_str!("../../bots/schema.sql"))
        .unwrap();
    db.execute_batch(
        "INSERT INTO workspaces(id,name) VALUES('space','Space');
         INSERT INTO projects(id,workspace_id,name,path) VALUES('project','space','Project','/tmp/test');
         INSERT INTO conversations(id,project_id,title) VALUES('direct','project','Direct'),('group','project','Group');
         INSERT INTO bot_migration VALUES(1,'completed');",
    ).unwrap();
    let admin = choice("admin-provider", "admin-model", "low");
    let member = ModelChoice {
        fallback: Some(Box::new(choice(
            "backup-provider",
            "backup-model",
            "medium",
        ))),
        ..choice("member-provider", "member-model", "high")
    };
    for (id, name, profile, direct) in [
        ("admin", "Ana", &admin, None),
        ("member", "Bia", &member, Some("direct")),
    ] {
        db.execute(
            "INSERT INTO bots(id,name,description,instructions,model,shape,color,eyes,conversation_id)
             VALUES(?1,?2,'','',?3,'round','cyan','round',?4)",
            params![id, name, serde_json::to_string(profile).unwrap(), direct],
        ).unwrap();
    }
    let tx = db.transaction().unwrap();
    tx.execute_batch(
        "INSERT INTO bot_groups(project_id,admin_bot_id,conversation_id) VALUES('project','admin','group');
         INSERT INTO bot_group_members VALUES('project','admin',0),('project','member',1);",
    ).unwrap();
    tx.commit().unwrap();
    let stale = choice("unrelated-provider", "chat-model", "medium");
    for (conversation, content, expected) in [
        ("direct", "Mensagem direta", &member),
        ("group", "Mensagem sem menção", &admin),
        ("group", "@Bia mensagem direta no grupo", &member),
    ] {
        db.execute(
            "INSERT OR IGNORE INTO conversation_agent_models VALUES(?1,'standard/builder',?2)",
            params![conversation, serde_json::to_string(&stale).unwrap()],
        )
        .unwrap();
        let route = crate::bots::conversation_route(&db, conversation)
            .unwrap()
            .unwrap();
        let address = bot_runtime::address(&route, content).unwrap();
        let speaker = bot_runtime::Speaker::from(address.bot);
        let active_bot = by_speaker(&db, conversation, &speaker).unwrap();
        let mut request = options(ApprovalMode::Yolo);
        apply(&stale, &mut request);
        apply(&resolve(&active_bot, None).unwrap(), &mut request);
        assert_eq!(&settings::chat::effective_choice(&request, None), expected);
    }
}

#[test]
fn queued_turn_adopts_the_latest_bot_settings_and_retry_keeps_only_its_authorized_fallback() {
    let fixture = Fixture::new();
    let session = session(&fixture);
    let speaker = bot_runtime::Speaker {
        id: "bot".into(),
        name: "Bot".into(),
    };
    let old = ModelChoice {
        fallback: Some(Box::new(choice("old-backup", "backup", "low"))),
        ..choice("old-provider", "old-model", "low")
    };
    let current = ModelChoice {
        fallback: Some(Box::new(choice("new-backup", "backup", "medium"))),
        ..choice("new-provider", "new-model", "high")
    };
    let mut stale = options(ApprovalMode::Yolo);
    stale.workflow = Some(workflow::Flow::Standard);
    apply(&old, &mut stale);
    session
        .reserve("Other caller".into(), options(ApprovalMode::Yolo))
        .unwrap();
    session
        .submit_bot_message("Queued bot request".into(), stale, vec![], speaker, false)
        .unwrap();
    finish(&session, Ok(()));
    session.reserve_next().unwrap().unwrap();
    {
        let mut data = session.data.lock().unwrap();
        update_turn(&mut data, &current);
        let turn = data.turns.last_mut().unwrap();
        assert_eq!(turn.turn.user, "Queued bot request");
        assert_eq!(
            settings::chat::effective_choice(&turn.turn.options, None),
            current
        );
        let fallback = current.fallback.as_deref().unwrap();
        fallback.apply(&mut turn.turn.options);
        turn.wire
            .push(json!({"_jarvis_model_fallback": {"to": fallback}}));
        assert!(on_confirmed_secondary(turn, &current));
        assert!(!on_confirmed_secondary(turn, &old));
    }
    finish(
        &session,
        Err(AgentError::new("provider_quota", "Provider quota")),
    );
    let id = session.snapshot().unwrap().turns.last().unwrap().id.clone();
    let mut newer = current.clone();
    newer.reasoning = Some("xhigh".into());
    session.retry_failed_turn(&id, Some(&newer)).unwrap();
    let data = session.data.lock().unwrap();
    let turn = data.turns.last().unwrap();
    assert_eq!(turn.turn.user, "Queued bot request");
    assert_eq!(
        settings::chat::effective_choice(&turn.turn.options, None),
        newer
    );
    assert!(!model_fallback::used(turn));
    assert!(turn
        .wire
        .iter()
        .any(|item| item["_jarvis_model_fallback"].is_object()));
}
