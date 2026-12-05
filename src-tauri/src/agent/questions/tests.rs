use super::*;
use crate::agent::journal;
use crate::agent::{
    authorize, finish,
    tests::{session, Fixture},
    tools, ApprovalMode, Mode, Step, TurnOptions, TurnStatus,
};
use std::sync::Arc;

fn request() -> Value {
    json!({"questions":[
        {"id":"place","question":"Onde prefere ficar?","options":[{"label":"Praia","description":"Perto do mar","recommended":true},{"label":"Montanha"}]},
        {"id":"night","question":"O que prefere fazer à noite?","options":[{"label":"Ficar em casa e jogar","recommended":true},{"label":"Sair"}]}
    ]})
}
fn response() -> Response {
    serde_json::from_value(json!({"cancelled":false,"answers":[
        {"id":"place","value":"Praia","selectedLabel":"Praia"},
        {"id":"night","value":"Ficar em casa e jogar"}
    ]}))
    .unwrap()
}
fn prepare(fixture: &Fixture) -> (Arc<Session>, ToolCall, watch::Receiver<bool>) {
    prepare_request(fixture, request())
}
fn prepare_request(
    fixture: &Fixture,
    args: Value,
) -> (Arc<Session>, ToolCall, watch::Receiver<bool>) {
    let session = session(fixture);
    let signal = session
        .reserve(
            "Ajude a escolher".into(),
            TurnOptions {
                executor: crate::claude::Executor::Jarvis,
                account: "account".into(),
                model: "model".into(),
                reasoning: None,
                service_tier: None,
                mode: Mode::Build,
                workflow: None,
                custom_workflow_id: None,
                custom_agent_id: None,
                approval_mode: ApprovalMode::Manual,
                manual_validation: false,
                automatic_publication: None,
                model_selection: None,
            },
        )
        .unwrap();
    let tool = ToolCall {
        id: "ask-1".into(),
        name: "ask_user".into(),
        args,
        status: "running".into(),
        output: String::new(),
        duration_ms: 0,
    };
    session.update(true, |data| {
        let current = data.turns.last_mut().unwrap();
        current.turn.steps.push(Step { tools:vec![tool.clone()], ..Step::default() });
        current.wire.push(json!({"type":"function_call","call_id":tool.id,"name":tool.name,"arguments":tool.args.to_string()}));
    }).unwrap();
    (session, tool, signal)
}
async fn start(
    session: &Arc<Session>,
    tool: ToolCall,
    signal: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<Result<String, AgentError>> {
    start_with_timeout(session, tool, signal, 30).await
}
async fn start_with_timeout(
    session: &Arc<Session>,
    tool: ToolCall,
    signal: watch::Receiver<bool>,
    timeout_seconds: u16,
) -> tokio::task::JoinHandle<Result<String, AgentError>> {
    let running = session.clone();
    let task =
        tokio::spawn(async move { execute(&running, &tool, signal, timeout_seconds, None).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while session.snapshot().unwrap().pending_question.is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task
}

#[tokio::test]
async fn keeps_the_question_and_its_answers_in_the_same_public_message_after_restart() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    session
        .update(true, |data| {
            data.turns.last_mut().unwrap().turn.bot_speaker = Some(Speaker {
                id: "planner".into(),
                name: "Planejador".into(),
            });
        })
        .unwrap();
    let task = start(&session, tool, signal).await;
    let snapshot = session.snapshot().unwrap();
    let pending = snapshot.pending_question.unwrap();
    let message = &snapshot.turns[0].bot_messages[0];
    let id = message.id.clone();
    assert_eq!(message.kind, GroupMessageKind::Question);
    assert_eq!(message.sender.name, "Planejador");
    assert_eq!(
        message.question.as_ref().unwrap()["questions"][0]["question"],
        "Onde prefere ficar?"
    );
    assert!(message.question.as_ref().unwrap()["response"].is_null());
    answer(&session, &pending.turn_id, &pending.tool_id, response()).unwrap();
    task.await.unwrap().unwrap();
    finish(&session, Ok(()));
    session.writer.flush().unwrap();
    let recovered = super::super::history::HistoryState::default();
    let saved = recovered
        .worker_snapshot(&session.journal, &session.id)
        .unwrap();
    let questions = &saved.turns[0].bot_messages;
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].id, id);
    let receipt = questions[0].question.as_ref().unwrap();
    assert_eq!(receipt["closed"], true);
    assert_eq!(receipt["response"]["answers"][0]["selectedLabel"], "Praia");
    assert_eq!(
        receipt["response"]["answers"][1]["value"],
        "Ficar em casa e jogar"
    );
}

