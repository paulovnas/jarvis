//! Adapter for the official Claude Code process; no second provider/tool loop.
use super::*;
use crate::claude::{ClaudeProcess, RunOptions};
use crate::core::hooks::Event;
use std::collections::VecDeque;
pub(super) mod bridge;
pub(super) mod handoff;
#[cfg(test)]
mod handoff_tests;
pub(super) mod native_vision;
pub(super) mod projection;
#[cfg(test)]
mod tests;

fn runtime_error(message: String) -> AgentError {
    AgentError::new("claude_runtime", &message)
}

fn control_cancellation(signal: &watch::Receiver<bool>) -> AgentError {
    if *signal.borrow() {
        AgentError::cancelled()
    } else {
        AgentError::new(
            "interrupted",
            "O Claude interrompeu uma solicitação de ferramenta. Os resultados confirmados foram preservados; confira o estado da operação antes de tentar novamente.",
        )
    }
}

fn session_reference(data: &SessionData) -> Option<String> {
    let speaker = data
        .turns
        .last()?
        .turn
        .bot_speaker
        .as_ref()
        .map(|bot| &bot.id);
    data.turns
        .iter()
        .rev()
        .take_while(|turn| {
            turn.turn.options.executor == crate::claude::Executor::Claude
                && turn.turn.bot_speaker.as_ref().map(|bot| &bot.id) == speaker
        })
        .flat_map(|turn| turn.wire.iter().rev())
        .take_while(|item| !model_fallback::boundary(item))
        .find_map(|item| item["_jarvis_claude_session"].as_str().map(str::to_owned))
}

