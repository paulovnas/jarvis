use super::*;
use crate::agent::{claude_executor, run_turn, TurnRuntime};
use axum::{extract::State, http::header::CONTENT_TYPE, routing::post, Json};
use std::{
    fs,
    process::Stdio,
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::io::{AsyncBufReadExt, BufReader};

const SERVER_NAME: &str = "composio-fixture";
const QUERY: &str = "weekly digest";
const OLD_REPLY: &str = "Só consigo usar o MCP no grupo do projeto.";
const OLD_CATALOG_GUIDANCE: &str = "Use jarvis_propose_mcp with only env/header names. Project MCP execution takes place in its group.";

async fn register_mcp(hub: &mut Hub) -> tokio::process::Child {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/mcp/fixtures/server.mjs");
    let mut child = tokio::process::Command::new("node")
        .arg(script)
        .arg("--http")
        .env("CALLS_FILE", hub.env.home.join("mcp-calls"))
        .env("EXTRA_TOOLS", "8")
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut port = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut port),
    )
    .await
    .unwrap()
    .unwrap();
    let port: u16 = port.trim().parse().unwrap();
    hub.env.mcp = crate::mcp::McpState::with_test_registration(
        &hub.env.state,
        &hub.env.home,
        &json!({
            (SERVER_NAME): {
                "type":"remote",
                "url":format!("http://127.0.0.1:{port}/mcp"),
                "oauth":false,
                "headers":{"Authorization":"Bearer fixture-token"}
            }
        })
        .to_string(),
    );
    child
}

fn runtime(hub: &Hub) -> TurnRuntime<'_> {
    TurnRuntime {
        grants: &hub.env.grants,
        state: &hub.env.state,
        oauth: &hub.env.oauth,
        mcp: &hub.env.mcp,
        home: &hub.env.home,
    }
}

fn execution(hub: &Arc<Hub>) -> Execution {
    Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    }
}

fn assert_direct_catalog(tools: &[Value], name: impl Fn(&Value) -> Option<&str>) {
    for tool in tools.iter().filter_map(name) {
        assert!(
            !matches!(tool, "bash" | "write" | "read_file")
                && !tool.starts_with("beads_")
                && !tool.starts_with("graft_"),
            "{tool} belongs to project work"
        );
    }
}

async fn completion(
    State(step): State<Arc<AtomicUsize>>,
    Json(request): Json<Value>,
) -> impl axum::response::IntoResponse {
    let tools = request["tools"].as_array().unwrap();
    assert_direct_catalog(tools, |tool| tool["function"]["name"].as_str());
    let step = step.fetch_add(1, Ordering::SeqCst);
    let call = |name, arguments: Value| {
        assert!(tools.iter().any(|tool| tool["function"]["name"] == name));
        json!({"tool_calls":[{"index":0,"id":format!("call-{step}"),"type":"function",
            "function":{"name":name,"arguments":arguments.to_string()}}]})
    };
    let (delta, reason) = match step {
        0 => {
            let messages = request["messages"].as_array().unwrap();
            assert!(messages
                .iter()
                .any(|message| message["content"] == OLD_REPLY));
            assert!(messages
                .iter()
                .any(|message| message["content"] == "E agora, consegue usar?"));
            (
                call("jarvito_catalog", json!({"view":"overview"})),
                "tool_calls",
            )
        }
        1 => {
            let receipt = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|message| message["tool_call_id"] == "call-0")
                .unwrap();
            let catalog: Value =
                serde_json::from_str(receipt["content"].as_str().unwrap()).unwrap();
            assert_ne!(catalog["mcpRegistration"], OLD_CATALOG_GUIDANCE);
            assert!(catalog["mcpServers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|server| { server["name"] == SERVER_NAME && server["configured"] == true }));
            let activate = &catalog["mcpAccess"]["activate"];
            assert_eq!(activate["servers"], json!([SERVER_NAME]));
            assert!(catalog["mcpAccess"]["searchTools"].is_null());
            (
                call(
                    activate["tool"].as_str().unwrap(),
                    json!({"server":activate["servers"][0]}),
                ),
                "tool_calls",
            )
        }
        2 => (
            call("mcp_search_tools", json!({"query":"lookup"})),
            "tool_calls",
        ),
        3 => {
            let lookup = tools
                .iter()
                .find(|tool| {
                    tool["function"]["description"]
                        .as_str()
                        .is_some_and(|description| description.contains(" / lookup."))
                })
                .unwrap();
            (
                call(
                    lookup["function"]["name"].as_str().unwrap(),
                    json!({"query":QUERY}),
                ),
                "tool_calls",
            )
        }
        4 => {
            assert!(request["messages"]
                .to_string()
                .contains("Documentation: weekly digest"));
            (json!({"content":"Consulta concluída no MCP."}), "stop")
        }
        _ => panic!("Unexpected provider request"),
    };
    let stream = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]}),
    );
    ([(CONTENT_TYPE, "text/event-stream")], stream)
}

