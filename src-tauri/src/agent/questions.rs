use super::{
    bot_runtime::{GroupMessage, GroupMessageKind, Speaker},
    cancelled, next_revision,
    workflow::Execution,
    AgentError, AgentState, ChatSnapshot, Session, ToolCall,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::{oneshot, watch};
mod visual;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionOption {
    label: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview: Option<visual::Preview>,
    #[serde(default)]
    recommended: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Question {
    id: String,
    question: String,
    #[serde(default)]
    options: Vec<QuestionOption>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    questions: Vec<Question>,
    #[serde(default)]
    require_explicit_answer: bool,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingQuestion {
    pub(super) turn_id: String,
    pub(super) tool_id: String,
    pub(super) questions: Vec<Question>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deadline_at: Option<u64>,
}
pub(super) struct Pending {
    pub request: PendingQuestion,
    started: std::time::Instant,
    reply: oneshot::Sender<String>,
    claimed: Arc<AtomicBool>,
    _receipt: Option<super::turn_state::InteractionReceipt>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Answer {
    id: String,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected_label: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    cancelled: bool,
    answers: Vec<Answer>,
}
fn invalid(message: &str) -> AgentError {
    AgentError::new("invalid_question", message)
}
fn bounded(value: &str, maximum: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= maximum
}
fn parse_request(args: &Value) -> Result<Request, AgentError> {
    let request: Request = serde_json::from_value(args.clone())
        .map_err(|_| invalid("Formato de perguntas inválido."))?;
    if !(1..=3).contains(&request.questions.len()) {
        return Err(invalid("Envie de uma a três perguntas por vez."));
    }
    let mut ids = HashSet::new();
    for question in &request.questions {
        if !bounded(&question.id, 64)
            || !ids.insert(&question.id)
            || !bounded(&question.question, 1000)
            || question.options.len() > 6
        {
            return Err(invalid(
                "Perguntas devem ter identificadores únicos, texto curto e até seis opções.",
            ));
        }
        let mut labels = HashSet::new();
        let mut recommended = 0;
        for option in &question.options {
            recommended += usize::from(option.recommended);
            if option
                .preview
                .as_ref()
                .is_some_and(|preview| !preview.valid())
            {
                return Err(invalid(
                    "Prévia visual inválida. Verifique os limites e o formato.",
                ));
            }
            if !bounded(&option.label, 200)
                || !labels.insert(option.label.trim())
                || option
                    .description
                    .as_ref()
                    .is_some_and(|text| text.chars().count() > 500)
            {
                return Err(invalid("As opções devem ser curtas e distintas."));
            }
        }
        if recommended > 1 {
            return Err(invalid(
                "Cada pergunta pode ter apenas uma opção recomendada.",
            ));
        }
    }
    Ok(request)
}
fn validate_response(request: &PendingQuestion, response: &Response) -> Result<(), AgentError> {
    if response.cancelled {
        return if response.answers.is_empty() {
            Ok(())
        } else {
            Err(invalid(
                "Uma solicitação cancelada não pode conter respostas.",
            ))
        };
    }
    if response.answers.len() != request.questions.len() {
        return Err(invalid("Responda todas as perguntas antes de enviar."));
    }
    let mut ids = HashSet::new();
    for answer in &response.answers {
        let question = request
            .questions
            .iter()
            .find(|question| question.id == answer.id)
            .ok_or_else(|| invalid("Esta resposta não corresponde às perguntas abertas."))?;
        if !ids.insert(&answer.id) || !bounded(&answer.value, 4000) {
            return Err(invalid(
                "Cada pergunta precisa de uma resposta válida, com até 4.000 caracteres.",
            ));
        }
        if let Some(label) = &answer.selected_label {
            if answer.value != *label
                || !question.options.iter().any(|option| option.label == *label)
            {
                return Err(invalid(
                    "A opção escolhida não foi oferecida nesta pergunta.",
                ));
            }
        }
    }
    Ok(())
}
fn recommended_response(request: &Request) -> Option<Response> {
    if request.require_explicit_answer {
        return None;
    }
    let answers = request
        .questions
        .iter()
        .map(|question| {
            let option = question.options.iter().find(|option| option.recommended)?;
            Some(Answer {
                id: question.id.clone(),
                value: option.label.clone(),
                selected_label: Some(option.label.clone()),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Response {
        cancelled: false,
        answers,
    })
}
pub(super) fn definition() -> Value {
    json!({
        "type": "function", "name": "ask_user",
        "description": "Ask the user 1-3 concise clarification questions and wait for their answers in the Jarvis UI. Use this instead of listing questions/options in chat when missing preferences, requirements or decisions materially affect the task and cannot be resolved from available evidence. Write questions and choices in the response language configured by the shared system instructions. Supply 0-6 distinct choices per question; descriptions are optional and should only explain useful tradeoffs. Mark exactly one option as recommended whenever choices are supplied. By default, after the user's configured countdown, Jarvis may automatically use the recommendation only if the user has not interacted with the questions. Typing, selecting or navigating pauses automatic answering for the entire request. Set requireExplicitAnswer=true when an explicit user choice is required, including optional improvements that expand the requested scope: recommendations remain visible, but automatic selection and the countdown are disabled until the user submits or dismisses the questions. The UI always includes a free-text answer: do not add Other/manual answer options. A cancelled response means the user did not answer: do not invent an answer or treat it as authorization. This tool collects user input; it does not replace tool execution approvals.",
        "parameters": {
            "type": "object", "additionalProperties": false, "required": ["questions"],
            "properties": {"requireExplicitAnswer": {"type": "boolean", "default": false, "description": "Require an explicit submitted answer. Disables automatic recommendation selection and the countdown; recommendations remain visible. Use for optional changes outside the requested scope."}, "questions": {"type": "array", "minItems": 1, "maxItems": 3,
                "items": {"type": "object", "additionalProperties": false, "required": ["id", "question"],
                    "properties": {
                        "id": {"type": "string", "minLength": 1, "maxLength": 64},
                        "question": {"type": "string", "minLength": 1, "maxLength": 1000},
                        "options": {"type": "array", "maxItems": 6, "items": {
                            "type": "object", "additionalProperties": false, "required": ["label"],
                            "properties": {"label": {"type": "string", "minLength": 1, "maxLength": 200}, "description": {"type": "string", "maxLength": 500}, "recommended": {"type": "boolean", "description": "Mark one option per question as the recommended default."}, "preview": visual::schema()}
                        }}
                    }
                }
            }}
        }
    })
}
pub(super) fn cancelled_output() -> String {
    json!({"cancelled": true, "answers": []}).to_string()
}
pub(super) async fn execute(
    session: &Session,
    tool: &ToolCall,
    mut signal: watch::Receiver<bool>,
    timeout_seconds: u16,
    execution: Option<&Execution>,
) -> Result<String, AgentError> {
    let request = parse_request(&tool.args)?;
    if *signal.borrow() {
        return Err(AgentError::cancelled());
    }
    let (enabled, speaker, question_turn) = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let turn = &data.turns.last().ok_or_else(AgentError::internal)?.turn;
        (
            !turn.options.unattended() || turn.bot_speaker.is_some(),
            turn.bot_speaker.clone(),
            turn.id.clone(),
        )
    };
    if !enabled {
        return Ok(json!({
            "status":"unattended",
            "guidance":"Continue with a documented assumption if the decision is reversible. If required access or information is missing, finish independent work and report the exact blocker. No user response was collected."
        }).to_string());
    }
    let mut automatic = recommended_response(&request);
    let (reply, mut received) = oneshot::channel();
    let claimed = Arc::new(AtomicBool::new(false));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX);
    let deadline_at = automatic
        .as_ref()
        .map(|_| now.saturating_add(u64::from(timeout_seconds) * 1_000));
    let owner = execution.map_or(session, |run| run.root().as_ref());
    let assignment = execution.and_then(Execution::bot_assignment_id);
    let public_question = speaker
        .map(|speaker| {
            let root_turn = owner
                .data
                .lock()
                .map_err(|_| AgentError::internal())?
                .active
                .as_ref()
                .map(|active| active.id.clone())
                .ok_or_else(AgentError::cancelled)?;
            let id = format!("question:{question_turn}:{}", tool.id);
            let mut message = GroupMessage::new(
                id.clone(),
                speaker,
                Speaker {
                    id: "human".into(),
                    name: "Você".into(),
                },
                request
                    .questions
                    .iter()
                    .map(|question| question.question.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                GroupMessageKind::Question,
            );
            message.assignment_id = assignment.map(str::to_owned);
            message.question = Some(json!({
                "turnId": question_turn, "toolId": tool.id, "questions": request.questions,
            }));
            if let Some(snapshot) = owner.record_group_message(&root_turn, message)? {
                (owner.emit)(snapshot);
            }
            Ok::<_, AgentError>((root_turn, id))
        })
        .transpose()?;
    let mut turn_id = String::new();
    session
        .update_async(|data| {
            if let Some(active) = &mut data.active {
                turn_id.clone_from(&active.id);
                active.wait_for_question(Pending {
                    request: PendingQuestion {
                        turn_id: active.id.clone(),
                        tool_id: tool.id.clone(),
                        questions: request.questions,
                        deadline_at,
                    },
                    started: std::time::Instant::now(),
                    reply,
                    claimed: claimed.clone(),
                    _receipt: None,
                });
            }
        })
        .await?;
    let _human_wait = session.measure(super::telemetry::Phase::HumanWait);
    let timeout = tokio::time::sleep(std::time::Duration::from_secs(u64::from(timeout_seconds)));
    tokio::pin!(timeout);
    let result = loop {
        tokio::select! {
            biased;
            _ = cancelled(&mut signal) => {
                if claimed.load(Ordering::Acquire) {
                    let _ = (&mut received).await;
                }
                break Err(AgentError::cancelled());
            },
            result = &mut received => break result.map_err(|_| AgentError::cancelled()),
            _ = &mut timeout, if automatic.is_some() => {
                let response = automatic.take().ok_or_else(AgentError::internal)?;
                // Check interaction under the same lock that commits an answer. A
                // paused or manually answered question must never be auto-answered.
                if let Some((pending, output, elapsed)) = claim_answer(session, &turn_id, &tool.id, response, true)? {
                    session.record_interaction_result_async(&turn_id, &tool.id, &output, elapsed).await?;
                    let _ = pending.reply.send(output);
                }
            },
        }
    };
    if let Some((root_turn, id)) = public_question {
        let response = result
            .as_ref()
            .ok()
            .and_then(|output| serde_json::from_str::<Response>(output).ok());
        owner
            .update_async(|data| {
                let publication = data
                    .turns
                    .last_mut()
                    .filter(|turn| turn.turn.id == root_turn)
                    .and_then(|turn| {
                        turn.turn
                            .bot_messages
                            .iter_mut()
                            .find(|message| message.id == id)
                    })
                    .and_then(|message| message.question.as_mut());
                if let Some(question) = publication {
                    question["response"] = json!(response);
                    question["closed"] = Value::Bool(true);
                    question["resolvedAt"] = json!(super::now());
                }
            })
            .await?;
    }
    result
}
#[tauri::command]
pub fn pause_agent_question(
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    turn_id: String,
    tool_id: String,
) -> Result<ChatSnapshot, AgentError> {
    let session = agent.existing(&conversation_id)?;
    pause(&session, &turn_id, &tool_id)
}

pub(super) fn pause(
    session: &Session,
    turn_id: &str,
    tool_id: &str,
) -> Result<ChatSnapshot, AgentError> {
    let mut data = session.data.lock().map_err(|_| AgentError::internal())?;
    let pending = data
        .active
        .as_mut()
        .filter(|active| active.id == turn_id && active.accepts_interaction())
        .and_then(|active| active.pending_question_mut())
        .filter(|pending| pending.request.tool_id == tool_id)
        .ok_or_else(|| {
            AgentError::new(
                "stale_question",
                "Esta solicitação de perguntas não está mais ativa.",
            )
        })?;
    pending.request.deadline_at = None;
    data.revision = next_revision();
    let snapshot = session.snapshot_data(&data);
    drop(data);
    (session.emit)(snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub async fn answer_agent_question(
    agent: tauri::State<'_, AgentState>,
    conversation_id: String,
    turn_id: String,
    tool_id: String,
    response: Response,
) -> Result<ChatSnapshot, AgentError> {
    let session = agent.existing(&conversation_id)?;
    tauri::async_runtime::spawn_blocking(move || answer(&session, &turn_id, &tool_id, response))
        .await
        .map_err(|_| AgentError::internal())?
}
pub(super) fn answer(
    session: &Session,
    turn_id: &str,
    tool_id: &str,
    response: Response,
) -> Result<ChatSnapshot, AgentError> {
    answer_inner(session, turn_id, tool_id, response, false)?.ok_or_else(AgentError::internal)
}

fn answer_inner(
    session: &Session,
    turn_id: &str,
    tool_id: &str,
    response: Response,
    automatic: bool,
) -> Result<Option<ChatSnapshot>, AgentError> {
    let Some((pending, output, elapsed)) =
        claim_answer(session, turn_id, tool_id, response, automatic)?
    else {
        return Ok(None);
    };
    let snapshot = session.record_interaction_result(turn_id, tool_id, &output, elapsed)?;
    let _ = pending.reply.send(output);
    Ok(Some(snapshot))
}

fn claim_answer(
    session: &Session,
    turn_id: &str,
    tool_id: &str,
    response: Response,
    automatic: bool,
) -> Result<Option<(Pending, String, u64)>, AgentError> {
    let mut data = session.data.lock().map_err(|_| AgentError::internal())?;
    if data.storage_failed {
        return Err(AgentError::storage());
    }
    let pending = data
        .active
        .as_ref()
        .filter(|active| active.id == turn_id && active.accepts_interaction())
        .and_then(|active| active.pending_question())
        .filter(|pending| pending.request.tool_id == tool_id);
    if automatic && pending.is_none_or(|pending| pending.request.deadline_at.is_none()) {
        return Ok(None);
    }
    let pending = pending.ok_or_else(|| {
        AgentError::new(
            "stale_question",
            "Esta solicitação de perguntas não está mais ativa.",
        )
    })?;
    validate_response(&pending.request, &response)?;
    let output = serde_json::to_string(&response).map_err(|_| AgentError::internal())?;
    let elapsed = pending.started.elapsed().as_millis() as u64;
    let active = data.active.as_mut().ok_or_else(AgentError::internal)?;
    let mut pending = active.take_question().ok_or_else(AgentError::internal)?;
    pending._receipt = Some(active.claim_interaction());
    pending.claimed.store(true, Ordering::Release);
    Ok(Some((pending, output, elapsed)))
}

#[cfg(test)]
mod tests;
