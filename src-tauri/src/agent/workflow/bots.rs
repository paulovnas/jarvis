use super::*;
use crate::bots::{BotProfile, ConversationRoute};
use bot_runtime::{GroupMessage, GroupMessageKind};

const MAX_DELEGATIONS: usize = 12;
const MAX_BOT_MESSAGES: u8 = 32;

fn worker_mode(options: &TurnOptions, read_only: bool) -> Mode {
    if read_only && !options.unattended() {
        Mode::Plan
    } else {
        options.mode
    }
}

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
    options.mode = worker_mode(&options, read_only);
    bot_model::apply(choice, &mut options);
    options
}

fn bot_job(
    bot: &BotProfile,
    id: String,
    run_id: &str,
    parent_id: &str,
    parent_scope: Option<crate::bots::BotToolScope>,
    prompt: String,
    options: TurnOptions,
) -> Job {
    let now = now();
    Job {
        managed: None,
        bot: Some(bot.into()),
        bot_parent_scope: parent_scope,
        custom_agent: None,
        custom_step_id: None,
        phase: Phase::Implementation,
        id,
        parent_id: parent_id.into(),
        run_id: run_id.into(),
        role: Role::Builder,
        title: bot.name.clone(),
        prompt,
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
    }
}

fn active_member<'a>(state: &'a Manifest, target: &str) -> Option<&'a Job> {
    state.jobs.values().find(|job| {
        job.run_id == state.run_id
            && job.status.active()
            && job.handoff.is_none()
            && job.bot.as_ref().is_some_and(|bot| bot.id == target)
    })
}

fn has_assignment_slot(state: &Manifest) -> bool {
    state.jobs.len() < MAX_JOBS
        && state
            .jobs
            .values()
            .filter(|job| job.run_id == state.run_id && job.bot.is_some())
            .count()
            < MAX_DELEGATIONS
}

fn reserve_peer_reply(
    hub: &Hub,
    state: &mut Manifest,
    sender: &BotProfile,
    recipient: &BotProfile,
    caller: &str,
    mut message: GroupMessage,
    mut options: TurnOptions,
) -> Result<(Option<ChatSnapshot>, Job), AgentError> {
    if state.bot_message_count >= MAX_BOT_MESSAGES || !has_assignment_slot(state) {
        return Err(invalid(
            "Este turno alcançou o limite de mensagens ou delegações do grupo.",
        ));
    }
    let recorded = hub
        .root
        .group_message(&state.run_id, |entry| entry.id == message.id)?;
    let id = match recorded.and_then(|entry| entry.assignment_id) {
        Some(id) => id,
        None => library::new_id()?,
    };
    // A short reply may run alongside the implementation it discusses.
    options.mode = Mode::Plan;
    let job = bot_job(
        recipient,
        id,
        &state.run_id,
        caller,
        sender.tool_scope.clone(),
        message.content.clone(),
        options,
    );
    message.assignment_id = Some(job.id.clone());
    let message_id = message.id.clone();
    let snapshot = hub.root.record_group_message(&state.run_id, message)?;
    state.jobs.insert(job.id.clone(), job.clone());
    state.posted_bot_messages.push(message_id);
    state.bot_message_count += 1;
    Ok((snapshot, job))
}

fn previous_assignment<'a>(
    state: &'a Manifest,
    target: &str,
    task: &str,
    mode: Mode,
    bead_id: Option<&str>,
) -> Result<Option<&'a Job>, AgentError> {
    let assignments = || {
        state.jobs.values().filter(|job| {
            job.run_id == state.run_id && job.bot.as_ref().is_some_and(|bot| bot.id == target)
        })
    };
    if let Some(active) = assignments().find(|job| job.status.active()) {
        return if active.prompt == task
            && active.options.mode == mode
            && active.bead_id.as_deref() == bead_id
        {
            Ok(Some(active))
        } else {
            Err(invalid("Este bot já tem uma tarefa ativa. Use bot_message para enviar uma orientação ou aguarde o resultado antes de mudar o modo."))
        };
    }
    Ok(assignments()
        .filter(|job| job.prompt == task && job.bead_id.as_deref() == bead_id)
        .filter(|job| {
            // Only an explicitly blocked read-only run can be redispatched as
            // Build. Keep completed work and uncertain Build results intact.
            !(mode == Mode::Build
                && job.options.mode == Mode::Plan
                && job.status == Status::Blocked
                && job
                    .handoff
                    .as_ref()
                    .is_some_and(|handoff| handoff.verdict == Verdict::Blocked))
        })
        .max_by_key(|job| (job.status == Status::Completed, job.created_at)))
}