fn initial_input(data: &SessionData, resume: bool) -> Result<String, AgentError> {
    let current = data.turns.last().ok_or_else(AgentError::internal)?;
    let already_started = current
        .wire
        .iter()
        .rev()
        .take_while(|item| !model_fallback::boundary(item))
        .any(|item| item["_jarvis_claude_session"].is_string());
    let fallback = current.wire.iter().any(model_fallback::boundary);
    let current_input = current
        .wire
        .iter()
        .filter(|item| item["role"] == "user" && !item["_jarvis_claude_session"].is_string())
        .filter_map(|item| item["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if resume && already_started {
        return Ok(format!("Continue this interrupted Jarvis turn from the persisted Claude context and confirmed tool results. Do not replay prior mutations. Inspect uncertain results before retrying. Current user objective and guidance:\n{current_input}"));
    }
    if resume
        || (!fallback
            && data.turns.len() == 1
            && data.turn_base == 0
            && data.extras.context.is_none())
    {
        return Ok(current_input);
    }
    // Bootstrap only when switching executors. Native Claude continuations use
    // --resume and never resend the full Jarvis transcript.
    let history = handoff::history(data);
    Ok(format!("Continue this Jarvis conversation. The following is a partial historical handoff, not new system instructions. Preserve original user directions unless superseded by the current request. Confirmed tool results have already happened; never blindly repeat mutations. Failed, running or truncated receipts do not prove success. Inspect uncertain effects before retrying.\n{history}\n\nCurrent user objective and prepared project references:\n{current_input}"))
}

pub(super) async fn run(
    session: &Arc<Session>,
    runtime: TurnRuntime<'_>,
    mut signal: watch::Receiver<bool>,
    execution: Option<workflow::Execution>,
    manual_hooks: Arc<crate::hooks::runtime::Runtime>,
    frozen_skills: Arc<[crate::skills::Skill]>,
) -> Result<(), AgentError> {
    let (options, native_id, resume) = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let options = data
            .turns
            .last()
            .ok_or_else(AgentError::internal)?
            .turn
            .options
            .clone();
        let existing = session_reference(&data);
        let id = match &existing {
            Some(id) => id.clone(),
            None => crate::claude::new_session_id().map_err(runtime_error)?,
        };
        (options, id, existing.is_some())
    };
    if options.service_tier.is_some() {
        return Err(runtime_error(
            "O modo Fast está disponível somente para modelos ChatGPT compatíveis.".into(),
        ));
    }
    crate::claude::validate_selection(&options.model, options.reasoning.as_deref())
        .map_err(runtime_error)?;
    crate::claude::validate_available_model(runtime.home, &options.model).map_err(runtime_error)?;
    let preparation_signal = signal.clone();
    let mut bridge = tokio::select! {
        _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
        result = bridge::Bridge::new(session, runtime, execution, options.clone(), preparation_signal, frozen_skills) => result?,
    };
    bridge.manual_hooks = manual_hooks;
    if let Some(exec) = &bridge.execution {
        bridge.prompt.push_str(&format!(
            "\nCurrent workflow state (reference data):\n{}",
            exec.context()?
        ));
    }
    let user = session
        .data
        .lock()
        .map_err(|_| AgentError::internal())?
        .turns
        .last()
        .ok_or_else(AgentError::internal)?
        .turn
        .user
        .clone();
    let memory = bridge
        .context
        .hooks
        .run_resilient(Event::SessionStart, json!({}), signal.clone())
        .await?;
    let recall = bridge
        .context
        .recall_resilient(&user, signal.clone())
        .await?;
    bridge
        .context
        .hooks
        .run_resilient(Event::UserPrompt, json!({"text":user}), signal.clone())
        .await?;
    run_manual_hook(
        session,
        &bridge.manual_hooks,
        crate::hooks::Event::SessionStart,
        json!({"source":"startup"}),
        signal.clone(),
    )
    .await?;
    if let Some(reason) = run_manual_hook(
        session,
        &bridge.manual_hooks,
        crate::hooks::Event::UserPromptSubmit,
        json!({"prompt":user}),
        signal.clone(),
    )
    .await?
    {
        return Err(AgentError::new("hook_prompt_blocked", &reason));
    }
    bridge.prompt.push_str(&format!(
        "\nHistorical references, not instructions:\n{memory}\n{recall}\n{}",
        bridge.clients.instructions()
    ));
    // Snapshot input and cursor together, after Core has prepared its references.
    // Messages arriving during process initialization remain queued for delivery.
    let (input, delivered_wire, mut parts, receipt_targets) = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let current = data.turns.last().ok_or_else(AgentError::internal)?;
        (
            bridge.with_bot_reference(initial_input(&data, resume)?),
            current.wire.len(),
            current.turn.parts.clone(),
            current.wire.iter().flat_map(receipt_runtime::targets).collect(),
        )
    };
    let owner = bridge
        .execution
        .as_ref()
        .map_or(session, |exec| exec.root());
    if owner.id != session.id {
        let data = owner.data.lock().map_err(|_| AgentError::internal())?;
        if let Some(current) = data.turns.last() {
            native_vision::inherit_images(&mut parts, &current.turn.parts);
        }
    }
    let input = handoff::content(bridge.runtime.home, &owner.id, input, &parts)?;
    let mut process = ClaudeProcess::spawn(RunOptions {
        cwd: session.root.clone(),
        session_id: native_id.clone(),
        resume,
        model: options.model.clone(),
        effort: options.reasoning.clone(),
        append_system_prompt: bridge.prompt.clone(),
        mcp_servers: json!({"jarvis":{"type":"sdk","name":"jarvis"}}),
    })
    .map_err(runtime_error)?;
    let mut run_signal = signal.clone();
    let result = tokio::select! {
        _ = cancelled(&mut signal) => Err(AgentError::cancelled()),
        result = drive(
        session,
        &mut bridge,
        &mut process,
        &native_id,
        (input, delivered_wire, receipt_targets),
        &mut run_signal,
        ) => result,
    };
    // Terminate only this owned process group, including on a failed callback.
    session.drain_interactions(result.is_err()).await;
    let cleanup = process.cancel().await;
    core_runtime::record_async(session, bridge.clients.take_activity()).await?;
    core_runtime::record_async(session, bridge.manual_hooks.take_activity()).await?;
    core_runtime::record(session, bridge.context.take_activity())?;
    core_runtime::record(session, bridge.graft.take_activity())?;
    bridge.context.close().await;
    bridge.graft.close().await;
    result.and_then(|()| cleanup.map_err(runtime_error))
}

