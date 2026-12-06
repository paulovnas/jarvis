use super::*;
use crate::agent::reactions::{self, Change, MessageKind, MessageTarget};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    emoji: String,
    target: Option<MessageTarget>,
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    finish: bool,
}

pub(super) fn target_schema() -> Value {
    json!({
        "type":"object","additionalProperties":false,
        "properties":{
            "turnId":{"type":"string","minLength":1,"maxLength":256},
            "kind":{"type":"string","enum":["user","correction","group","response"]},
            "messageId":{"type":"string","minLength":1,"maxLength":256}
        },
        "required":["turnId","kind","messageId"]
    })
}

pub(super) fn definition() -> Value {
    super::definition(
        REACT,
        "Attach an emoji to a real message in this chat. Prefer finish=true for standalone praise, thanks or an acknowledgment that needs no text or action. With no target, use the latest human message addressed to you, your assignment or the current user message. Use an exact reactionTarget from group history for other messages. Use finish=false to acknowledge while continuing work. After a successful finish, the reaction is the entire reply. remove=true removes only your own reaction.",
        json!({
            "emoji":{"type":"string","enum":reactions::EMOJIS},
            "target":target_schema(),
            "remove":{"type":"boolean"},
            "finish":{"type":"boolean"}
        }),
        &["emoji"],
    )
}

pub(in crate::agent) fn keep_only_reaction(turn: &mut Turn) {
    if turn.bot_speaker.is_none() || tasks::has_unfinished(&turn.tasks) {
        return;
    }
    let Some(index) = turn.steps.iter().rposition(|step| !step.tools.is_empty()) else {
        return;
    };
    let finished = turn.steps[index].tools.last().is_some_and(|tool| {
        tool.name == REACT
            && tool.status == "completed"
            && serde_json::from_str::<Value>(&tool.output)
                .is_ok_and(|result| result["enabled"] == true && result["finish"] == true)
    });
    if finished
        && !turn
            .auxiliary_messages
            .iter()
            .any(|message| message.after_step.is_none_or(|after| after > index))
    {
        for step in &mut turn.steps[index..] {
            step.text.clear();
        }
    }
}

fn default_target(turn: &Turn, assignment: Option<&str>, bot_id: &str) -> MessageTarget {
    let delegated = assignment.and_then(|id| {
        turn.bot_messages.iter().find(|message| {
            message.kind == GroupMessageKind::Assignment
                && message.assignment_id.as_deref() == Some(id)
        })
    });
    let addressed = turn.auxiliary_messages.iter().rev().find(|message| {
        message
            .bot_speaker
            .as_ref()
            .is_some_and(|speaker| speaker.id == bot_id)
            && delegated.is_none_or(|source| message.sent_at.unwrap_or(0) >= source.created_at)
    });
    let (kind, message) = if let Some(addressed) = addressed {
        (MessageKind::Correction, addressed.id.as_str())
    } else if let Some(delegated) = delegated {
        (MessageKind::Group, delegated.id.as_str())
    } else {
        (MessageKind::User, turn.id.as_str())
    };
    MessageTarget {
        turn_id: turn.id.clone(),
        kind,
        message_id: message.into(),
    }
}