fn assignment_bead(mode: Mode, id: Option<&str>) -> Result<Option<String>, AgentError> {
    let id = id.map(str::trim).filter(|id| !id.is_empty());
    if mode == Mode::Build && id.is_none() {
        return Err(AgentError::new("group_plan_required", "Crie ou encontre o épico e as tarefas filhas no Beads deste grupo. Informe o ID da tarefa desta delegação em beadId."));
    }
    Ok(id.map(str::to_owned))
}

fn assignment_receipt(job: &Job, scheduled: bool) -> String {
    json!({"assignmentId":job.id,"messageId":job.id,"bot":job.bot,"beadId":job.bead_id,"status":job.status,"mode":job.options.mode,"scheduled":scheduled,"handoff":job.handoff,"error":job.error}).to_string()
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
        request_reply: bool,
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
            let (run_id, public, addressed_by_human, root_options) = {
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
                let addressed = current
                    .turn
                    .auxiliary_messages
                    .iter()
                    .filter_map(|message| message.bot_speaker.as_ref())
                    .map(|bot| bot.id.clone())
                    .collect::<HashSet<_>>();
                (active.id.clone(), speaker.clone(), addressed, current.turn.options.clone())
            };
            let route = hub.env.state.with_connection(&hub.env.home, |db| {
                crate::bots::conversation_route(db, &hub.root.id)
            })?;
            let Some(ConversationRoute::Group { members, .. }) = route else {
                return Err(invalid("Mensagens entre bots exigem uma conversa de grupo."));
            };
            let reply_options = (request_reply && target != bot_runtime::HUMAN && target != public.id)
                .then(|| {
                    let recipient = bot_runtime::member(&members, &target)?;
                    let choice = bot_model::resolve(recipient, hub.env.browser_app.as_ref())?;
                    bot_model::validate_for_turn(&hub.env.state, &hub.env.oauth, &hub.env.home, &choice)?;
                    Ok::<_, AgentError>(worker_options(root_options, &choice, false))
                });
            let (snapshot, job, assignment_id) = hub.mutate(|state| {
                    if *signal.borrow() || *hub.root_signal.borrow() || state.run_id != run_id {
                        return Err(AgentError::cancelled());
                    }
                    let (sender, recipient) = message_address(
                        state,
                        &members,
                        &public,
                        &caller,
                        &target,
                        &addressed_by_human,
                        bot_runtime::human(&hub.env.home),
                    )?;
                    if state.posted_bot_messages.contains(&message_id) {
                        let assignment_id = hub.root.group_message(&run_id, |message| {
                            message.id == message_id && message.kind == GroupMessageKind::Assignment
                        })?.and_then(|message| message.assignment_id);
                        return Ok((None, None, assignment_id));
                    }
                    if let Some(options) = reply_options.filter(|_| active_member(state, &target).is_none()) {
                        let recipient_profile = bot_runtime::member(&members, &target)?;
                        let sender_profile = bot_runtime::member(&members, &sender.id)?;
                        let message = GroupMessage::new(message_id.clone(), sender, recipient, text.clone(), GroupMessageKind::Assignment);
                        let (snapshot, job) = reserve_peer_reply(&hub, state, sender_profile, recipient_profile, &caller, message, options?)?;
                        let assignment_id = job.id.clone();
                        return Ok((snapshot, Some(job), Some(assignment_id)));
                    }
                    queue_addressed_message(state, &sender, &public, &caller, &target, &text)?;
                    if target != bot_runtime::HUMAN {
                        state.messages.last_mut().ok_or_else(AgentError::internal)?.public_target = Some(receipt_runtime::target(&run_id, reactions::MessageKind::Group, &message_id));
                    }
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
                    let snapshot = hub.root.record_group_message(&run_id, message)?;
                    state.posted_bot_messages.push(message_id.clone());
                    Ok((snapshot, None, None))
            })?;
            if let Some(snapshot) = snapshot {
                (hub.root.emit)(snapshot);
            }
            let error = job.and_then(|job| dispatch::launch(hub, job, None).err()).map(|error| error.message);
            Ok(json!({"posted":true,"messageId":message_id,"botId":target,"assignmentId":assignment_id,"dispatchError":error}).to_string())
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
        bead_id: Option<&str>,
        signal: watch::Receiver<bool>,
    ) -> Result<String, AgentError> {
        if self.id != "main" || speaker == target || task.trim().is_empty() || task.len() > 8000 {
            return Err(invalid("Escolha outro bot do grupo e informe a tarefa."));
        }
        let hub = self.hub.clone();
        let (run_id, root_options) = {
            let data = hub.root.data.lock().map_err(|_| AgentError::internal())?;
            let turn = &data.turns.last().ok_or_else(AgentError::internal)?.turn;
            if turn
                .bot_speaker
                .as_ref()
                .is_none_or(|bot| bot.id != speaker)
            {
                return Err(invalid("A execução pública deste bot já terminou."));
            }
            (turn.id.clone(), turn.options.clone())
        };
        let task = task.trim();
        let mode = worker_mode(&root_options, read_only);
        let bead_id = assignment_bead(mode, bead_id)?;
        {
            let state = hub.manifest.lock().map_err(|_| AgentError::internal())?;
            if *signal.borrow() || run_id != state.run_id || !state.root_status.active() {
                return Err(AgentError::cancelled());
            }
            if let Some(previous) =
                previous_assignment(&state, target, task, mode, bead_id.as_deref())?
            {
                return Ok(assignment_receipt(previous, false));
            }
        }
        if let Some(id) = &bead_id {
            dispatch::check_group_task(&hub, id, signal.clone()).await?;
        }
        let speaker = speaker.to_owned();
        let target = target.to_owned();
        let task = task.to_owned();
        tauri::async_runtime::spawn_blocking(move || {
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
                if *signal.borrow()
                    || *hub.root_signal.borrow()
                    || run_id != state.run_id
                    || !state.root_status.active()
                {
                    return Err(AgentError::cancelled());
                }
                if hub.root.has_pending_bot_correction()? {
                    return Err(bot_runtime::pending_human_message());
                }
                if let Some(previous) =
                    previous_assignment(state, &target, &task, options.mode, bead_id.as_deref())?
                {
                    return Ok((previous.clone(), false, None));
                }
                if !has_assignment_slot(state) {
                    return Err(invalid("Este turno alcançou o limite de delegações."));
                }
                let recorded = hub.root.group_message(&state.run_id, |message| {
                    message.kind == GroupMessageKind::Assignment
                        && message.sender.id == speaker
                        && message.recipient.id == target
                        && message.content == task
                        && !state.jobs.contains_key(&message.id)
                })?;
                let id = match recorded {
                    Some(message) => message.id,
                    None => library::new_id()?,
                };
                let mut job = bot_job(
                    bot,
                    id,
                    &state.run_id,
                    "main",
                    parent.tool_scope.clone(),
                    task,
                    options,
                );
                job.bead_id = bead_id;
                let mut message = GroupMessage::new(
                    job.id.clone(),
                    parent.into(),
                    bot.into(),
                    job.prompt.clone(),
                    GroupMessageKind::Assignment,
                );
                message.assignment_id = Some(job.id.clone());
                let snapshot = hub.root.record_group_message(&job.run_id, message)?;
                state.jobs.insert(job.id.clone(), job.clone());
                Ok((job, true, snapshot))
            })?;
            let result = assignment_receipt(&job, start);
            if let Some(snapshot) = snapshot {
                (hub.root.emit)(snapshot);
            }
            if start {
                dispatch::launch(hub, job, None)?;
            }
            Ok(result)
        })
        .await
        .map_err(|_| AgentError::internal())?
    }

    pub(in crate::agent) async fn wait_for_bots(
        &self,
        signal: watch::Receiver<bool>,
    ) -> Result<String, AgentError> {
        let (messages, public_messages_pending) = self.wait_for_private_handoffs(signal).await?;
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
        Ok(json!({"internalHandoffs":messages,"pendingBots":pending,"publicMessagesPending":public_messages_pending}).to_string())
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
    assert_eq!(job.mode, Mode::Build);
    let conversation = worker_options(parent.clone(), &worker, true);
    assert_eq!(conversation.mode, Mode::Plan);
    assert_eq!(conversation.model_selection.as_ref(), Some(&worker));
    parent.approval_mode = ApprovalMode::Unattended;
    assert_eq!(
        worker_options(parent.clone(), &worker, true).mode,
        Mode::Build
    );
    parent.mode = Mode::Plan;
    assert_eq!(
        worker_options(parent.clone(), &worker, true).mode,
        Mode::Plan
    );
    assert_eq!(worker_options(parent, &worker, false).mode, Mode::Plan);
}