#[tokio::test]
async fn timeout_answers_with_recommendations_even_when_the_question_ui_is_not_open() {
    for explicit in [None, Some(false)] {
        let fixture = Fixture::new();
        let mut args = request();
        if let Some(explicit) = explicit {
            args["requireExplicitAnswer"] = json!(explicit);
        }
        let (session, tool, signal) = prepare_request(&fixture, args);
        let running = session.clone();
        let task = tokio::spawn(async move { execute(&running, &tool, signal, 0, None).await });
        let output = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(response["cancelled"], false);
        assert_eq!(response["answers"][0]["selectedLabel"], "Praia");
        assert_eq!(response["answers"][1]["value"], "Ficar em casa e jogar");
        assert!(session.snapshot().unwrap().pending_question.is_none());
    }
}

#[tokio::test]
async fn explicit_questions_preserve_recommendations_and_wait_for_a_submitted_answer() {
    let fixture = Fixture::new();
    let mut args = request();
    args["requireExplicitAnswer"] = json!(true);
    assert!(recommended_response(&parse_request(&args).unwrap()).is_none());
    let (session, tool, signal) = prepare_request(&fixture, args);
    let task = start_with_timeout(&session, tool, signal, 0).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    assert!(pending.deadline_at.is_none());
    assert!(pending.questions[0].options[0].recommended);
    assert!(pending.questions[1].options[0].recommended);
    assert!(serde_json::to_value(&pending)
        .unwrap()
        .get("deadlineAt")
        .is_none());
    // Even an already-scheduled automatic answer cannot claim an explicit request.
    assert!(answer_inner(
        &session,
        &pending.turn_id,
        &pending.tool_id,
        response(),
        true
    )
    .unwrap()
    .is_none());
    assert!(!task.is_finished());
    let mut manual = response();
    manual.answers[0].value = "Montanha".into();
    manual.answers[0].selected_label = Some("Montanha".into());
    answer(&session, &pending.turn_id, &pending.tool_id, manual).unwrap();
    let output = task.await.unwrap().unwrap();
    let parsed: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(parsed["cancelled"], false);
    assert_eq!(parsed["answers"][0]["value"], "Montanha");
    assert!(session.snapshot().unwrap().pending_question.is_none());
    let (reloaded, _) = journal::load_all(&session.journal).unwrap();
    assert_eq!(reloaded[0].wire.last().unwrap()["output"], output);
}

#[tokio::test]
async fn dismissing_explicit_questions_does_not_answer_or_cancel_the_agent_turn() {
    let fixture = Fixture::new();
    let mut args = request();
    args["requireExplicitAnswer"] = json!(true);
    let (session, tool, signal) = prepare_request(&fixture, args);
    let task = start_with_timeout(&session, tool, signal, 0).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    assert!(pending.deadline_at.is_none());
    answer(
        &session,
        &pending.turn_id,
        &pending.tool_id,
        Response {
            cancelled: true,
            answers: vec![],
        },
    )
    .unwrap();
    let output = task.await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!({"cancelled":true,"answers":[]})
    );
    let snapshot = session.snapshot().unwrap();
    assert!(snapshot.pending_question.is_none());
    assert!(snapshot.active_turn_id.is_some());
    assert!(!*session
        .data
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .cancel
        .borrow());
}