pub(super) async fn call(
    context: &Context,
    runtime: TurnRuntime<'_>,
    execution: Option<&workflow::Execution>,
    tool: &ToolCall,
    signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    let Input {
        emoji,
        target,
        remove,
        finish,
    } = serde_json::from_value(tool.args.clone())
        .map_err(|_| unavailable("Informe um emoji e um alvo de reação válidos."))?;
    if remove && finish {
        return Err(unavailable(
            "A conclusão por reação exige adicionar um emoji.",
        ));
    }
    let emoji = reactions::validate_emoji(&emoji)?.to_owned();
    let execution = execution.ok_or_else(AgentError::internal)?;
    let root = execution.root();
    if root.id != context.conversation_id || *signal.borrow() {
        return Err(AgentError::cancelled());
    }
    let app = execution.native_app().ok_or_else(AgentError::internal)?;
    let (turn_id, target) = {
        let data = root.data.lock().map_err(|_| AgentError::internal())?;
        let active = data.active.as_ref().ok_or_else(AgentError::cancelled)?;
        let turn = &data
            .turns
            .last()
            .filter(|turn| turn.turn.id == active.id)
            .ok_or_else(AgentError::cancelled)?
            .turn;
        let target = target.unwrap_or_else(|| {
            default_target(turn, execution.bot_assignment_id(), &context.profile.id)
        });
        (active.id.clone(), target)
    };
    if finish && target.turn_id != turn_id {
        return Err(unavailable(
            "Conclua por reação em uma mensagem do turno atual.",
        ));
    }
    let change = Change {
        target,
        emoji: emoji.clone(),
        enabled: !remove,
    };
    let state = runtime.state.clone();
    let home = runtime.home.to_owned();
    let histories = app.state::<AgentState>().histories.clone();
    let session = Arc::clone(root);
    let actor = context.profile.id.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        reactions::set(&state, &home, &histories, &session, &actor, &change)
    })
    .await
    .map_err(|_| AgentError::internal())??;
    if changed {
        reactions::notify(app, &context.conversation_id);
        if !remove {
            let _ = app.emit_to(
                "companion",
                "companion:bot-reaction",
                json!({
                    "conversationId": context.conversation_id, "emoji": emoji,
                    "actor": {"id":context.profile.id,"name":context.profile.name},
                }),
            );
        }
    }
    if finish && context.worker {
        execution.finish_with_bot_reaction(&emoji, signal).await?;
    }
    Ok(json!({
        "reaction":emoji,
        "enabled":!remove,
        "finish":finish,
        "guidance":if finish { "End the turn without a public text reply." } else { "The reaction is attached to the message." },
    }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::{options, session, Fixture};

    #[test]
    fn a_reaction_targets_the_latest_human_message_for_that_bot() {
        let fixture = Fixture::new();
        let chat = session(&fixture);
        let opts = options(ApprovalMode::Yolo);
        chat.reserve("Pedido inicial.".into(), opts.clone())
            .unwrap();
        let speaker = |id: &str| Speaker {
            id: id.into(),
            name: id.into(),
        };
        chat.update(false, |data| {
            let turn = &mut data.turns[0].turn;
            let mut assignment = GroupMessage::new(
                "request".into(),
                speaker("admin"),
                speaker("worker"),
                "Confira.".into(),
                GroupMessageKind::Assignment,
            );
            assignment.assignment_id = Some("worker-job".into());
            assignment.created_at = 5;
            turn.bot_messages.push(assignment);
            for (time, id, bot) in [
                (4, "earlier", "worker"),
                (6, "thanks", "worker"),
                (7, "other", "admin"),
            ] {
                turn.auxiliary_messages.push(queue::QueuedMessage {
                    id: id.into(),
                    content: "Obrigada!".into(),
                    options: opts.clone(),
                    parts: vec![],
                    bot_speaker: Some(speaker(bot)),
                    auxiliary_for: Some(turn.id.clone()),
                    sent_at: Some(time),
                    after_step: None,
                });
            }
        })
        .unwrap();
        let data = chat.data.lock().unwrap();
        let turn = &data.turns[0].turn;
        let target = default_target(turn, Some("worker-job"), "worker");
        assert!(matches!(target.kind, MessageKind::Correction));
        assert_eq!(target.message_id, "thanks");
        let admin = default_target(turn, None, "admin");
        assert_eq!(admin.message_id, "other");
    }

    #[tokio::test]
    async fn completed_emoji_acknowledgment_hides_filler_and_preserves_newer_work() {
        for (finish, correction) in [(true, false), (false, false), (true, true)] {
            let fixture = Fixture::new();
            let chat = session(&fixture);
            let options = options(ApprovalMode::Yolo);
            chat.reserve("Ficou muito bom, parabéns!".into(), options.clone())
                .unwrap();
            let tool = ToolCall {
                id: "acknowledgment".into(),
                name: REACT.into(),
                args: json!({"emoji":"🎉","finish":finish}),
                status: "running".into(),
                output: String::new(),
                duration_ms: 0,
            };
            chat.update(false, |data| {
                let turn = &mut data.turns[0].turn;
                turn.bot_speaker = Some(Speaker {
                    id: "jarvito".into(),
                    name: "Jarvito".into(),
                });
                turn.steps = vec![
                    Step {
                        text: "Valeu!".into(),
                        tools: vec![tool.clone()],
                        ..Default::default()
                    },
                    Step {
                        text: "Que bom que gostou!".into(),
                        ..Default::default()
                    },
                ];
                if correction {
                    turn.auxiliary_messages.push(queue::QueuedMessage {
                        id: "new-request".into(),
                        content: "Agora altere o título.".into(),
                        options,
                        parts: vec![],
                        bot_speaker: None,
                        auxiliary_for: Some(turn.id.clone()),
                        sent_at: None,
                        after_step: Some(1),
                    });
                    turn.steps[1].text = "Atualizei o título.".into();
                }
            })
            .unwrap();
            let receipt = json!({"enabled":true,"finish":finish}).to_string();
            core_runtime::checkpoint_tool(&chat, &tool, &receipt, "completed", 0, None)
                .await
                .unwrap();
            crate::agent::finish(&chat, Ok(()));
            let snapshot = chat.snapshot().unwrap();
            let turn = &snapshot.turns[0];
            assert_eq!(turn.status, TurnStatus::Completed);
            assert_eq!(turn.steps[0].tools[0].status, "completed");
            if finish && !correction {
                assert!(turn.steps.iter().all(|step| step.text.is_empty()));
            } else {
                assert!(!turn.steps[1].text.is_empty());
            }
        }
    }
}
