//! Temporary workers owned by an individual bot turn.
use super::*;
use crate::bots::SubagentSettings;
use std::collections::HashSet;

const SPAWN: &str = "bot_spawn_subagent";
const WAIT: &str = "bot_wait_subagents";

#[derive(Debug, Clone)]
pub(super) struct Worker {
    launch_id: String,
    tools: HashSet<String>,
}

impl Worker {
    pub(super) fn allows(&self, name: &str, whole_project: bool) -> bool {
        name == "hub_complete"
            || (self.tools.contains(name)
                && !name.starts_with("bot_")
                && !name.starts_with("hub_")
                && !name.starts_with("jarvito_")
                && !name.starts_with("jarvis_propose_")
                && !matches!(name, "ask_user" | "validation_publish" | "learn_project")
                && !super::super::self_development::handles(name)
                && (whole_project
                    || !matches!(
                        name,
                        "bash" | "process_start" | "terminal_start" | "workflow_check"
                    )))
    }
}

pub(in crate::agent) fn handles(name: &str) -> bool {
    matches!(name, SPAWN | WAIT)
}

pub(in crate::agent) const PARENT_INSTRUCTIONS: &str = "\nYour owner configured temporary subagents. Delegate focused independent tasks with bot_spawn_subagent when useful. Choose a listed model for each job. The same model can take several jobs within your parallel limit. Give each writer a distinct scope where possible and honor the current project and Beads plan. Continue independent work or use bot_wait_subagents when waiting. Review each relevant handoff and verify its claims and changes against the user's request before using it. You own the final response and any follow-up work.\n";
pub(super) const WORKER_INSTRUCTIONS: &str = "\nYou are a temporary subagent. Work within the assigned scope and the user's current constraints using the advertised tools and approval rules. Use hub_complete to deliver results, checks actually run, and limitations to the bot that delegated the task. That bot will review the result and respond to the user.\n";

pub(super) fn conflicts_with_child(exec: &Execution, tool: &ToolCall) -> bool {
    let paths = match tool.name.as_str() {
        "write" | "edit" => tool.args["path"].as_str().map(|path| vec![path.to_owned()]),
        "apply_patch" => super::super::patch::target_paths(&tool.args).ok(),
        "bash" | "process_start" | "terminal_start" | "workflow_check" => None,
        _ => return false,
    };
    exec.hub.manifest.lock().is_ok_and(|state| {
        state.jobs.values().any(|job| {
            job.parent_id == exec.id
                && job.managed.is_some()
                && job.status.active()
                && job.writes()
                && paths.as_ref().is_none_or(|paths| {
                    paths.iter().any(|path| {
                        dispatch::path_allowed(
                            &exec.hub.root.root,
                            &json!({"path":path}),
                            &job.scope,
                            Role::Builder,
                        )
                    })
                })
        })
    })
}