#[tokio::test]
async fn interaction_disables_timeout_for_the_current_question_and_preserves_manual_answer() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let running = session.clone();
    let task = tokio::spawn(async move { execute(&running, &tool, signal, 1, None).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while session.snapshot().unwrap().pending_question.is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    assert!(pause(&session, "wrong-turn", &pending.tool_id).is_err());
    assert!(pause(&session, &pending.turn_id, "wrong-tool").is_err());
    assert!(session
        .snapshot()
        .unwrap()
        .pending_question
        .unwrap()
        .deadline_at
        .is_some());
    for _ in 0..2 {
        let snapshot = pause(&session, &pending.turn_id, &pending.tool_id).unwrap();
        assert!(snapshot.pending_question.unwrap().deadline_at.is_none());
    }
    // A timeout already scheduled before interaction still cannot commit an answer.
    assert!(answer_inner(
        &session,
        &pending.turn_id,
        &pending.tool_id,
        response(),
        true
    )
    .unwrap()
    .is_none());
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    assert!(!task.is_finished());
    let mut manual = response();
    manual.answers[0].value = "Montanha".into();
    manual.answers[0].selected_label = Some("Montanha".into());
    answer(&session, &pending.turn_id, &pending.tool_id, manual).unwrap();
    // A timeout racing a completed manual answer does not terminate the turn.
    assert!(answer_inner(
        &session,
        &pending.turn_id,
        &pending.tool_id,
        response(),
        true
    )
    .unwrap()
    .is_none());
    let output = task.await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap()["answers"][0]["value"],
        "Montanha"
    );
    let (reloaded, _) = journal::load_all(&session.journal).unwrap();
    assert_eq!(reloaded[0].wire.last().unwrap()["output"], output);
    assert!(pause(&session, &pending.turn_id, &pending.tool_id).is_err());
}

#[tokio::test]
async fn answers_wake_tool_only_after_durable_history_and_survive_restart() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    assert!(!task.is_finished());
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    assert!(pending.deadline_at.is_some_and(|deadline| deadline > 0));
    let snapshot = answer(&session, &pending.turn_id, &pending.tool_id, response()).unwrap();
    assert!(snapshot.pending_question.is_none());
    assert!(snapshot.active_turn_id.is_some());
    let output = task.await.unwrap().unwrap();
    let parsed: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(parsed["answers"][0]["selectedLabel"], "Praia");
    assert_eq!(parsed["answers"][1]["value"], "Ficar em casa e jogar");
    let (reloaded, _) = journal::load_all(&session.journal).unwrap();
    assert_eq!(reloaded[0].turn.status, TurnStatus::Interrupted);
    assert_eq!(reloaded[0].turn.steps[0].tools[0].output, output);
    assert_eq!(reloaded[0].turn.steps[0].tools[0].status, "completed");
    assert_eq!(
        reloaded[0]
            .wire
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .count(),
        1
    );
    assert_eq!(reloaded[0].wire.last().unwrap()["output"], output);
    assert_eq!(
        answer(&session, &pending.turn_id, &pending.tool_id, response())
            .unwrap_err()
            .code,
        "stale_question"
    );
}