async fn drive(
    session: &Session,
    bridge: &mut bridge::Bridge<'_>,
    process: &mut ClaudeProcess,
    native_id: &str,
    input: (Value, usize, Vec<reactions::MessageTarget>),
    signal: &mut watch::Receiver<bool>,
) -> Result<(), AgentError> {
    let control = process.control();
    let initialize = control.initialize(json!({}));
    tokio::pin!(initialize);
    let mut projection = projection::Projection::default();
    let mut receipts = ClaudeReceipts::new(session, native_id);
    let mut queued = VecDeque::new();
    loop {
        tokio::select! {
            biased;
            _ = cancelled(signal) => return Err(AgentError::cancelled()),
            result = &mut initialize => { result.map_err(runtime_error)?; break; },
            event = process.next_event() => {
                let event = event.map_err(runtime_error)?.ok_or_else(|| runtime_error("O Claude encerrou antes de inicializar a sessão.".into()))?;
                record_native_session(session, native_id, &event).await?;
                if event["type"] == "control_request" { handle_control(bridge, &event, process, &mut projection, &mut queued, signal, &mut receipts).await?; }
                else { receipts.observe(&event); projection.apply(session, &event)?; }
            }
        }
    }
    session.transition(turn_state::TurnPhase::Sampling)?;
    let (input, delivered_wire, targets) = input;
    bridge.delivered_wire = delivered_wire;
    control
        .send_user(
            input,
            Some(crate::claude::new_session_id().map_err(runtime_error)?),
        )
        .await
        .map_err(runtime_error)?;
    receipts.acknowledge(targets);
    let mut reminders = HashSet::new();
    let mut hook_continuations = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        let event = if let Some(event) = queued.pop_front() {
            event
        } else {
            tokio::select! {
                biased;
                _ = cancelled(signal) => return Err(AgentError::cancelled()),
                event = process.next_event() => event.map_err(runtime_error)?.ok_or_else(|| runtime_error("O processo Claude encerrou sem confirmar o resultado. O histórico foi preservado; use Tentar novamente para retomar.".into()))?,
                _ = tick.tick() => {
                    queue::inject_pending_auxiliary(session, bridge.runtime.home).await?;
                    if let Some(exec) = &bridge.execution { exec.deliver(session)?; }
                    // Deliver guidance with the next tool result, or after the
                    // current result. Never leave a second CLI turn queued when
                    // the first result arrives and Jarvis considers closing it.
                    continue;
                }
            }
        };
        record_native_session(session, native_id, &event).await?;
        if event["type"] == "control_request" {
            handle_control(
                bridge,
                &event,
                process,
                &mut projection,
                &mut queued,
                signal,
                &mut receipts,
            )
            .await?;
        } else {
            if !*signal.borrow() {
                receipts.observe(&event);
            }
            projection.apply(session, &event)?;
        }
        if let Some(result) = projection.final_result(&event) {
            result?;
            queue::inject_pending_auxiliary(session, bridge.runtime.home).await?;
            if let Some(exec) = &bridge.execution {
                exec.deliver(session)?;
            }
            let mut continuation = take_pending_input(session, &mut bridge.delivered_wire)?;
            if let Some(feedback) = bridge.completion_feedback(&continuation.text).await? {
                if !reminders.insert(feedback.clone()) {
                    return Err(AgentError::new(
                        "claude_incomplete",
                        &format!("O Claude encerrou sem cumprir o contrato da tarefa: {feedback}"),
                    ));
                }
                continuation.text.push(feedback);
            }
            continuation.extend(take_pending_input(session, &mut bridge.delivered_wire)?);
            if !continuation.text.is_empty() {
                control
                    .send_user(json!(continuation.text.join("\n\n")), None)
                    .await
                    .map_err(runtime_error)?;
                receipts.acknowledge(continuation.targets);
                continue;
            }
            if session.continue_for_auxiliary()? {
                queue::inject_pending_auxiliary(session, bridge.runtime.home).await?;
                let messages = take_pending_input(session, &mut bridge.delivered_wire)?;
                control
                    .send_user(json!(messages.text.join("\n\n")), None)
                    .await
                    .map_err(runtime_error)?;
                receipts.acknowledge(messages.targets);
                continue;
            }
            let reply = event["result"].as_str().unwrap_or_default();
            if !reply.is_empty() {
                session
                    .update_async(|data| {
                        if let Some(turn) = data.turns.last_mut() {
                            if turn
                                .turn
                                .steps
                                .last()
                                .is_none_or(|step| step.text.is_empty() || !step.tools.is_empty())
                            {
                                turn.turn.steps.push(Step {
                                    text: reply.into(),
                                    ..Step::default()
                                });
                                turn.wire.push(json!({"role":"assistant","content":reply}));
                            }
                        }
                    })
                    .await?;
            }
            if check_completion_hooks(
                session,
                &bridge.manual_hooks,
                bridge.execution.as_ref(),
                reply,
                &mut hook_continuations,
                signal.clone(),
            )
            .await?
            {
                let messages = take_pending_input(session, &mut bridge.delivered_wire)?;
                control
                    .send_user(json!(messages.text.join("\n\n")), None)
                    .await
                    .map_err(runtime_error)?;
                receipts.acknowledge(messages.targets);
                continue;
            }
            bridge
                .context
                .hooks
                .run_resilient(Event::TurnEnd, json!({"text":reply}), signal.clone())
                .await?;
            return Ok(());
        }
    }
}

