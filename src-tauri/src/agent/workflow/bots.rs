use super::*;
use crate::bots::{BotProfile, ConversationRoute};
use bot_runtime::{GroupMessage, GroupMessageKind};

const MAX_DELEGATIONS: usize = 12;
const MAX_BOT_MESSAGES: u8 = 32;

fn worker_options(
    mut options: TurnOptions,
    choice: &settings::ModelChoice,
    read_only: bool,
) -> TurnOptions {
    options.workflow = Some(Flow::Standard);
    options.custom_agent_id = None;
    options.custom_workflow_id = None;
    options.manual_validation = false;
    options.automatic_publication = None;
    if read_only {
        options.mode = Mode::Plan;
    }
    bot_model::apply(choice, &mut options);
    options
}

impl Execution {
    pub(in crate::agent) fn bot_assignment_id(&self) -> Option<&str> {
        (self.id != "main").then_some(self.id.as_str())
    }

    pub(in crate::agent) async fn finish_with_bot_reaction(
        &self,
        emoji: &str,
        signal: watch::Receiver<bool>,
    ) -> Result<String, AgentError> {
        if self.hub.job(&self.id)?.bot.is_none() {
            return Err(invalid("Apenas bots do grupo podem concluir por reação."));
        }
        let summary = format!("Reagiu com {emoji}");
        dispatch::complete_with_visibility(
            self,
            Handoff {
                verdict: Verdict::Completed,
                outcomes: vec![summary.clone()],
                summary,
                evidence: vec![],
                validation: vec![],
                limitations: vec![],
                task_ids: vec![],
            },
            signal,
            false,
        )
        .await
    }

    pub(in crate::agent) fn bot_app(&self) -> Option<&tauri::AppHandle> {
        self.hub.env.browser_app.as_ref()
    }

    pub(in crate::agent) fn refresh_worker_model(
        &self,
        choice: &settings::ModelChoice,
    ) -> Result<(), AgentError> {
        self.hub.mutate(|state| {
            let job = state
                .jobs
                .get_mut(&self.id)
                .ok_or_else(AgentError::internal)?;
            bot_model::apply(choice, &mut job.options);
            Ok(())
        })
    }

    pub(in crate::agent) async fn message_bot(
        &self,
        call_id: &str,
        target: &str,
        text: &str,
        signal: watch::Receiver<bool>,
    ) -> Result<String, AgentError> {
        let text = text.trim();
        if text.is_empty() || text.len() > bot_runtime::MAX_MESSAGE_BYTES {
            return Err(invalid(
                "Envie uma mensagem ao grupo entre 1 e 4.000 bytes.",
            ));
        }
        let hub = self.hub.clone();
        let caller = self.id.clone();
        let message_id = format!("post:{caller}:{call_id}");
        let target = target.to_owned();
        let text = text.to_owned();
        tauri::async_runtime::spawn_blocking(move || {
            let (run_id, public) = {
                let root = hub.root.data.lock().map_err(|_| AgentError::internal())?;
                let active = root.active.as_ref().ok_or_else(AgentError::cancelled)?;
                let current = root
                    .turns
                    .last()
                    .filter(|turn| turn.turn.id == active.id)
                    .ok_or_else(AgentError::cancelled)?;
                let speaker = current
                    .turn
                    .bot_speaker
                    .as_ref()
                    .ok_or_else(AgentError::cancelled)?;
                (active.id.clone(), speaker.clone())
            };
            let snapshot = hub.env.state.with_connection(&hub.env.home, |db| {
                let Some(ConversationRoute::Group { members, .. }) =
                    crate::bots::conversation_route(db, &hub.root.id)?
                else {
                    return Err(invalid(
                        "Mensagens entre bots exigem uma conversa de grupo.",
                    ));
                };
                hub.mutate(|state| {
                    if *signal.borrow() || *hub.root_signal.borrow() || state.run_id != run_id {
                        return Err(AgentError::cancelled());
                    }
                    let (sender, recipient) =
                        message_address(state, &members, &public, &caller, &target)?;
                    let mut message = GroupMessage::new(
                        message_id.clone(),
                        sender,
                        recipient,
                        text.clone(),
                        GroupMessageKind::Message,
                    );
                    if caller != "main" {
                        message.assignment_id = Some(caller.clone());
                    }
                    if state.posted_bot_messages.contains(&message_id) {
                        return Ok(None);
                    }
                    enqueue_message(state, &members, &public, &caller, &target, &text)?;
                    let snapshot = hub.root.record_group_message(&run_id, message)?;
                    state.posted_bot_messages.push(message_id.clone());
                    Ok(snapshot)
                })
            })?;
            if let Some(snapshot) = snapshot {
                (hub.root.emit)(snapshot);
            }
            Ok(json!({"posted":true,"messageId":message_id,"botId":target}).to_string())
        })
        .await
        .map_err(|_| AgentError::internal())?
    }