pub(in crate::agent) fn definitions(settings: &SubagentSettings) -> [Value; 2] {
    let models: Vec<_> = settings.models.iter().enumerate().map(|(index, model)| {
        json!({"id": index + 1, "executor": model.executor, "account": model.account, "model": model.model, "reasoning": model.reasoning})
    }).collect();
    let ids: Vec<_> = (1..=models.len()).collect();
    [
        tools::definition(SPAWN, &format!("Start a temporary subagent and return its ID immediately. Up to {} can be outstanding. Choose a configured model ID for each assignment. You may reuse the same ID on multiple jobs. Models: {}. Scope contains project-relative folders or files the worker may edit. Omit scope to inherit yours. Set readOnly for investigation. Provide relevant context and the expected result.", settings.max_parallel, json!(models)), json!({
                "modelId":{"type":"integer","enum":ids},
                "title":{"type":"string","minLength":1,"maxLength":120},
                "task":{"type":"string","minLength":1,"maxLength":16000},
                "scope":{"type":"array","minItems":1,"maxItems":16,"items":{"type":"string","minLength":1,"maxLength":4095}},
                "readOnly":{"type":"boolean"}
        }), &["modelId", "title", "task"]),
        tools::definition(WAIT, "Wait for results from your temporary subagents when there is no useful independent work. Completed results may also arrive automatically. Review the results before answering.", json!({}), &[]),
    ]
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Spawn {
    model_id: usize,
    title: String,
    task: String,
    scope: Option<Vec<String>>,
    #[serde(default)]
    read_only: bool,
}

fn allocate(
    exec: &Execution,
    state: &mut Manifest,
    settings: &SubagentSettings,
    request: Spawn,
    model: &settings::ModelChoice,
    mut options: TurnOptions,
    worker: Worker,
) -> Result<(Job, bool), AgentError> {
    let owned = |job: &&Job| {
        job.parent_id == exec.id && job.run_id == state.run_id && job.managed.is_some()
    };
    if let Some(previous) = state.jobs.values().filter(owned).find(|job| {
        job.managed
            .as_ref()
            .is_some_and(|saved| saved.launch_id == worker.launch_id)
    }) {
        return Ok((previous.clone(), false));
    }
    let active = state
        .jobs
        .values()
        .filter(owned)
        .filter(|job| job.status.active())
        .count();
    if active >= usize::from(settings.max_parallel) {
        return Err(AgentError::new("subagent_limit", "O bot atingiu seu limite de subagentes simultâneos. Aguarde uma entrega antes de abrir outra vaga."));
    }
    let scope = request.scope.unwrap_or_else(|| exec.scope.clone());
    if scope.is_empty()
        || !scope.iter().all(|path| {
            dispatch::path_allowed(
                &exec.hub.root.root,
                &json!({"path": path}),
                &exec.scope,
                Role::Builder,
            )
        })
    {
        return Err(invalid(
            "Escolha caminhos relativos dentro do escopo do bot.",
        ));
    }
    let title = request.title.trim();
    let task = request.task.trim();
    if title.is_empty() || title.chars().count() > 120 || task.is_empty() || task.len() > 16_000 {
        return Err(invalid("Informe um título e uma tarefa para o subagente."));
    }
    options.workflow = Some(Flow::Standard);
    options.custom_agent_id = None;
    options.custom_workflow_id = None;
    options.manual_validation = false;
    options.automatic_publication = None;
    if request.read_only {
        options.mode = Mode::Plan;
    }
    bot_model::apply(model, &mut options);
    let time = now();
    let job = Job {
        id: library::new_id()?,
        managed: Some(worker),
        bot: None,
        bot_parent_scope: None,
        custom_agent: None,
        custom_step_id: None,
        phase: Phase::Implementation,
        parent_id: exec.id.clone(),
        run_id: state.run_id.clone(),
        role: if options.mode == Mode::Plan {
            Role::Investigator
        } else {
            Role::Builder
        },
        title: title.into(),
        prompt: task.into(),
        acceptance: vec![],
        scope,
        bead_id: None,
        bead_fingerprint: None,
        dependencies: vec![],
        status: Status::Queued,
        created_at: time,
        updated_at: time,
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
    state.jobs.insert(job.id.clone(), job.clone());
    Ok((job, true))
}

pub(in crate::agent) async fn execute(
    bot: Option<&bot_runtime::Context>,
    parent: &Session,
    exec: Option<&Execution>,
    tool: &ToolCall,
    definitions: &[Value],
    mut signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    let settings = bot
        .and_then(bot_runtime::Context::subagent_settings)
        .ok_or_else(|| invalid("Subagentes desativados para este bot."))?;
    let exec = exec
        .filter(|exec| exec.can_manage_workers())
        .ok_or_else(|| invalid("Subagentes indisponíveis nesta execução."))?;
    if tool.name == WAIT {
        let has_work = {
            let state = exec
                .hub
                .manifest
                .lock()
                .map_err(|_| AgentError::internal())?;
            state
                .jobs
                .values()
                .any(|job| job.parent_id == exec.id && job.managed.is_some())
        };
        let (results, public_messages_pending) = if has_work {
            exec.wait_for_private_handoffs(signal).await?
        } else {
            (vec![], false)
        };
        return Ok(json!({"handoffs":results,"publicMessagesPending":public_messages_pending}).to_string());
    }
    if tool.name != SPAWN {
        return Err(invalid("Ferramenta de subagentes inválida."));
    }
    let request: Spawn = serde_json::from_value(tool.args.clone())
        .map_err(|_| invalid("Solicitação de subagente inválida."))?;
    let model_id = request.model_id;
    let model = model_id
        .checked_sub(1)
        .and_then(|index| settings.models.get(index))
        .cloned()
        .ok_or_else(|| {
            invalid("Escolha um dos modelos configurados para os subagentes deste bot.")
        })?;
    let hub = exec.hub.clone();
    let validation_target = model.clone();
    let validation = tauri::async_runtime::spawn_blocking(move || {
        bot_model::validate_target(
            &hub.env.state,
            &hub.env.oauth,
            &hub.env.home,
            &validation_target,
        )
    });
    tokio::select! {
        _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
        result = validation => result.map_err(|_| AgentError::internal())??,
    }
    let mut options = {
        let data = parent.data.lock().map_err(|_| AgentError::internal())?;
        if data.active.is_none() {
            return Err(AgentError::cancelled());
        }
        data.turns
            .last()
            .ok_or_else(AgentError::internal)?
            .turn
            .options
            .clone()
    };
    if exec.role_mode() == Mode::Plan {
        options.mode = Mode::Plan;
    }
    let tools = definitions
        .iter()
        .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
        .collect();
    let worker = Worker {
        launch_id: tool.id.clone(),
        tools,
    };
    let (job, start) = exec.hub.mutate(|state| {
        let parent_active = if exec.id == "main" {
            state.root_status.active()
        } else {
            state
                .jobs
                .get(&exec.id)
                .is_some_and(|job| job.run_id == state.run_id && job.status.active())
        };
        if !parent_active || *signal.borrow() || *exec.hub.root_signal.borrow() {
            return Err(AgentError::cancelled());
        }
        if parent.has_pending_bot_correction()? {
            return Err(bot_runtime::pending_human_message());
        }
        allocate(exec, state, settings, request, &model, options, worker)
    })?;
    let receipt = json!({"id":job.id,"modelId":model_id,"model":model.model,"reasoning":model.reasoning,"status":job.status});
    if start {
        dispatch::launch(exec.hub.clone(), job, None)?;
    }
    Ok(receipt.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_bot_can_assign_a_specific_model_with_its_own_scope() {
        let (_fixture, hub) = super::super::tests::hub();
        let mut bot = super::super::tests::job(&hub, Role::Builder, "src");
        bot.bot = Some(bot_runtime::Speaker {
            id: "builder".into(),
            name: "Construtor".into(),
        });
        bot.status = Status::Running;
        hub.mutate(|state| {
            state.jobs.insert(bot.id.clone(), bot.clone());
            Ok(())
        })
        .unwrap();
        let parent = Execution {
            hub: hub.clone(),
            id: bot.id.clone(),
            role: Role::Builder,
            flow: Flow::Standard,
            scope: bot.scope.clone(),
        };
        let preferences = SubagentSettings {
            enabled: true,
            max_parallel: 1,
            models: vec![
                serde_json::from_value(
                    json!({"account":"model-account","model":"fast","reasoning":null}),
                )
                .unwrap(),
                serde_json::from_value(
                    json!({"account":"other-account","model":"deepseek","reasoning":"high"}),
                )
                .unwrap(),
            ],
        };
        assert!(parent.can_manage_workers());
        let (child, _) = hub
            .mutate(|state| {
                allocate(
                    &parent,
                    state,
                    &preferences,
                    Spawn {
                        model_id: 2,
                        title: "Update the view".into(),
                        task: "Implement the agreed view".into(),
                        scope: Some(vec!["src/views".into()]),
                        read_only: false,
                    },
                    &preferences.models[1],
                    bot.options.clone(),
                    Worker {
                        launch_id: "requested".into(),
                        tools: ["read", "write", "bash", "bot_message"]
                            .map(str::to_owned)
                            .into(),
                    },
                )
            })
            .unwrap();
        let worker = Execution {
            hub: hub.clone(),
            id: child.id.clone(),
            role: child.role,
            flow: Flow::Standard,
            scope: child.scope.clone(),
        };
        assert_eq!(child.parent_id, bot.id);
        assert_eq!(child.options.account, "other-account");
        assert_eq!(child.options.reasoning.as_deref(), Some("high"));
        assert_eq!(child.options.approval_mode, bot.options.approval_mode);
        assert!(worker.allowed("write"));
        assert!(worker.allowed("hub_complete"));
        assert!(!worker.allowed("bash"));
        assert!(!worker.allowed("bot_message"));
        assert!(!worker.can_manage_workers());
        let durable = storage::load(&hub.directory, &hub.root.id)
            .unwrap()
            .unwrap();
        assert_eq!(durable.jobs.keys().collect::<Vec<_>>(), [&bot.id]);
    }
}