#[test]
fn redelegation_only_upgrades_an_explicitly_blocked_read_only_assignment() {
    let (_fixture, hub) = super::tests::hub();
    let mut state = hub.manifest.lock().unwrap().clone();
    let lookup = |state: &Manifest, task: &str, mode| {
        previous_assignment(state, "builder", task, mode, None).map(|job| job.map(|job| job.status))
    };
    let mut previous = super::tests::job(&hub, Role::Builder, ".");
    previous.bot = Some(bot_runtime::Speaker {
        id: "builder".into(),
        name: "Construtor".into(),
    });
    previous.options.mode = Mode::Plan;
    previous.status = Status::Running;
    state.jobs.insert(previous.id.clone(), previous.clone());
    assert!(lookup(&state, &previous.prompt, Mode::Build).is_err());
    assert_eq!(
        lookup(&state, &previous.prompt, Mode::Plan).unwrap(),
        Some(Status::Running)
    );
    previous.status = Status::Blocked;
    previous.handoff = Some(Handoff {
        verdict: Verdict::Blocked,
        summary: "Read-only execution cannot implement.".into(),
        outcomes: vec![],
        evidence: vec![],
        validation: vec![],
        limitations: vec![],
        task_ids: vec![],
    });
    state.jobs.insert(previous.id.clone(), previous.clone());
    assert_eq!(lookup(&state, &previous.prompt, Mode::Build).unwrap(), None);
    assert_eq!(
        lookup(&state, &previous.prompt, Mode::Plan).unwrap(),
        Some(Status::Blocked)
    );

    let mut build = previous.clone();
    build.id = "build".into();
    build.options.mode = Mode::Build;
    build.status = Status::Interrupted;
    state.jobs.insert(build.id.clone(), build.clone());
    assert_eq!(
        lookup(&state, &previous.prompt, Mode::Build).unwrap(),
        Some(Status::Interrupted)
    );
    build.status = Status::Completed;
    state.jobs.insert(build.id.clone(), build.clone());
    assert_eq!(
        lookup(&state, &previous.prompt, Mode::Plan).unwrap(),
        Some(Status::Completed)
    );
    build.bead_id = Some("group-child".into());
    state.jobs.insert(build.id.clone(), build);
    assert!(lookup(&state, &previous.prompt, Mode::Build)
        .unwrap()
        .is_none());
    assert!(previous_assignment(
        &state,
        "builder",
        &previous.prompt,
        Mode::Build,
        Some("group-child")
    )
    .unwrap()
    .is_some_and(|job| job.status == Status::Completed));
}