    pub(in crate::agent) async fn delegate_bot(
        &self,
        speaker: &str,
        target: &str,
        task: &str,
        read_only: bool,
    ) -> Result<String, AgentError> {
        if self.id != "main" || speaker == target || task.trim().is_empty() || task.len() > 8000 {
            return Err(invalid("Escolha outro bot do grupo e informe a tarefa."));
        }
        let hub = self.hub.clone();
        let speaker = speaker.to_owned();
        let target = target.to_owned();
        let task = task.trim().to_owned();
        tauri::async_runtime::spawn_blocking(move || {
            let root_options = {
                let data = hub.root.data.lock().map_err(|_| AgentError::internal())?;
                let turn = &data.turns.last().ok_or_else(AgentError::internal)?.turn;
                if turn.bot_speaker.as_ref().is_none_or(|bot| bot.id != speaker) {
                    return Err(invalid("A execução pública deste bot já terminou."));
                }
                turn.options.clone()
            };
            let route = hub.env.state.with_connection(&hub.env.home, |db| {
                crate::bots::conversation_route(db, &hub.root.id)
            })?;
            let Some(ConversationRoute::Group { members, .. }) = route else {
                return Err(invalid("A delegação exige uma conversa de grupo."));
            };
            let parent = bot_runtime::member(&members, &speaker)?;
            let bot = bot_runtime::member(&members, &target)?;
            let choice = bot_model::resolve(bot, hub.env.browser_app.as_ref())?;
            bot_model::validate_for_turn(&hub.env.state, &hub.env.oauth, &hub.env.home, &choice)?;
            let options = worker_options(root_options, &choice, read_only);
            let (job, start, snapshot) = hub.mutate(|state| {
                if *hub.root_signal.borrow() || !state.root_status.active() {
                    return Err(AgentError::cancelled());
                }
                let jobs: Vec<_> = state.jobs.values()
                    .filter(|job| job.run_id == state.run_id && job.bot.is_some())
                    .collect();
                let for_target = |job: &&Job| job.bot.as_ref().is_some_and(|bot| bot.id == target);
                if let Some(active) = jobs.iter().copied().filter(for_target).find(|job| job.status.active()) {
                    return if active.prompt == task {
                        Ok((active.clone(), false, None))
                    } else {
                        Err(invalid("Este bot já tem uma tarefa ativa. Use bot_message para enviar uma orientação a ele."))
                    };
                }
                if let Some(previous) = jobs.iter().copied().filter(for_target).find(|job| job.prompt == task) {
                    return Ok((previous.clone(), false, None));
                }
                if jobs.len() >= MAX_DELEGATIONS || state.jobs.len() >= MAX_JOBS {
                    return Err(invalid("Este turno alcançou o limite de delegações."));
                }
                let now = now();
                let recorded = hub.root.group_message(&state.run_id, |message| {
                    message.kind == GroupMessageKind::Assignment && message.sender.id == speaker
                        && message.recipient.id == target && message.content == task
                })?;
                let job = Job {
                    bot: Some(bot.into()),
                    bot_parent_scope: parent.tool_scope.clone(),
                    custom_agent: None,
                    custom_step_id: None,
                    phase: Phase::Implementation,
                    id: match recorded {
                        Some(message) => message.id,
                        None => library::new_id()?,
                    },
                    parent_id: "main".into(),
                    run_id: state.run_id.clone(),
                    role: Role::Builder,
                    title: bot.name.clone(),
                    prompt: task,
                    acceptance: vec![],
                    scope: vec![".".into()],
                    bead_id: None,
                    bead_fingerprint: None,
                    dependencies: vec![],
                    status: Status::Queued,
                    created_at: now,
                    updated_at: now,
                    duration_ms: 0,
                    generation: None,
                    attempts: 1,
                    recovery_attempts: 0,
                    recovery_attempt_pending: false,
                    handoff: None,
                    error: None,
                    recovery: None,
                    options,
                };
                let mut message = GroupMessage::new(
                    job.id.clone(), parent.into(), bot.into(), job.prompt.clone(), GroupMessageKind::Assignment,
                );
                message.assignment_id = Some(job.id.clone());
                let snapshot = hub.root.record_group_message(&job.run_id, message)?;
                state.jobs.insert(job.id.clone(), job.clone());
                Ok((job, true, snapshot))
            })?;
            let result = json!({"assignmentId":job.id,"messageId":job.id,"bot":job.bot,"status":job.status,"scheduled":start,"error":job.error});
            if let Some(snapshot) = snapshot {
                (hub.root.emit)(snapshot);
            }
            if start {
                dispatch::launch(hub, job, None)?;
            }
            Ok(result.to_string())
        })
        .await
        .map_err(|_| AgentError::internal())?
    }