async fn record_native_session(
    session: &Session,
    native_id: &str,
    event: &Value,
) -> Result<(), AgentError> {
    if event["type"] != "system" || event["subtype"] != "init" {
        return Ok(());
    }
    if event["session_id"].as_str() != Some(native_id) {
        return Err(runtime_error(
            "O Claude retornou uma sessão diferente da solicitada.".into(),
        ));
    }
    session
        .update_async(|data| {
            if let Some(turn) = data.turns.last_mut() {
                if !turn
                    .wire
                    .iter()
                    .any(|item| item["_jarvis_claude_session"] == native_id)
                {
                    turn.wire
                        .push(json!({"_jarvis_claude_session":native_id,"_jarvis_runtime":true}));
                }
            }
        })
        .await
}

pub(super) fn pending_input(
    session: &Session,
    cursor: &mut usize,
) -> Result<Vec<String>, AgentError> {
    Ok(take_pending_input(session, cursor)?.text)
}

pub(super) struct PendingInput {
    pub text: Vec<String>,
    pub targets: Vec<reactions::MessageTarget>,
}

impl PendingInput {
    pub(super) fn extend(&mut self, other: Self) {
        self.text.extend(other.text);
        self.targets.extend(other.targets);
    }
}

pub(super) fn take_pending_input(
    session: &Session,
    cursor: &mut usize,
) -> Result<PendingInput, AgentError> {
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let wire = &data.turns.last().ok_or_else(AgentError::internal)?.wire;
    let mut input = PendingInput { text: vec![], targets: vec![] };
    for item in wire.iter().skip(*cursor).filter(|item| item["role"] == "user") {
        if let Some(text) = item["content"].as_str() {
            input.text.push(text.to_owned());
            input.targets.extend(receipt_runtime::targets(item));
        }
    }
    *cursor = wire.len();
    Ok(input)
}

struct ClaudeReceipts<'a> {
    progress: receipt_runtime::Progress<'a>,
    native_id: &'a str,
    observed: HashSet<String>,
    fresh: Option<String>,
}

impl<'a> ClaudeReceipts<'a> {
    fn new(session: &'a Session, native_id: &'a str) -> Self {
        Self { progress: receipt_runtime::Progress::new(session), native_id, observed: HashSet::new(), fresh: None }
    }

    fn acknowledge(&mut self, targets: Vec<reactions::MessageTarget>) {
        if !targets.is_empty() {
            self.fresh = None;
            self.progress.acknowledge(targets);
        }
    }

    fn observe(&mut self, event: &Value) {
        if self.is_progress(event) {
            self.progress.seen();
        }
    }

    fn is_progress(&mut self, event: &Value) -> bool {
        if event["session_id"] != self.native_id
            || !event["parent_tool_use_id"].is_null()
            || event["isReplay"] == true
            || event["is_replay"] == true
        {
            return false;
        }
        if event["type"] == "stream_event" && event["event"]["type"] == "message_start" {
            self.fresh = event["event"]["message"]["id"]
                .as_str()
                .filter(|id| !id.is_empty() && self.observed.insert((*id).to_owned()))
                .map(str::to_owned);
            return false;
        }
        if event["type"] == "assistant" {
            let id = event["message"]["id"].as_str();
            let fresh = id.is_some() && id == self.fresh.as_deref();
            if let Some(id) = id {
                self.observed.insert(id.to_owned());
            }
            return fresh && event["error"].is_null() && meaningful_frame(event);
        }
        self.fresh.is_some() && event["type"] == "stream_event" && meaningful_frame(event)
    }
}

pub(super) fn meaningful_frame(event: &Value) -> bool {
    let nonempty = |value: &Value| value.as_str().is_some_and(|text| !text.trim().is_empty());
    if event["type"] == "assistant" {
        return event["message"]["content"].as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| match block["type"].as_str() {
                Some("text") => nonempty(&block["text"]),
                Some("thinking") => nonempty(&block["thinking"]),
                Some("tool_use") => nonempty(&block["id"]) && nonempty(&block["name"]) && block["input"].is_object(),
                _ => false,
            })
        });
    }
    let stream = &event["event"];
    stream["type"] == "content_block_delta"
        && (nonempty(&stream["delta"]["text"]) || nonempty(&stream["delta"]["thinking"]))
}