#[tokio::test]
async fn build_delegation_requires_a_bead_even_when_progress_is_visible_and_yolo_is_on() {
    let (_fixture, hub) = super::tests::hub();
    for approval in [ApprovalMode::Unattended, ApprovalMode::Manual] {
        hub.root
            .update(true, |data| {
                let turn = &mut data.turns.last_mut().unwrap().turn;
                turn.options.approval_mode = approval;
                turn.bot_speaker = Some(bot_runtime::Speaker {
                    id: "planner".into(),
                    name: "Planejador".into(),
                });
            })
            .unwrap();
        super::super::tasks::execute(&hub.root, &json!({
            "tasks":[{"id":"build","title":"Implement and verify the change","status":"in_progress"}]
        })).unwrap();
        let exec = Execution {
            hub: hub.clone(),
            id: "main".into(),
            role: Role::Builder,
            flow: Flow::Standard,
            scope: vec![".".into()],
        };
        let result = exec
            .delegate_bot(
                "planner",
                "builder",
                "Implement the change",
                false,
                None,
                hub.root_signal.clone(),
            )
            .await;
        assert_eq!(result.unwrap_err().code, "group_plan_required");
        assert!(hub.root.snapshot().unwrap().turns[0]
            .bot_messages
            .is_empty());
    }
    assert_eq!(assignment_bead(Mode::Plan, None).unwrap(), None);
    assert_eq!(
        assignment_bead(Mode::Build, Some("group-child"))
            .unwrap()
            .as_deref(),
        Some("group-child")
    );
}