    pub(in crate::agent) async fn wait_for_bots(
        &self,
        signal: watch::Receiver<bool>,
    ) -> Result<String, AgentError> {
        if self.id != "main" {
            return Err(invalid(
                "Apenas o bot responsável pode aguardar delegações.",
            ));
        }
        let messages = self.wait_for_children(signal).await?;
        let state = self
            .hub
            .manifest
            .lock()
            .map_err(|_| AgentError::internal())?;
        let mut pending: Vec<_> = state
            .jobs
            .values()
            .filter(|job| {
                job.parent_id == self.id
                    && job.run_id == state.run_id
                    && job.status.active()
                    && job.handoff.is_none()
            })
            .filter_map(|job| job.bot.as_ref())
            .collect();
        pending.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(json!({"internalHandoffs":messages,"pendingBots":pending}).to_string())
    }
}

#[test]
fn delegated_job_uses_its_bot_model_and_reasoning_instead_of_the_parent() {
    let mut parent = super::super::tests::options(ApprovalMode::Yolo);
    let parent_choice = settings::ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: "parent-account".into(),
        model: "parent-model".into(),
        reasoning: Some("low".into()),
        service_tier: Some(settings::ServiceTier::Priority),
        fallback: None,
    };
    bot_model::apply(&parent_choice, &mut parent);
    let secondary = settings::ModelChoice {
        account: "worker-secondary-account".into(),
        model: "worker-secondary-model".into(),
        reasoning: Some("medium".into()),
        service_tier: None,
        ..parent_choice.clone()
    };
    let worker = settings::ModelChoice {
        account: "worker-account".into(),
        model: "worker-model".into(),
        reasoning: Some("high".into()),
        service_tier: None,
        fallback: Some(Box::new(secondary)),
        ..parent_choice.clone()
    };
    let job = worker_options(parent.clone(), &worker, false);
    assert_eq!(settings::chat::effective_choice(&job, None), worker);
    assert_eq!(job.model_selection.as_ref(), Some(&worker));
    assert_eq!(job.workflow, Some(Flow::Standard));
    let conversation = worker_options(parent, &worker, true);
    assert_eq!(conversation.mode, Mode::Plan);
    assert_eq!(conversation.model_selection.as_ref(), Some(&worker));
}

fn message_address(
    state: &Manifest,
    members: &[BotProfile],
    public: &bot_runtime::Speaker,
    caller: &str,
    target: &str,
) -> Result<(bot_runtime::Speaker, bot_runtime::Speaker), AgentError> {
    let active_bot =
        |job: &Job| job.run_id == state.run_id && job.status.active() && job.handoff.is_none();
    if !state.root_status.active() {
        return Err(AgentError::cancelled());
    }
    let sender = if caller == "main" {
        public
    } else {
        state
            .jobs
            .get(caller)
            .filter(|job| active_bot(job))
            .and_then(|job| job.bot.as_ref())
            .ok_or_else(AgentError::cancelled)?
    };
    if sender.id == target {
        return Err(invalid("Escolha outro bot do grupo."));
    }
    bot_runtime::member(members, &sender.id)?;
    let recipient = bot_runtime::member(members, target)?;
    Ok((sender.clone(), recipient.into()))
}

