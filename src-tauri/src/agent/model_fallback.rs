//! Switch inference once, after provider retries, without creating a new task.
use super::*;
use workflow::settings::ModelChoice;

pub(super) fn used(turn: &StoredTurn) -> bool {
    turn.wire
        .iter()
        .rev()
        .take_while(|item| {
            turn.turn.bot_speaker.is_none() || !item["_jarvis_retry_model"].is_object()
        })
        .any(|item| item["_jarvis_model_fallback"].is_object())
}

pub(super) fn boundary(item: &Value) -> bool {
    item["_jarvis_model_fallback"].is_object() || item["_jarvis_retry_model"].is_object()
}

fn eligible(turn: &StoredTurn, choice: &ModelChoice, error: &AgentError, cancelled: bool) -> bool {
    !cancelled
        && allows_switch(error, turn.turn.bot_speaker.is_some())
        && different_choice(turn, choice)
}

fn allows_switch(error: &AgentError, bot: bool) -> bool {
    matches!(
        error.code.as_str(),
        "provider_retry_exhausted" | "provider_quota"
    ) || (bot && bot_target_unavailable(error))
}

pub(super) fn bot_target_unavailable(error: &AgentError) -> bool {
    matches!(
        error.code.as_str(),
        "unsupported_executor"
            | "provider_auth"
            | "provider_limit"
            | "provider_unavailable"
            | "account_missing"
            | "account_disabled"
            | "catalog_unavailable"
            | "invalid_model"
            | "credential_missing"
            | "account_mismatch"
            | "claude_provider"
            | "muse_provider"
    )
}

fn different_choice(turn: &StoredTurn, choice: &ModelChoice) -> bool {
    !used(turn)
        && (turn.turn.options.executor != choice.executor
            || turn.turn.options.account != choice.account
            || turn.turn.options.model != choice.model)
}

pub(super) fn available(
    session: &Session,
    execution: Option<&workflow::Execution>,
) -> Result<bool, AgentError> {
    let Some(execution) = execution else {
        return Ok(false);
    };
    let Some(choice) = execution.secondary_model()? else {
        return Ok(false);
    };
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    Ok(data
        .turns
        .last()
        .is_some_and(|turn| different_choice(turn, &choice)))
}

pub(super) async fn recover(
    session: &Arc<Session>,
    signal: &watch::Receiver<bool>,
    execution: Option<&workflow::Execution>,
    error: &AgentError,
) -> Result<bool, AgentError> {
    if !allows_switch(error, true) || *signal.borrow() {
        return Ok(false);
    }
    let Some(execution) = execution else {
        return Ok(false);
    };
    let Some(choice) = execution.secondary_model()? else {
        return Ok(false);
    };
    {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let current = data.turns.last().ok_or_else(AgentError::internal)?;
        if !eligible(current, &choice, error, *signal.borrow()) {
            return Ok(false);
        }
    }
    // Authentication and context capacity are loaded by the existing turn runner.
    // Never retry a mutation here: only confirmed journal receipts are replayed.
    choice.validate_shape()?;
    session.drain_interactions(true).await;
    if !session
        .data
        .lock()
        .map_err(|_| AgentError::internal())?
        .active
        .as_mut()
        .is_some_and(turn_state::ActiveTurn::resume_inference)
    {
        return Ok(false);
    }
    let quota = error.code == "provider_quota";
    session
        .update_async(|data| switch(data, &choice, quota))
        .await?;
    execution.set_effective_model(&choice)?;
    Ok(true)
}

fn switch(data: &mut SessionData, choice: &ModelChoice, quota: bool) {
    let current = data.turns.last_mut().expect("active turn");
    let previous = &current.turn.options;
    let reason = if quota {
        "atingiu o limite de uso informado pelo provedor"
    } else {
        "ficou indisponível"
    };
    let backup_label = if current.turn.bot_speaker.is_some() {
        "modelo reserva"
    } else {
        "modelo secundário"
    };
    let notice = format!(
        "O modelo {} {reason}. Continuando com o {backup_label} {} e preservando o progresso desta tarefa.",
        previous.model, choice.model,
    );
    let source = ModelChoice {
        executor: previous.executor,
        account: previous.account.clone(),
        model: previous.model.clone(),
        reasoning: previous.reasoning.clone(),
        service_tier: previous.service_tier,
        fallback: None,
    };
    current.wire.push(json!({
        "role":"user", "_jarvis_runtime":true,
        "_jarvis_model_fallback": {
            "from": source,
            "to": choice,
        },
        "content":"The primary model or provider was unavailable. Continue the same task using the confirmed conversation and tool receipts. Do not repeat completed actions. Verify uncertain effects before retrying them.",
    }));
    choice.apply(&mut current.turn.options);
    current.turn.context_window = None;
    current.turn.steps.push(Step {
        text: notice,
        context_id: Some("model-fallback".into()),
        ..Step::default()
    });
    if let Some(context) = &mut data.extras.context {
        context.measured = None;
    }
}

