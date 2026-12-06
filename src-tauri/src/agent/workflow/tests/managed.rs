use super::*;
use axum::{extract::State, http::header::CONTENT_TYPE, routing::post, Json};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Semaphore;

struct Probe {
    manager_steps: AtomicUsize,
    workers: AtomicUsize,
    release_workers: Semaphore,
}

async fn respond(
    State(probe): State<Arc<Probe>>,
    Json(request): Json<Value>,
) -> impl axum::response::IntoResponse {
    let tools = request["tools"].as_array().unwrap();
    let call = |id: &str, name: &str, arguments: Value| {
        assert!(
            tools.iter().any(|tool| tool["function"]["name"] == name),
            "missing tool {name}"
        );
        (
            json!({"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}}]}),
            "tool_calls",
        )
    };
    let (delta, reason) = if request["model"] == "worker" {
        let worker = probe.workers.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(!tools.iter().any(|tool| matches!(
            tool["function"]["name"].as_str(),
            Some("bot_spawn_subagent" | "bot_message" | "jarvito_catalog")
        )));
        probe.release_workers.acquire().await.unwrap().forget();
        call(
            &format!("worker-{worker}"),
            "hub_complete",
            json!({
                "verdict":"completed","summary":format!("Verified worker result {worker}"),
                "outcomes":["Inspected assigned behavior"],"evidence":["Mock provider receipt"],"validation":[],"limitations":[],"taskIds":[]
            }),
        )
    } else {
        assert_eq!(request["model"], "manager");
        let step = probe.manager_steps.fetch_add(1, Ordering::SeqCst);
        let history = request["messages"].to_string();
        if step < 3 {
            call(
                &format!("parent-{step}"),
                "bot_spawn_subagent",
                json!({
                    "modelId":1,"title":format!("Analysis {step}"),"task":format!("Inspect part {step}"),"readOnly":true
                }),
            )
        } else if step == 3 {
            assert!(
                history.contains("limite de subagentes simultâneos"),
                "the third launch should hit the configured limit"
            );
            probe.release_workers.add_permits(2);
            call("parent-wait", "bot_wait_subagents", json!({}))
        } else if history.contains("Verified worker result 1")
            && history.contains("Verified worker result 2")
        {
            (json!({"content":"Revisei as duas entregas."}), "stop")
        } else {
            assert!(step < 8, "workers did not deliver their receipts");
            call(
                &format!("parent-wait-{step}"),
                "bot_wait_subagents",
                json!({}),
            )
        }
    };
    let stream = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]})
    );
    ([(CONTENT_TYPE, "text/event-stream")], stream)
}

#[tokio::test]
async fn a_bot_reuses_a_permitted_model_for_parallel_workers_and_reviews_private_results() {
    let (fixture, mut hub) = direct_bot_hub("Revise duas partes independentes.");
    hub.mutate(|state| {
        state.conversation_id = hub.root.id.clone();
        state.flow = Flow::Standard;
        Ok(())
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let probe = Arc::new(Probe {
        manager_steps: AtomicUsize::new(0),
        workers: AtomicUsize::new(0),
        release_workers: Semaphore::new(0),
    });
    let router = axum::Router::new()
        .route("/chat/completions", post(respond))
        .with_state(probe.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let config = json!({"enabled":true,"maxParallel":2,"models":[{"account":"native-probe","model":"worker","reasoning":null}]});
    hub.env
        .state
        .with_connection(&fixture.root, |db| {
            let mut statement = db.prepare("UPDATE bots SET subagents=?1 WHERE id='jarvito'")?;
            statement.execute([config.to_string()])?;
            Ok::<_, crate::persistence::PersistenceError>(())
        })
        .unwrap();
    let models = ["manager", "worker"].map(|id| json!({"id":id,"name":id,"contextWindow":64000,"maxOutputTokens":4000,"supportsTools":true,"supportsImages":false,"reasoning":"none","reasoningLevels":[]}));
    let env = &mut Arc::get_mut(&mut hub).unwrap().env;
    env.oauth = OpenAiCodexState::probe(&env.state, &fixture.root, serde_json::from_value(json!({
        "baseUrl":base_url,"protocol":"openai-completions","authMode":"bearer","tokenField":"max_tokens","models":models
    })).unwrap()).unwrap();
    hub.root
        .update(true, |data| {
            let options = &mut data.turns.last_mut().unwrap().turn.options;
            options.account = "native-probe".into();
            options.model = "manager".into();
            options.reasoning = None;
            options.workflow = Some(Flow::Standard);
        })
        .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let runtime = TurnRuntime {
        grants: &hub.env.grants,
        state: &hub.env.state,
        oauth: &hub.env.oauth,
        mcp: &hub.env.mcp,
        home: &hub.env.home,
    };
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        run_turn(&hub.root, runtime, hub.root_signal.clone(), Some(exec)),
    )
    .await;
    server.abort();
    result.expect("agent did not finish").unwrap();
    assert_eq!(probe.workers.load(Ordering::SeqCst), 2);
    let snapshot = hub.root.snapshot().unwrap();
    let turn = &snapshot.turns[0];
    assert_eq!(turn.steps.last().unwrap().text, "Revisei as duas entregas.");
    assert!(turn.bot_messages.is_empty());
    assert!(storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap()
        .jobs
        .is_empty());
    assert!(std::fs::read_dir(&hub.directory)
        .unwrap()
        .all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(storage::TEMPORARY_WORKER_PREFIX)));
}