#[tokio::test]
async fn rejects_wrong_turn_tool_conversation_and_invalid_answers_without_consuming_request() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    assert!(answer(&session, "other-turn", &pending.tool_id, response()).is_err());
    assert!(answer(&session, &pending.turn_id, "other-tool", response()).is_err());
    let other = Fixture::new();
    let (other_session, _, _) = prepare(&other);
    assert!(answer(
        &other_session,
        &pending.turn_id,
        &pending.tool_id,
        response()
    )
    .is_err());
    let invalid_answers = [
        json!({"cancelled":false,"answers":[]}),
        json!({"cancelled":true,"answers":[{"id":"place","value":"Praia"}]}),
        json!({"cancelled":false,"answers":[{"id":"place","value":"Praia"},{"id":"place","value":"Praia"}]}),
        json!({"cancelled":false,"answers":[{"id":"unknown","value":"Praia"},{"id":"night","value":"Jogar"}]}),
        json!({"cancelled":false,"answers":[{"id":"place","value":"Praia","selectedLabel":"Cidade"},{"id":"night","value":"Jogar"}]}),
        json!({"cancelled":false,"answers":[{"id":"place","value":"Cidade","selectedLabel":"Praia"},{"id":"night","value":"Jogar"}]}),
        json!({"cancelled":false,"answers":[{"id":"place","value":"Praia"},{"id":"night","value":"  "}]}),
    ];
    for value in invalid_answers {
        assert!(answer(
            &session,
            &pending.turn_id,
            &pending.tool_id,
            serde_json::from_value(value).unwrap()
        )
        .is_err());
        assert!(session.snapshot().unwrap().pending_question.is_some());
        assert!(!task.is_finished());
    }
    answer(&session, &pending.turn_id, &pending.tool_id, response()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn dismiss_cancels_only_questions_and_keeps_the_agent_turn_active() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    answer(
        &session,
        &pending.turn_id,
        &pending.tool_id,
        Response {
            cancelled: true,
            answers: vec![],
        },
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&task.await.unwrap().unwrap()).unwrap(),
        json!({"cancelled":true,"answers":[]})
    );
    assert!(session.snapshot().unwrap().active_turn_id.is_some());
    assert!(!*session
        .data
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .cancel
        .borrow());
}

#[tokio::test]
async fn stop_and_restart_never_invent_an_answer_or_leave_a_live_request() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    let (reloaded, _) = journal::load_all(&session.journal).unwrap();
    assert_eq!(
        reloaded[0].turn.steps[0].tools[0].output,
        cancelled_output()
    );
    session
        .data
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .cancel
        .send(true)
        .unwrap();
    assert_eq!(
        answer(&session, &pending.turn_id, &pending.tool_id, response())
            .unwrap_err()
            .code,
        "stale_question"
    );
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(error.code, "cancelled");
    finish(&session, Err(error));
    assert!(session.snapshot().unwrap().pending_question.is_none());
    assert!(session.snapshot().unwrap().active_turn_id.is_none());
    assert_eq!(
        session.snapshot().unwrap().turns[0].steps[0].tools[0].output,
        cancelled_output()
    );
}

#[tokio::test]
async fn storage_failure_never_acknowledges_or_delivers_an_answer() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    std::fs::remove_file(&session.journal).unwrap();
    assert_eq!(
        answer(&session, &pending.turn_id, &pending.tool_id, response())
            .unwrap_err()
            .code,
        "session_storage"
    );
    assert!(task.await.unwrap().is_err());
    // The in-memory candidate may exist, but no success was acknowledged or
    // delivered to the waiting tool, and further work cannot use it as durable.
    assert!(session.data.lock().unwrap().storage_failed);
}

#[tokio::test]
async fn answering_during_slow_disk_keeps_snapshot_and_cancellation_available() {
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    let task = start(&session, tool, signal).await;
    let pending = session.snapshot().unwrap().pending_question.unwrap();
    let release = session.writer.pause();
    let answering = session.clone();
    let turn_id = pending.turn_id.clone();
    let tool_id = pending.tool_id.clone();
    let reply = std::thread::spawn(move || answer(&answering, &turn_id, &tool_id, response()));
    let started = Instant::now();
    loop {
        if session
            .data
            .try_lock()
            .is_ok_and(|data| data.active.as_ref().unwrap().pending_question().is_none())
        {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(2));
        tokio::task::yield_now().await;
    }
    assert!(session.snapshot().unwrap().pending_question.is_none());
    assert!(answer(&session, &pending.turn_id, &pending.tool_id, response()).is_err());
    session
        .data
        .lock()
        .unwrap()
        .active
        .as_mut()
        .unwrap()
        .cancel();
    tokio::task::yield_now().await;
    assert!(
        !task.is_finished(),
        "cancel must drain the already accepted answer"
    );
    release.send(()).unwrap();
    reply.join().unwrap().unwrap();
    assert_eq!(task.await.unwrap().unwrap_err().code, "cancelled");
    let stored = journal::read_only(&session.journal).unwrap().0;
    assert_eq!(
        stored[0]
            .wire
            .iter()
            .filter(|item| item["type"] == "function_call_output")
            .count(),
        1
    );
}