fn message_address(
    state: &Manifest,
    members: &[BotProfile],
    public: &bot_runtime::Speaker,
    caller: &str,
    target: &str,
    addressed_by_human: &HashSet<String>,
    human: bot_runtime::Speaker,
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
    if target == bot_runtime::HUMAN {
        if caller != "main" && !addressed_by_human.contains(&sender.id) {
            return Err(invalid(
                "Responda diretamente ao usuário quando ele se dirigir a você.",
            ));
        }
        return Ok((sender.clone(), human));
    }
    let recipient = bot_runtime::member(members, target)?;
    Ok((sender.clone(), recipient.into()))
}

#[test]
fn a_worker_can_reply_to_the_person_only_after_being_addressed() {
    let (_fixture, hub) = super::tests::hub();
    let profile = |id: &str| BotProfile {
        id: id.into(),
        name: id.into(),
        ..Default::default()
    };
    let members = [profile("admin"), profile("worker")];
    let public = (&members[0]).into();
    let mut worker = super::tests::job(&hub, Role::Builder, ".");
    worker.bot = Some((&members[1]).into());
    worker.status = Status::Running;
    hub.mutate(|state| {
        state.jobs.insert(worker.id.clone(), worker.clone());
        let resolve = |recipients: &HashSet<String>| {
            message_address(
                state,
                &members,
                &public,
                &worker.id,
                bot_runtime::HUMAN,
                recipients,
                bot_runtime::Speaker { id: bot_runtime::HUMAN.into(), name: "Paulo".into() },
            )
        };
        assert!(resolve(&HashSet::new()).is_err());
        let (sender, recipient) = resolve(&HashSet::from(["worker".into()]))?;
        assert_eq!(sender.id, "worker");
        assert_eq!(recipient.id, bot_runtime::HUMAN);
        assert_eq!(recipient.name, "Paulo");
        Ok(())
    })
    .unwrap();
}

#[cfg(test)]
pub(super) fn enqueue_message(
    state: &mut Manifest,
    members: &[BotProfile],
    public: &bot_runtime::Speaker,
    caller: &str,
    target: &str,
    text: &str,
) -> Result<(), AgentError> {
    let (sender, _) = message_address(state, members, public, caller, target, &HashSet::new(), bot_runtime::Speaker { id: bot_runtime::HUMAN.into(), name: "Você".into() })?;
    queue_addressed_message(state, &sender, public, caller, target, text)
}