#[tokio::test]
async fn direct_bot_uses_a_registered_remote_mcp_after_a_follow_up() {
    let (fixture, mut hub) = direct_bot_hub("E agora, consegue usar?");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let step = Arc::new(AtomicUsize::new(0));
    let provider = axum::Router::new()
        .route("/chat/completions", post(completion))
        .with_state(step.clone());
    let provider = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let mutable_hub = Arc::get_mut(&mut hub).unwrap();
    let _mcp = register_mcp(mutable_hub).await;
    mutable_hub.env.oauth = OpenAiCodexState::probe(
        &mutable_hub.env.state,
        &fixture.root,
        serde_json::from_value(json!({
            "baseUrl":base_url,"protocol":"openai-completions","authMode":"bearer","tokenField":"max_tokens",
            "models":[{"id":"fixture","name":"Fixture","contextWindow":128000,"maxOutputTokens":4000,
                "supportsTools":true,"supportsImages":false,"reasoning":"none","reasoningLevels":[]}]
        }))
        .unwrap(),
    )
    .unwrap();
    hub.root
        .update(true, |data| {
            let turn = data.turns.last_mut().unwrap();
            turn.wire.splice(0..0, [
                json!({"role":"user","content":"Use o Composio para consultar o resumo semanal."}),
                json!({"type":"function_call","call_id":"old-catalog","name":"jarvito_catalog","arguments":"{\"view\":\"overview\"}"}),
                json!({"type":"function_call_output","call_id":"old-catalog","output":
                    json!({"mcpRegistration":OLD_CATALOG_GUIDANCE}).to_string()}),
                json!({"role":"assistant","content":OLD_REPLY}),
            ]);
            let options = &mut turn.turn.options;
            options.account = "native-probe".into();
            options.model = "fixture".into();
            options.reasoning = None;
            options.workflow = Some(Flow::Standard);
        })
        .unwrap();

    run_turn(
        &hub.root,
        runtime(&hub),
        hub.root_signal.clone(),
        Some(execution(&hub)),
    )
    .await
    .unwrap();
    provider.abort();
    assert_eq!(step.load(Ordering::SeqCst), 5);
    assert!(hub.root.snapshot().unwrap().turns[0]
        .steps
        .iter()
        .any(|step| step.text == "Consulta concluída no MCP."));
    assert_eq!(
        fs::read_to_string(fixture.root.join("mcp-calls")).unwrap(),
        "lookup\n"
    );
}

#[tokio::test]
async fn direct_bot_native_bridge_exposes_global_mcp_and_respects_plan_mode() {
    let (fixture, mut hub) = direct_bot_hub("Confira o resumo semanal.");
    let _mcp = register_mcp(Arc::get_mut(&mut hub).unwrap()).await;
    let mut options = hub.root.snapshot().unwrap().turns[0].options.clone();
    options.mode = Mode::Plan;
    options.executor = crate::claude::Executor::Claude;
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().turn.options = options.clone();
        })
        .unwrap();
    let mut exec = execution(&hub);
    exec.role = Role::Planner;
    let mut bridge = claude_executor::bridge::Bridge::new(
        &hub.root,
        runtime(&hub),
        Some(exec),
        options,
        hub.root_signal.clone(),
        Arc::from([]),
    )
    .await
    .unwrap();
    let tools = claude_executor::mcp_tools(&mut bridge).await.unwrap();
    assert_direct_catalog(&tools, |tool| tool["name"].as_str());
    assert!(tools.iter().any(|tool| tool["name"] == "mcp_activate"));
    assert!(tools.iter().any(|tool| tool["name"] == "call_mcp_tool"));
    let tool = |name: &str, args| ToolCall {
        id: name.into(),
        name: name.into(),
        args,
        status: "running".into(),
        output: String::new(),
        duration_ms: 0,
    };
    let overview = tool("jarvito_catalog", json!({"view":"overview"}));
    let catalog: Value = serde_json::from_str(&bridge.call(&overview).await.unwrap()).unwrap();
    assert_eq!(
        catalog["mcpAccess"]["activate"]["servers"],
        json!([SERVER_NAME])
    );
    bridge
        .call(&tool("mcp_activate", json!({"server":SERVER_NAME})))
        .await
        .unwrap();
    let catalog: Value = serde_json::from_str(&bridge.call(&overview).await.unwrap()).unwrap();
    assert!(catalog["mcpAccess"]["activate"].is_null());
    assert_eq!(
        catalog["mcpAccess"]["searchTools"]["servers"],
        json!([SERVER_NAME])
    );
    let blocked = bridge
        .call(&tool("mcp_search_tools", json!({"query":"mutate"})))
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&blocked).unwrap()["totalMatches"],
        0
    );
    bridge
        .call(&tool("mcp_search_tools", json!({"query":"lookup"})))
        .await
        .unwrap();
    let tools = claude_executor::mcp_tools(&mut bridge).await.unwrap();
    let lookup = tools
        .iter()
        .find(|tool| {
            tool["description"]
                .as_str()
                .is_some_and(|description| description.contains(" / lookup."))
        })
        .unwrap()["name"]
        .as_str()
        .unwrap();
    let result = bridge
        .call(&tool(lookup, json!({"query":QUERY})))
        .await
        .unwrap();
    assert!(result.contains("Documentation: weekly digest"));
    assert_eq!(
        fs::read_to_string(fixture.root.join("mcp-calls")).unwrap(),
        "lookup\n"
    );
}