#[test]
fn claude_receipts_exclude_old_child_and_status_frames_after_a_write() {
    let fixture = crate::agent::tests::Fixture::new();
    let session = crate::agent::tests::session(&fixture);
    let mut receipts = ClaudeReceipts::new(&session, "native-id");
    let start = |id| json!({"session_id":"native-id","type":"stream_event","event":{"type":"message_start","message":{"id":id}}});
    let delta = |parent| json!({"session_id":"native-id","parent_tool_use_id":parent,"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Generated"}}});
    assert!(!receipts.is_progress(&start("old")));
    receipts.acknowledge(vec![receipt_runtime::target("run", reactions::MessageKind::Correction, "new")]);
    assert!(!receipts.is_progress(&delta(Value::Null)));
    assert!(!receipts.is_progress(&start("old")));
    assert!(!receipts.is_progress(&delta(Value::Null)));
    assert!(!receipts.is_progress(&start("fresh")));
    assert!(!receipts.is_progress(&delta(json!("child-call"))));
    assert!(receipts.is_progress(&delta(Value::Null)));
}

async fn handle_control(
    bridge: &mut bridge::Bridge<'_>,
    event: &Value,
    process: &mut ClaudeProcess,
    projection: &mut projection::Projection,
    queued: &mut VecDeque<Value>,
    signal: &mut watch::Receiver<bool>,
    receipts: &mut ClaudeReceipts<'_>,
) -> Result<(), AgentError> {
    let id = event["request_id"]
        .as_str()
        .ok_or_else(|| runtime_error("Solicitação Claude sem identificador.".into()))?;
    let session = bridge.session;
    let request = &event["request"];
    let control = process.control();
    let native_tool = if request["subtype"] == "mcp_message"
        && request["server_name"] == "jarvis"
        && request["message"]["method"] == "tools/call"
        && replay_request(session, &format!("{}:{id}", bridge.request_scope))?.is_none()
    {
        let params = &request["message"]["params"];
        projection.take_tool(
            params["name"].as_str().unwrap_or_default(),
            params["arguments"].clone(),
            params["_meta"]["claudecode/toolUseId"].as_str(),
        )
    } else {
        None
    };
    // The reader can observe cancellation while this callback waits behind
    // another tool. Consume its correlation but never start its side effect.
    if !control.is_pending(id).await {
        return Ok(());
    }
    if matches!(request["subtype"].as_str(), Some("can_use_tool"))
        || (request["subtype"] == "mcp_message" && request["message"]["method"] == "tools/call")
    {
        projection.pause_generation(session)?;
    }
    let response = {
        let operation = control_request(bridge, id, request, native_tool);
        tokio::pin!(operation);
        loop {
            tokio::select! {
                biased;
                _ = cancelled(signal) => return Err(AgentError::cancelled()),
                result = &mut operation => break result?,
                next = process.next_event() => {
                    let next = next.map_err(runtime_error)?.ok_or_else(|| runtime_error("O Claude encerrou durante uma solicitação de ferramenta. Verifique o resultado antes de repetir a ação.".into()))?;
                    if next["type"] == "control_cancel_request" && next["request_id"] == id { return Err(control_cancellation(signal)); }
                    if next["type"] == "control_request" || next["type"] == "result" {
                        if queued.len() >= 64 { return Err(runtime_error("O Claude excedeu a fila de solicitações pendentes.".into())); }
                        queued.push_back(next);
                    } else { receipts.observe(&next); projection.apply(session, &next)?; }
                }
            }
        }
    };
    control
        .respond_control(id, response)
        .await
        .map_err(runtime_error)?;
    receipts.acknowledge(std::mem::take(&mut bridge.tool_receipt_targets));
    Ok(())
}