fn queue_addressed_message(
    state: &mut Manifest,
    sender: &bot_runtime::Speaker,
    public: &bot_runtime::Speaker,
    caller: &str,
    target: &str,
    text: &str,
) -> Result<(), AgentError> {
    if state.bot_message_count >= MAX_BOT_MESSAGES {
        return Err(invalid(
            "Este turno alcançou o limite de mensagens do grupo.",
        ));
    }
    if target == bot_runtime::HUMAN {
        state.bot_message_count += 1;
        return Ok(());
    }
    let recipient = if public.id == target {
        "main"
    } else {
        active_member(state, target)
            .map(|job| job.id.as_str())
            .ok_or_else(|| invalid("O bot escolhido não tem uma tarefa ativa neste turno."))?
    };
    if state.messages.len() >= 128 {
        return Err(invalid(
            "Este turno alcançou o limite de mensagens entre bots.",
        ));
    }
    state.messages.push(Message {
        from: caller.to_owned(),
        to: recipient.to_owned(),
        text: json!({"kind":"bot_message","sender":sender,"message":text}).to_string(),
        public_target: None,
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
        message.public_target.is_some() || (message.to == "main"
            && manifest
                .jobs
                .get(&message.from)
                .is_some_and(|job| job.bot.is_some()))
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
            public_target: None,
        });
    }
}

pub(super) fn record_reply(
    hub: &Hub,
    job: &Job,
    handoff: &Handoff,
) -> Result<Option<ChatSnapshot>, AgentError> {
    let assignment = hub.root.group_message(&job.run_id, |message| {
        message.kind == GroupMessageKind::Assignment
            && message.assignment_id.as_deref() == Some(&job.id)
    })?;
    let (sender, recipient, reply_to) = if let Some(assignment) = assignment {
        (assignment.recipient, assignment.sender, assignment.id)
    } else {
        let Some(bot) = &job.bot else {
            return Ok(None);
        };
        let data = hub.root.data.lock().map_err(|_| AgentError::internal())?;
        let directed = data.turns.last().is_some_and(|turn| {
            turn.turn.id == job.run_id
                && turn.turn.auxiliary_messages.iter().any(|message| {
                    message.id == job.id && message.bot_speaker.as_ref() == Some(bot)
                })
        });
        if !directed {
            return Ok(None);
        }
        (
            bot.clone(),
            bot_runtime::human(&hub.env.home),
            job.id.clone(),
        )
    };
    let mut reply = GroupMessage::new(
        format!("reply:{}", job.id),
        sender,
        recipient,
        handoff.summary.trim().to_owned(),
        GroupMessageKind::Reply,
    );
    reply.assignment_id = Some(job.id.clone());
    reply.reply_to = Some(reply_to);
    hub.root.record_group_message(&job.run_id, reply)
}

pub(in crate::agent) fn dispatch_addressed_bot(
    registry: &Registry,
    root: &Session,
    bot: &BotProfile,
    content: &str,
    options: &TurnOptions,
    parts: &[skill_input::MessagePart],
) -> Result<bool, AgentError> {
    let Some(hub) = group_hub(registry, root)? else {
        return Ok(false);
    };
    let Some((job, snapshot)) = reserve_addressed_member(&hub, bot, content, options, parts)?
    else {
        return Ok(false);
    };
    (hub.root.emit)(snapshot);
    // A launch failure settles the accepted job and is reported to the coordinator.
    let _ = dispatch::launch(hub, job, None);
    Ok(true)
}

fn reserve_addressed_member(
    hub: &Hub,
    bot: &BotProfile,
    content: &str,
    options: &TurnOptions,
    parts: &[skill_input::MessagePart],
) -> Result<Option<(Job, ChatSnapshot)>, AgentError> {
    hub.mutate(|state| {
        // Admit alongside existing group work. With no workers, rely on normal
        // turn admission so a chat already finishing cannot strand a new job.
        if *hub.root_signal.borrow()
            || !state.root_status.active()
            || active_member(state, &bot.id).is_some()
            || !has_assignment_slot(state)
            || !state.jobs.values().any(|job| {
                job.run_id == state.run_id && job.parent_id == "main" && job.status.active()
            })
        {
            return Ok(None);
        }
        let job = bot_job(
            bot,
            library::new_id()?,
            &state.run_id,
            "main",
            None,
            content.into(),
            options.clone(),
        );
        let message = queue::QueuedMessage {
            id: job.id.clone(),
            content: content.into(),
            options: options.clone(),
            parts: parts.to_vec(),
            bot_speaker: job.bot.clone(),
            auxiliary_for: None,
            sent_at: Some(now()),
            after_step: None,
        };
        let Some(snapshot) = hub.root.record_group_user_message(&state.run_id, message)? else {
            return Ok(None);
        };
        state.jobs.insert(job.id.clone(), job.clone());
        Ok(Some((job, snapshot)))
    })
}