#[tokio::test]
async fn available_in_plan_build_manual_yolo_without_an_approval_prompt() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    for mode in [Mode::Plan, Mode::Build] {
        assert!(tools::definitions(mode)
            .iter()
            .any(|definition| definition["name"] == "ask_user"));
        for approval_mode in [ApprovalMode::Manual, ApprovalMode::Yolo] {
            let options = TurnOptions {
                executor: crate::claude::Executor::Jarvis,
                account: "account".into(),
                model: "model".into(),
                reasoning: None,
                service_tier: None,
                mode,
                workflow: None,
                custom_workflow_id: None,
                custom_agent_id: None,
                approval_mode,
                manual_validation: false,
                automatic_publication: None,
                model_selection: None,
            };
            assert!(authorize(&session, &tool, &options, false, signal.clone())
                .await
                .unwrap());
            assert!(session.snapshot().unwrap().pending_approval.is_none());
        }
    }
}

#[tokio::test]
async fn unanswered_bot_clarification_in_global_yolo_uses_the_question_channel() {
    let fixture = Fixture::new();
    let (session, tool, signal) = prepare(&fixture);
    session
        .update(true, |data| {
            let turn = &mut data.turns.last_mut().unwrap().turn;
            turn.options.approval_mode = ApprovalMode::Unattended;
            turn.bot_speaker = Some(crate::agent::bot_runtime::Speaker {
                id: "jarvito".into(),
                name: "Jarvito".into(),
            });
        })
        .unwrap();
    let options = session.snapshot().unwrap().turns[0].options.clone();
    let mut definitions = tools::definitions(Mode::Build);
    options.filter_interactive_tools(&mut definitions, true);
    assert!(definitions.iter().any(|tool| tool["name"] == "ask_user"));
    options.filter_interactive_tools(&mut definitions, false);
    assert!(!definitions.iter().any(|tool| tool["name"] == "ask_user"));
    assert!(authorize(&session, &tool, &options, false, signal.clone())
        .await
        .unwrap());
    let task = start(&session, tool.clone(), signal).await;
    let snapshot = session.snapshot().unwrap();
    assert!(snapshot.pending_approval.is_none());
    let pending = snapshot.pending_question.unwrap();
    let accepted = answer(&session, &pending.turn_id, &tool.id, response()).unwrap();
    assert!(accepted.pending_question.is_none());
    assert!(accepted.pending_approval.is_none());
    let result: Value = serde_json::from_str(&task.await.unwrap().unwrap()).unwrap();
    assert_eq!(result["answers"][0]["value"], "Praia");
}

#[test]
fn validates_bounded_question_schema_before_opening_ui() {
    assert!(parse_request(&request()).is_ok());
    for args in [
        json!({"questions":[]}),
        json!({"questions":[{"id":"x","question":" "}]}),
        json!({"questions":[{"id":"x","question":"One?"},{"id":"x","question":"Two?"}]}),
        json!({"questions":[{"id":"x","question":"Pick?","options":[{"label":"A"},{"label":" A "}]}]}),
        json!({"questions":[{"id":"x","question":"Pick?","options": [{"label":"A","description":"x".repeat(501)}]}]}),
        json!({"questions":[{"id":"x","question":"Pick?","options":[{"label":"A","recommended":true},{"label":"B","recommended":true}]}]}),
        json!({"questions":[{"id":"x","question":"Pick?","options":"bad"}]}),
        json!({"questions":[{"id":"x","question":"Pick?"}],"requireExplicitAnswer":"true"}),
        json!({"questions":[{"id":"x","question":"Pick?"}],"requireExplicitAnswer":null}),
    ] {
        assert!(parse_request(&args).is_err());
    }
}