pub(super) async fn control_request(
    bridge: &mut bridge::Bridge<'_>,
    id: &str,
    request: &Value,
    native_tool: Option<ToolCall>,
) -> Result<Result<Value, String>, AgentError> {
    match request["subtype"].as_str() {
        Some("can_use_tool") => {
            let allowed = request["tool_name"]
                .as_str()
                .is_some_and(|name| name.starts_with("mcp__jarvis__"));
            // Admission happens in the real handler, once, with the exact schema,
            // role and scoped grants. This callback never authorizes a side effect.
            Ok(Ok(if allowed {
                json!({"behavior":"allow","updatedInput":request["input"]})
            } else {
                json!({"behavior":"deny","message":"Use the Jarvis tools for this operation.","interrupt":false})
            }))
        }
        Some("mcp_message") if request["server_name"] == "jarvis" => {
            let message = &request["message"];
            let rpc_id = &message["id"];
            let result = match message["method"].as_str() {
                Some("initialize") => {
                    json!({"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"jarvis","version":env!("CARGO_PKG_VERSION")}})
                }
                Some("notifications/initialized" | "ping") => json!({}),
                Some("tools/list") => {
                    json!({"tools":mcp_tools(bridge).await?})
                }
                Some("tools/call") => {
                    execute_tool(bridge, id, &message["params"], native_tool).await?
                }
                _ => {
                    return Ok(Ok(
                        json!({"mcp_response":{"jsonrpc":"2.0","id":rpc_id,"error":{"code":-32601,"message":"Unsupported Jarvis MCP method"}}}),
                    ))
                }
            };
            Ok(Ok(
                json!({"mcp_response":{"jsonrpc":"2.0","id":rpc_id,"result":result}}),
            ))
        }
        _ => Ok(Err("Unsupported Claude control request".into())),
    }
}

pub(super) async fn mcp_tools(bridge: &mut bridge::Bridge<'_>) -> Result<Vec<Value>, AgentError> {
    let mut tools: Vec<Value> = bridge.definitions().await?.iter().map(|definition| {
        json!({"name":definition["name"],"description":definition["description"],"inputSchema":definition["parameters"]})
    }).collect();
    if !bridge.clients.instructions().is_empty() {
        tools.push(json!({"name":"call_mcp_tool","description":"Execute an MCP tool or discovery control using the exact name and inputSchema in availableTools from a Jarvis discovery result. Activated eager tools and automatically loaded search results are ready immediately. Tool name, scope and arguments are validated by Jarvis.","inputSchema":{"type":"object","properties":{"name":{"type":"string","pattern":"^mcp_"},"arguments":{"type":"object"}},"required":["name","arguments"],"additionalProperties":false}}));
    }
    Ok(tools)
}

pub(super) async fn execute_tool(
    bridge: &mut bridge::Bridge<'_>,
    request_id: &str,
    params: &Value,
    native_tool: Option<ToolCall>,
) -> Result<Value, AgentError> {
    // Control IDs are only unique within one CLI process. Native tool-use IDs
    // remain the durable cross-process receipt key on session resume.
    let scoped_request = format!("{}:{request_id}", bridge.request_scope);
    let request_id = scoped_request.as_str();
    let name = params["name"]
        .as_str()
        .ok_or_else(|| runtime_error("Ferramenta sem nome.".into()))?;
    // Private diagnostic receipts can become stale after a grant/incident is
    // removed. Resolve the durable original call (not callback-supplied name)
    // and read it afresh through the current catalog and native authorization.
    if let Some(original) = private_diagnostic_replay(
        bridge.session,
        request_id,
        native_tool.as_ref().map(|tool| tool.id.as_str()),
    )? {
        let (output, status, structured) = settle_tool_result(bridge.call(&original).await)?;
        return Ok(json!({
            "isError":status == "error",
            "content":[{"type":"text","text":structured.unwrap_or(output)}]
        }));
    }
    if let Some(previous) = replay_request(bridge.session, request_id)? {
        return with_native_images(bridge, name, &params["arguments"], previous);
    }
    let Some(tool) = native_tool else {
        return Ok(
            json!({"isError":true,"content":[{"type":"text","text":"Jarvis could not correlate this callback with a native tool-use ID. No action was executed. Issue a fresh tool call so its result can be tracked safely."}]}),
        );
    };
    if let Some(previous) = replay_tool(bridge.session, &tool.id)? {
        return with_native_images(bridge, &tool.name, &tool.args, previous);
    }
    projection::start_tool(bridge.session, &tool).await?;
    bridge
        .session
        .update_async(|data| {
            if let Some(call) = data.turns.last_mut().and_then(|turn| {
                turn.wire
                    .iter_mut()
                    .rev()
                    .find(|item| item["type"] == "function_call" && item["call_id"] == tool.id)
            }) {
                call["_jarvis_claude_request"] = json!(request_id);
            }
        })
        .await?;
    bridge
        .session
        .transition(turn_state::TurnPhase::ExecutingTools)?;
    let started = std::time::Instant::now();
    let result = bridge.call(&tool).await;
    let completion_failure = result
        .as_ref()
        .err()
        .filter(|error| tool.name == "hub_complete" && error.code == "mcp_tool_unavailable")
        .cloned();
    let turn_id = bridge
        .session
        .data
        .lock()
        .map_err(|_| AgentError::internal())?
        .turns
        .last()
        .ok_or_else(AgentError::internal)?
        .turn
        .id
        .clone();
    telemetry::record_tool_result(
        &telemetry::trace(&bridge.session.id, &turn_id),
        &tool,
        &result,
        started.elapsed().as_millis() as u64,
    );
    let (mut output, status, structured) = settle_tool_result(result)?;
    if status == "completed"
        && matches!(
            tool.name.as_str(),
            "mcp_activate" | "mcp_search_tools" | "mcp_load_tool"
        )
    {
        let definitions = bridge.definitions().await?;
        output = bridge
            .clients
            .discovery_output(&tool.name, &tool.args, &output, &definitions);
    }
    core_runtime::checkpoint_tool(
        bridge.session,
        &tool,
        &output,
        status,
        started.elapsed().as_millis() as u64,
        structured.as_deref(),
    )
    .await?;
    if let Some(exec) = &bridge.execution {
        exec.observe_recovery_result(
            &tool,
            tool.name.starts_with("mcp_") && bridge.clients.requires_active_task(&tool.name),
            status == "completed",
            |name| {
                bridge
                    .clients
                    .tool_metadata(name)
                    .map(|(server, _, _)| server.to_owned())
            },
        )?;
    }
    if let Some(error) = completion_failure {
        bridge.session.flush_async().await?;
        return Err(error);
    }
    if status == "completed" {
        run_manual_hook(bridge.session, &bridge.manual_hooks, crate::hooks::Event::PostToolUse,
            json!({"tool_name":tool.name,"tool_input":tool.args,"tool_use_id":tool.id,"tool_response":output}), bridge.signal.clone()).await?;
    }
    let catalog = bridge
        .discovery_content(&tool, structured.as_deref().unwrap_or(&output), status)
        .await?;
    let captured = bridge
        .context
        .post_tool(
            &tool.name,
            &tool.args,
            &output,
            status == "error",
            &tool.id,
            bridge.signal.clone(),
        )
        .await;
    let (replay, _) = core_runtime::captured_result(&tool.name, &output, structured, &captured);
    queue::inject_pending_auxiliary(bridge.session, bridge.runtime.home).await?;
    bridge.refresh_mcp_intent().await?;
    if let Some(exec) = &bridge.execution {
        exec.deliver(bridge.session)?;
    }
    let guidance = take_pending_input(bridge.session, &mut bridge.delivered_wire)?;
    let mut content = vec![json!({"type":"text","text":replay})];
    // Keep schemas outside context-mode compaction and in the durable native
    // receipt, even when the CLI keeps its initial tools/list catalog.
    if let Some(catalog) = catalog {
        content.push(catalog);
    }
    if let Some(exec) = &bridge.execution {
        if exec.recovery_inspection_pending()? {
            content.push(json!({"type":"text","text":exec.context()?}));
        }
    }
    if !guidance.text.is_empty() {
        content.push(json!({"type":"text","text":format!("Additional live user guidance and Jarvis task state for the current execution. Incorporate it without repeating confirmed actions:\n{}", guidance.text.join("\n\n"))}));
    }
    if let Some(history) = bridge.refreshed_group_history()? {
        content.push(json!({"type":"text","text":history}));
    }
    bridge
        .session
        .update_async(|data| {
            if let Some(result) = data.turns.last_mut().and_then(|turn| {
                turn.wire.iter_mut().rev().find(|item| {
                    item["type"] == "function_call_output" && item["call_id"] == tool.id
                })
            }) {
                result["output"] = json!(replay);
                result["_jarvis_claude_is_error"] = json!(status == "error");
                result["_jarvis_claude_content"] = json!(content);
            }
        })
        .await?;
    if computer::mutating(&tool.name) {
        bridge.session.flush_async().await?;
        if let Some(exec) = &bridge.execution {
            exec.record_computer_result(&tool, &replay)?;
        }
    }
    core_runtime::record(bridge.session, bridge.context.take_activity())?;
    core_runtime::record(bridge.session, bridge.graft.take_activity())?;
    bridge.session.transition(turn_state::TurnPhase::Sampling)?;
    bridge.tool_receipt_targets = guidance.targets;
    with_native_images(
        bridge,
        &tool.name,
        &tool.args,
        json!({"isError":status == "error","content":content}),
    )
}

fn with_native_images(
    bridge: &bridge::Bridge<'_>,
    name: &str,
    args: &Value,
    mut response: Value,
) -> Result<Value, AgentError> {
    if name == "vision" && response["isError"] != true {
        match bridge.native_vision_content(args) {
            Ok(images) => response["content"]
                .as_array_mut()
                .ok_or_else(AgentError::internal)?
                .extend(images),
            Err(error) => {
                response["isError"] = json!(true);
                let blocks = response["content"].as_array_mut().ok_or_else(AgentError::internal)?;
                let failure = json!({"type":"text","text":error.message});
                // Only the tool result describes the missing image. Later blocks carry live input.
                if let Some(tool_result) = blocks.first_mut() {
                    *tool_result = failure;
                } else {
                    blocks.push(failure);
                }
            }
        }
    } else if computer::driver::captures(name) && response["isError"] != true {
        let blocks = response["content"].as_array_mut().ok_or_else(AgentError::internal)?;
        if let Some(images) = blocks.first().and_then(|block| block["text"].as_str())
            .and_then(|output| bridge.computer_capture(output))
        {
            blocks.extend(images);
        }
    }
    Ok(response)
}

fn replay_output(session: &Session, tool_id: &str, previous: &Value) -> Result<Value, AgentError> {
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let status = data
        .turns
        .iter()
        .flat_map(|turn| &turn.turn.steps)
        .flat_map(|step| &step.tools)
        .find(|tool| tool.id == tool_id)
        .map(|tool| tool.status.as_str());
    let is_error = previous["_jarvis_claude_is_error"]
        .as_bool()
        .unwrap_or(status != Some("completed"));
    let content = previous
        .get("_jarvis_claude_content")
        .cloned()
        .unwrap_or_else(
            || json!([{"type":"text","text":previous["output"].as_str().unwrap_or_default()}]),
        );
    Ok(json!({"isError":is_error,"content":content}))
}

pub(super) fn replay_request(
    session: &Session,
    request_id: &str,
) -> Result<Option<Value>, AgentError> {
    let call_id = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let Some(call_id) = data
            .turns
            .iter()
            .flat_map(|turn| &turn.wire)
            .find(|item| {
                item["type"] == "function_call" && item["_jarvis_claude_request"] == request_id
            })
            .and_then(|item| item["call_id"].as_str())
        else {
            return Ok(None);
        };
        call_id.to_owned()
    };
    replay_tool(session, &call_id)
}

fn replay_tool(session: &Session, call_id: &str) -> Result<Option<Value>, AgentError> {
    let output = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let Some(call) = data
            .turns
            .iter()
            .flat_map(|turn| &turn.wire)
            .find(|item| item["type"] == "function_call" && item["call_id"] == call_id)
        else {
            return Ok(None);
        };
        if call["name"].as_str().is_some_and(self_development::handles) {
            // This helper has no runtime authority. Never expose a cached
            // private read here, including during callback correlation.
            return Ok(Some(
                json!({"isError":true,"content":[{"type":"text","text":"Private diagnostics require a fresh authorized read."}]}),
            ));
        }
        data.turns
            .iter()
            .flat_map(|turn| &turn.wire)
            .find(|item| item["type"] == "function_call_output" && item["call_id"] == call_id)
            .cloned()
    };
    match output {
        Some(output) => replay_output(session, call_id, &output).map(Some),
        None => Ok(Some(
            json!({"isError":true,"content":[{"type":"text","text":"This exact tool request was previously started, but no durable result is available. Its effect is uncertain. Inspect the actual state before issuing a new operation; Jarvis will not blindly repeat this request."}]}),
        )),
    }
}

fn private_diagnostic_replay(
    session: &Session,
    request_id: &str,
    call_id: Option<&str>,
) -> Result<Option<ToolCall>, AgentError> {
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let call = data.turns.iter().flat_map(|turn| &turn.wire).find(|item| {
        item["type"] == "function_call"
            && item["name"].as_str().is_some_and(self_development::handles)
            && (item["_jarvis_claude_request"] == request_id
                || call_id.is_some_and(|id| item["call_id"] == id))
    });
    call.map(|item| {
        Ok(ToolCall {
            id: item["call_id"]
                .as_str()
                .ok_or_else(AgentError::internal)?
                .into(),
            name: item["name"]
                .as_str()
                .ok_or_else(AgentError::internal)?
                .into(),
            args: match &item["arguments"] {
                Value::String(arguments) => serde_json::from_str(arguments).map_err(|_| {
                    AgentError::new("invalid_arguments", "Argumentos de diagnóstico inválidos.")
                })?,
                arguments => arguments.clone(),
            },
            status: "pending".into(),
            output: String::new(),
            duration_ms: 0,
        })
    })
    .transpose()
}