#[test]
fn a_new_human_mention_routes_to_its_bot_during_other_group_work() {
    let (_fixture, hub) = super::tests::hub();
    let bot = BotProfile {
        id: "reviewer".into(),
        name: "Revisora".into(),
        ..Default::default()
    };
    let mut other = super::tests::job(&hub, Role::Builder, ".");
    other.bot = Some(bot_runtime::Speaker {
        id: "builder".into(),
        name: "Construtor".into(),
    });
    other.status = Status::Running;
    let run = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let mut options = super::super::tests::options(ApprovalMode::Unattended);
    options.workflow = Some(Flow::Standard);
    other.run_id.clone_from(&run);
    assert!(reserve_addressed_member(&hub, &bot, "Sem slot ativo", &options, &[]).unwrap().is_none());
    hub.mutate(|state| {
        state.run_id = run.clone();
        state.jobs.insert(other.id.clone(), other.clone());
        Ok(())
    })
    .unwrap();
    let (job, snapshot) =
        reserve_addressed_member(&hub, &bot, "@Revisora, você viu o plano?", &options, &[])
            .unwrap()
            .unwrap();
    assert_eq!(job.options.mode, Mode::Build);
    assert!(job.options.unattended());
    assert_eq!(snapshot.turns[0].auxiliary_messages[0].id, job.id);
    assert_eq!(hub.job(&other.id).unwrap().status, Status::Running);
    assert!(
        reserve_addressed_member(&hub, &bot, "Outra pergunta", &options, &[])
            .unwrap()
            .is_none()
    );
    let (worker, _) = storage::worker(&hub, &job, None).unwrap();
    let snapshot = worker.snapshot().unwrap();
    assert_eq!(snapshot.turns[0].user, "@Revisora, você viu o plano?");
    assert!(worker.data.lock().unwrap().turns[0]
        .wire
        .iter()
        .any(|item| {
            item["content"].as_str().is_some_and(|text| {
                text.contains("other ongoing request in this group is reference only")
                    && text.contains("Implement the requested outcome")
            })
        }));
    let reply = record_reply(
        &hub,
        &job,
        &Handoff {
            verdict: Verdict::Completed,
            summary: "Sim, li o plano.".into(),
            outcomes: vec![],
            evidence: vec![],
            validation: vec![],
            limitations: vec![],
            task_ids: vec![],
        },
    )
    .unwrap()
    .unwrap();
    let message = &reply.turns[0].bot_messages[0];
    assert_eq!(message.recipient.id, bot_runtime::HUMAN);
    assert_eq!(message.reply_to.as_deref(), Some(job.id.as_str()));
}

#[test]
fn an_instant_group_dispatch_keeps_an_older_request_to_that_bot_in_order() {
    let (_fixture, hub) = super::tests::hub();
    let bot = BotProfile { id: "reviewer".into(), name: "Revisora".into(), ..Default::default() };
    let mut other = super::tests::job(&hub, Role::Builder, ".");
    other.status = Status::Running;
    other.run_id = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    hub.mutate(|state| {
        state.run_id.clone_from(&other.run_id);
        state.jobs.insert(other.id.clone(), other);
        Ok(())
    }).unwrap();
    let options = super::super::tests::options(ApprovalMode::Yolo);
    hub.root.submit_bot_message("Earlier review".into(), options.clone(), vec![], (&bot).into(), false).unwrap();
    assert!(reserve_addressed_member(&hub, &bot, "New review", &options, &[]).unwrap().is_none());
    let snapshot = hub.root.snapshot().unwrap();
    assert_eq!(snapshot.queued_messages[0].content, "Earlier review");
    assert!(snapshot.turns[0].auxiliary_messages.is_empty());
}