pub(super) fn enqueue_message(
    state: &mut Manifest,
    members: &[BotProfile],
    public: &bot_runtime::Speaker,
    caller: &str,
    target: &str,
    text: &str,
) -> Result<(), AgentError> {
    let (sender, _) = message_address(state, members, public, caller, target)?;
    let recipient = if public.id == target {
        "main"
    } else {
        state
            .jobs
            .values()
            .find(|job| {
                job.run_id == state.run_id
                    && job.status.active()
                    && job.handoff.is_none()
                    && job.bot.as_ref().is_some_and(|bot| bot.id == target)
            })
            .map(|job| job.id.as_str())
            .ok_or_else(|| invalid("O bot escolhido não tem uma tarefa ativa neste turno."))?
    };
    if state.bot_message_count >= MAX_BOT_MESSAGES || state.messages.len() >= 128 {
        return Err(invalid(
            "Este turno alcançou o limite de mensagens entre bots.",
        ));
    }
    state.messages.push(Message {
        from: caller.to_owned(),
        to: recipient.to_owned(),
        text: json!({"kind":"bot_message","sender":sender,"message":text}).to_string(),
    });
    state.bot_message_count += 1;
    Ok(())
}

pub(super) fn reopen(manifest: &mut Manifest, run_id: &str) {
    if manifest.run_id != run_id {
        manifest.messages.clear();
        manifest.bot_message_count = 0;
        manifest.posted_bot_messages.clear();
        return;
    }
    manifest.messages.retain(|message| {
        message.to == "main"
            && manifest
                .jobs
                .get(&message.from)
                .is_some_and(|job| job.bot.is_some())
    });
    for job in manifest.jobs.values_mut().filter(|job| {
        job.bot.is_some()
            && job.run_id == run_id
            && (job.status.active()
                || (job.status == Status::Interrupted
                    && job.error.as_deref() == Some(storage::INTERRUPTED_ON_LOAD)))
    }) {
        job.status = match job.handoff.as_ref().map(|outcome| &outcome.verdict) {
            Some(Verdict::Completed | Verdict::Approved) => Status::Completed,
            Some(Verdict::Rework | Verdict::Blocked) => Status::Blocked,
            None => Status::Interrupted,
        };
        job.error = (job.status == Status::Interrupted).then(|| {
            "A execução foi interrompida. Confira os efeitos no projeto antes de repetir qualquer operação.".into()
        });
        job.updated_at = now();
        manifest.messages.push(Message {
            from: job.id.clone(),
            to: job.parent_id.clone(),
            text:
                json!({"bot":job.bot,"status":job.status,"handoff":job.handoff,"error":job.error})
                    .to_string(),
        });
    }
}

pub(super) fn record_reply(
    hub: &Hub,
    job: &Job,
    handoff: &Handoff,
) -> Result<Option<ChatSnapshot>, AgentError> {
    let Some(assignment) = hub.root.group_message(&job.run_id, |message| {
        message.kind == GroupMessageKind::Assignment
            && message.assignment_id.as_deref() == Some(&job.id)
    })?
    else {
        return Ok(None);
    };
    let mut reply = GroupMessage::new(
        format!("reply:{}", job.id),
        assignment.recipient,
        assignment.sender,
        handoff.summary.trim().to_owned(),
        GroupMessageKind::Reply,
    );
    reply.assignment_id = Some(job.id.clone());
    reply.reply_to = Some(assignment.id);
    hub.root.record_group_message(&job.run_id, reply)
}

pub(in crate::agent) fn steer_active_bot(
    registry: &Registry,
    root: &Session,
    speaker: &bot_runtime::Speaker,
    content: &str,
    parts: &[skill_input::MessagePart],
) -> Result<bool, AgentError> {
    let hub = registry
        .0
        .lock()
        .map_err(|_| AgentError::internal())?
        .get(&root.id)
        .cloned();
    let Some(hub) = hub else {
        return Ok(false);
    };
    let (run_id, worker_id) = {
        let state = hub.manifest.lock().map_err(|_| AgentError::internal())?;
        let worker = state
            .jobs
            .values()
            .find(|job| {
                job.run_id == state.run_id
                    && job.status.active()
                    && job.bot.as_ref().is_some_and(|bot| bot.id == speaker.id)
            })
            .map(|job| job.id.clone());
        (state.run_id.clone(), worker)
    };
    let Some(worker_id) = worker_id else {
        return Ok(false);
    };
    let worker = hub
        .live
        .lock()
        .map_err(|_| AgentError::internal())?
        .get(&worker_id)
        .cloned();
    let Some(worker) = worker else {
        return Ok(false);
    };
    root.record_bot_correction(&run_id, &worker, speaker, content, parts)
}