/// Provider-private signatures belong to the original model/account. Preserve
/// public messages and call/result identities while projecting a portable copy.
pub(super) fn portable(items: &mut Vec<Value>) {
    items.retain_mut(|item| {
        if item["type"] == "reasoning" {
            return false;
        }
        if item.as_object().is_some_and(|object| {
            object
                .keys()
                .any(|key| key.starts_with("_jarvis_") && key.ends_with("_session"))
        }) && item.get("role").is_none()
            && item.get("type").is_none()
        {
            return false;
        }
        if let Some(object) = item.as_object_mut() {
            object.retain(|key, _| {
                key != "id"
                    && key != "encrypted_content"
                    && key != "_custom"
                    && !key.starts_with("_antigravity")
            });
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::{options, session, Fixture};

    fn secondary() -> ModelChoice {
        ModelChoice {
            executor: crate::claude::Executor::Jarvis,
            account: "backup-account".into(),
            model: "backup-model".into(),
            reasoning: None,
            service_tier: None,
            fallback: None,
        }
    }

    #[tokio::test]
    async fn model_fallback_preserves_task_and_receipts_and_survives_reload_without_private_state()
    {
        let fixture = Fixture::new();
        let session = session(&fixture);
        let mut primary_options = options(ApprovalMode::Yolo);
        primary_options.service_tier = Some(workflow::settings::ServiceTier::Priority);
        let _signal = session
            .reserve("Implementar a tarefa".into(), primary_options)
            .unwrap();
        let receipt =
            json!({"type":"function_call_output", "call_id":"write-1", "output":"Arquivo salvo"});
        session.update(true, |data| {
            let current = data.turns.last_mut().unwrap();
            current.wire.extend([
                json!({"_jarvis_claude_session":"previous-cli-session", "_jarvis_runtime":true}),
                json!({"type":"reasoning","id":"rs-1","encrypted_content":"secret", "_custom":{"blocks":[]}}),
                json!({"type":"function_call","id":"fc-1", "call_id":"write-1", "name":"write", "arguments":"{\"path\":\"src/a.ts\"}", "_antigravity_part":{"thoughtSignature":"signed"}}),
                receipt.clone(),
                json!({"role":"user", "content":"Preserve os dados existentes"}),
            ]);
            current.turn.context_window = Some(200_000);
        }).unwrap();
        let before = session.data.lock().unwrap().turns[0].clone();
        let exhausted = AgentError::new("provider_retry_exhausted", "Retries exhausted");
        for code in [
            "cancelled",
            "storage",
            "context_overflow",
            "provider_refusal",
            "provider_blocked",
            "provider_auth",
            "provider_output_limit",
            "permission_denied",
            "provider_transport",
        ] {
            assert!(
                !eligible(
                    &before,
                    &secondary(),
                    &AgentError::new(code, "error"),
                    false
                ),
                "{code}"
            );
        }
        assert!(eligible(
            &before,
            &secondary(),
            &AgentError::new("provider_quota", "Confirmed usage limit"),
            false,
        ));
        assert!(!eligible(&before, &secondary(), &exhausted, true));
        assert!(eligible(&before, &secondary(), &exhausted, false));
        session
            .update_async(|data| switch(data, &secondary(), false))
            .await
            .unwrap();
        let (persisted, _) = journal::read_only(&session.journal).unwrap();
        assert_eq!(persisted.len(), 1);
        let switched = &persisted[0];
        assert_eq!(switched.turn.id, before.turn.id);
        assert_eq!(switched.turn.options.model, "backup-model");
        assert_eq!(switched.turn.options.service_tier, None);
        let marker = switched
            .wire
            .iter()
            .find_map(|item| item.get("_jarvis_model_fallback"))
            .unwrap();
        let original: ModelChoice = serde_json::from_value(marker["from"].clone()).unwrap();
        assert_eq!(
            original.service_tier,
            Some(workflow::settings::ServiceTier::Priority)
        );
        assert_eq!(original.model, before.turn.options.model);
        assert!(marker["to"].get("serviceTier").is_none());
        assert_eq!(
            switched.turn.options.approval_mode,
            before.turn.options.approval_mode
        );
        assert_eq!(switched.turn.context_window, None);
        assert_eq!(&switched.wire[..before.wire.len()], before.wire.as_slice());
        assert!(!eligible(switched, &secondary(), &exhausted, false));
        let mut other = secondary();
        other.model = "third-model".into();
        assert!(!eligible(switched, &other, &exhausted, false));
        let replay = session.input().unwrap();
        assert_eq!(replay.iter().filter(|item| **item == receipt).count(), 1);
        assert!(replay
            .iter()
            .any(|item| item["content"] == "Preserve os dados existentes"));
        let call = replay
            .iter()
            .find(|item| item["type"] == "function_call")
            .unwrap();
        assert_eq!(call["call_id"], "write-1");
        assert!(call.get("id").is_none());
        let text = serde_json::to_string(&replay).unwrap();
        for private in [
            "previous-cli-session",
            "encrypted_content",
            "_custom",
            "_antigravity_part",
            "secret",
            "signed",
        ] {
            assert!(!text.contains(private), "{private}");
        }
        // Signatures produced by the new provider remain usable on its next step.
        session
            .update(false, |data| {
                data.turns[0]
                    .wire
                    .push(json!({"type":"reasoning", "encrypted_content":"secondary-signature"}))
            })
            .unwrap();
        assert!(session
            .input()
            .unwrap()
            .iter()
            .any(|item| item["encrypted_content"] == "secondary-signature"));
    }

    #[test]
    fn fallback_uses_its_own_explicit_speed() {
        let fixture = Fixture::new();
        let session = session(&fixture);
        session
            .reserve("Continuar a tarefa".into(), options(ApprovalMode::Yolo))
            .unwrap();
        let mut fallback = secondary();
        fallback.service_tier = Some(workflow::settings::ServiceTier::Priority);
        session
            .update(true, |data| switch(data, &fallback, false))
            .unwrap();
        let (persisted, _) = journal::read_only(&session.journal).unwrap();
        assert_eq!(
            persisted[0].turn.options.service_tier,
            fallback.service_tier
        );
        let marker = persisted[0]
            .wire
            .iter()
            .find_map(|item| item.get("_jarvis_model_fallback"))
            .unwrap();
        assert!(marker["from"].get("serviceTier").is_none());
        assert_eq!(marker["to"]["serviceTier"], "priority");
    }

    #[test]
    fn unavailable_bot_account_uses_the_reserve_for_only_one_execution() {
        let fixture = Fixture::new();
        let session = session(&fixture);
        let reserve = secondary();
        let primary = ModelChoice {
            account: "primary-account".into(),
            model: "primary-model".into(),
            fallback: Some(Box::new(reserve.clone())),
            ..secondary()
        };
        let mut bot_options = options(ApprovalMode::Yolo);
        bot_model::apply(&primary, &mut bot_options);
        let speaker = bot_runtime::Speaker {
            id: "bot".into(),
            name: "Bot".into(),
        };
        let unavailable = AgentError::new("account_missing", "Disconnected account");
        session
            .reserve("First".into(), bot_options.clone())
            .unwrap();
        session
            .update(true, |data| {
                let turn = data.turns.last_mut().unwrap();
                assert!(!eligible(turn, &reserve, &unavailable, false));
                turn.turn.bot_speaker = Some(speaker.clone());
                assert!(eligible(turn, &reserve, &unavailable, false));
                assert!(eligible(
                    turn,
                    &reserve,
                    &AgentError::new("provider_auth", "Invalid credentials"),
                    false
                ));
                assert!(!eligible(
                    turn,
                    &reserve,
                    &AgentError::new("provider_refusal", "Refused"),
                    false
                ));
                switch(data, &reserve, false);
                let turn = data.turns.last().unwrap();
                assert_eq!(turn.turn.options.model, reserve.model);
                assert!(bot_model::on_confirmed_secondary(turn, &primary));
                assert!(!eligible(turn, &reserve, &unavailable, false));
            })
            .unwrap();
        finish(&session, Ok(()));
        session
            .submit_bot_message("Next".into(), bot_options, vec![], speaker, false)
            .unwrap();
        let data = session.data.lock().unwrap();
        let next = data.turns.last().unwrap();
        assert_eq!(next.turn.options.model, primary.model);
        assert_eq!(next.turn.options.model_selection.as_ref(), Some(&primary));
        assert!(!used(next));
    }
}