#[test]
fn an_idle_peer_gets_a_short_reply_turn_linked_to_the_visible_question() {
    let (_fixture, hub) = super::tests::hub();
    let builder = BotProfile {
        id: "builder".into(),
        name: "Construtor".into(),
        ..Default::default()
    };
    let reviewer = BotProfile {
        id: "reviewer".into(),
        name: "Revisora".into(),
        ..Default::default()
    };
    let run = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let options = super::super::tests::options(ApprovalMode::Unattended);
    let question = "O contrato antigo aceita esse campo?";
    let (snapshot, reply_job) = hub
        .mutate(|state| {
            state.run_id = run.clone();
            let mut writing = bot_job(
                &builder,
                "writer".into(),
                &run,
                "main",
                None,
                "Implemente a mudança.".into(),
                options.clone(),
            );
            writing.status = Status::Running;
            state.jobs.insert(writing.id.clone(), writing);
            let message = GroupMessage::new(
                "post:writer:question".into(),
                (&builder).into(),
                (&reviewer).into(),
                question.into(),
                GroupMessageKind::Assignment,
            );
            reserve_peer_reply(&hub, state, &builder, &reviewer, "writer", message, options)
        })
        .unwrap();
    let snapshot = snapshot.unwrap();
    let message = &snapshot.turns[0].bot_messages[0];
    assert_eq!(message.content, question);
    assert_eq!(message.sender.id, builder.id);
    assert_eq!(
        message.assignment_id.as_deref(),
        Some(reply_job.id.as_str())
    );
    assert_eq!(reply_job.parent_id, "writer");
    assert_eq!(reply_job.options.mode, Mode::Plan);
    assert_eq!(hub.job("writer").unwrap().status, Status::Running);
    let (reply_session, _) = storage::worker(&hub, &reply_job, None).unwrap();
    let data = reply_session.data.lock().unwrap();
    let wire = data.turns[0].wire.last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(wire.contains("Construtor") && wire.contains(question));
    drop(data);
    let answer = record_reply(
        &hub,
        &reply_job,
        &Handoff {
            verdict: Verdict::Completed,
            summary: "Sim, o campo é opcional.".into(),
            outcomes: vec![],
            evidence: vec![],
            validation: vec![],
            limitations: vec![],
            task_ids: vec![],
        },
    )
    .unwrap()
    .unwrap();
    let response = &answer.turns[0].bot_messages[1];
    assert_eq!(response.recipient.id, builder.id);
    assert_eq!(response.reply_to.as_deref(), Some(message.id.as_str()));
}

fn group_hub(registry: &Registry, root: &Session) -> Result<Option<Arc<Hub>>, AgentError> {
    Ok(registry
        .0
        .lock()
        .map_err(|_| AgentError::internal())?
        .get(&root.id)
        .cloned())
}

pub(in crate::agent) fn steer_active_bot(
    registry: &Registry,
    root: &Session,
    speaker: &bot_runtime::Speaker,
    content: &str,
    parts: &[skill_input::MessagePart],
) -> Result<bool, AgentError> {
    if root
        .enqueue_bot_correction(speaker, content, parts)?
        .is_some()
    {
        wake_group_inbox(registry, root);
        return Ok(true);
    }
    let Some(hub) = group_hub(registry, root)? else {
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
    let delivered = root.record_bot_correction(&run_id, &worker, speaker, content, parts)?;
    if delivered {
        hub.changed.send_modify(|_| {});
    }
    Ok(delivered)
}

pub(in crate::agent) fn wake_group_inbox(registry: &Registry, root: &Session) {
    if let Some(hub) = registry
        .0
        .lock()
        .ok()
        .and_then(|hubs| hubs.get(&root.id).cloned())
    {
        hub.changed.send_modify(|_| {});
    }
}
