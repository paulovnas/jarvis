use super::*;

mod direct_mcp;
mod managed;

#[test]
fn public_reply_to_the_person_does_not_wake_a_worker_or_the_speaker() {
    let (_fixture, hub) = hub();
    let admin = crate::bots::BotProfile {
        id: "admin".into(),
        name: "Admin".into(),
        ..Default::default()
    };
    let speaker = (&admin).into();
    hub.mutate(|state| {
        bots::enqueue_message(
            state,
            &[admin],
            &speaker,
            "main",
            bot_runtime::HUMAN,
            "I used the chat plan.",
        )
    })
    .unwrap();
    assert!(hub.drain("main").unwrap().is_empty());
    let state = hub.manifest.lock().unwrap();
    assert!(state.messages.is_empty());
    assert_eq!(state.bot_message_count, 1);
}

#[test]
fn bot_peer_message_reaches_the_addressed_durable_inbox() {
    let (_fixture, hub) = hub();
    let member = |id: &str| crate::bots::BotProfile {
        id: id.into(),
        name: id.into(),
        ..Default::default()
    };
    let members = [member("admin"), member("sender"), member("peer")];
    let public = (&members[0]).into();
    let mut sender = job(&hub, Role::Builder, ".");
    sender.bot = Some((&members[1]).into());
    sender.status = Status::Running;
    let mut peer = job(&hub, Role::Builder, ".");
    peer.bot = Some((&members[2]).into());
    let (worker, _signal) = storage::worker(&hub, &peer, None).unwrap();
    hub.mutate(|state| {
        state.jobs.insert(sender.id.clone(), sender.clone());
        state.jobs.insert(peer.id.clone(), peer.clone());
        bots::enqueue_message(
            state,
            &members,
            &public,
            &sender.id,
            "peer",
            "Verified result 42",
        )
    })
    .unwrap();
    assert_eq!(hub.job(&peer.id).unwrap().status, Status::Queued);
    let saved = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    assert_eq!(saved.jobs.len(), 2);
    assert!(hub.drain("main").unwrap().is_empty());
    assert_eq!(saved.jobs[&peer.id].status, Status::Interrupted);
    assert_eq!(saved.messages[0].to, peer.id);
    let exec = Execution {
        hub: hub.clone(),
        id: peer.id.clone(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    exec.deliver(&worker).unwrap();
    assert!(hub.drain(&peer.id).unwrap().is_empty());
    let private = worker.data.lock().unwrap();
    let wire = &private.turns.last().unwrap().wire;
    assert!(wire.iter().any(|item| {
        item["_jarvis_runtime"] == true
            && item["_jarvis_bot_handoff"] == true
            && item["content"]
                .as_str()
                .unwrap()
                .contains("Verified result 42")
    }));
    drop(private);
    hub.mutate(|state| {
        bots::enqueue_message(
            state,
            &members,
            &public,
            &sender.id,
            "admin",
            "Internal correction",
        )
    })
    .unwrap();
    assert_eq!(hub.drain("main").unwrap().len(), 1);
}

#[test]
fn public_peer_input_stays_pending_until_its_addressed_journal_commits_once() {
    let (_fixture, hub) = hub();
    let run_id = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let sender = bot_runtime::Speaker { id: "sender".into(), name: "Sender".into() };
    let recipient = bot_runtime::Speaker { id: "peer".into(), name: "Peer".into() };
    let mut job = job(&hub, Role::Builder, ".");
    job.bot = Some(recipient.clone());
    job.run_id = run_id.clone();
    let (worker, _signal) = storage::worker(&hub, &job, None).unwrap();
    let exec = Execution { hub: hub.clone(), id: job.id.clone(), role: Role::Builder, flow: Flow::Standard, scope: vec![".".into()] };
    let target = receipt_runtime::target(&run_id, reactions::MessageKind::Group, "public-post");
    hub.root.record_group_message(&run_id, bot_runtime::GroupMessage::new(
        "public-post".into(), sender, recipient, "Full peer input".into(), bot_runtime::GroupMessageKind::Message,
    )).unwrap();
    let message = Message { from: "main".into(), to: job.id, text: "Full peer input".into(), public_target: Some(target) };
    let enqueue = || hub.mutate(|state| { state.messages.push(message.clone()); Ok(()) }).unwrap();
    enqueue();

    exec.deliver(&hub.root).unwrap();
    assert_eq!(hub.manifest.lock().unwrap().messages.len(), 1);
    worker.data.lock().unwrap().storage_failed = true;
    assert!(exec.deliver(&worker).is_err());
    assert_eq!(hub.manifest.lock().unwrap().messages.len(), 1);
    worker.data.lock().unwrap().storage_failed = false;
    exec.deliver(&worker).unwrap();
    assert!(hub.manifest.lock().unwrap().messages.is_empty());

    // A manifest restored after the destination write must not duplicate the payload.
    enqueue();
    exec.deliver(&worker).unwrap();
    let (saved, _) = journal::read_only(&worker.journal).unwrap();
    let targets: Vec<_> = saved[0].wire.iter().flat_map(receipt_runtime::targets).collect();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].message_id, "public-post");
    assert!(hub.manifest.lock().unwrap().messages.is_empty());
}

#[tokio::test]
async fn bot_handoff_posts_its_own_reply_after_the_addressed_assignment() {
    use bot_runtime::{GroupMessage, GroupMessageKind, Speaker};
    let (_fixture, hub) = hub();
    let admin = Speaker {
        id: "jarvito".into(),
        name: "Jarvito".into(),
    };
    let member = Speaker {
        id: "builder".into(),
        name: "Construtor".into(),
    };
    let turn_id = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let mut worker = job(&hub, Role::Builder, ".");
    worker.run_id.clone_from(&turn_id);
    worker.bot = Some(member.clone());
    let mut assignment = GroupMessage::new(
        worker.id.clone(),
        admin.clone(),
        member.clone(),
        "Responda apenas OK.".into(),
        GroupMessageKind::Assignment,
    );
    assignment.assignment_id = Some(worker.id.clone());
    let sent = hub
        .root
        .record_group_message(&turn_id, assignment.clone())
        .unwrap()
        .unwrap();
    assert_eq!(sent.turns[0].bot_messages, [assignment.clone()]);
    let (worker_session, signal) = storage::worker(&hub, &worker, None).unwrap();
    hub.live
        .lock()
        .unwrap()
        .insert(worker.id.clone(), worker_session);
    hub.mutate(|state| {
        state.run_id.clone_from(&turn_id);
        state.jobs.insert(worker.id.clone(), worker.clone());
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: worker.id.clone(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let mut catalog = vec![questions::definition()];
    exec.filter(&mut catalog);
    assert!(catalog.iter().any(|tool| tool["name"] == "ask_user"));
    let complete = ToolCall {
        id: "complete".into(),
        name: "hub_complete".into(),
        status: "running".into(),
        args: json!({"verdict":"completed","summary":"OK","outcomes":["Respondi OK"],"evidence":[],"validation":[],"limitations":[],"taskIds":[]}),
        output: String::new(),
        duration_ms: 0,
    };
    dispatch::execute(&exec, &complete, signal.clone())
        .await
        .unwrap();
    dispatch::execute(&exec, &complete, signal).await.unwrap();
    let live = hub.root.snapshot().unwrap();
    let messages = &live.turns[0].bot_messages;
    assert!(live.revision > sent.revision);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].sender, member);
    assert_eq!(messages[1].recipient, admin);
    assert_eq!(messages[1].content, "OK");
    assert_eq!(
        messages[1].reply_to.as_deref(),
        Some(assignment.id.as_str())
    );
    assert_eq!(
        messages[1].assignment_id.as_deref(),
        Some(worker.id.as_str())
    );
    let (saved, _) = super::super::journal::read_only(&hub.root.journal).unwrap();
    assert_eq!(saved[0].turn.bot_messages, *messages);
}

fn direct_bot_hub(request: &str) -> (Fixture, Arc<Hub>) {
    let (fixture, mut hub) = hub_with_request(request);
    let id = library::companion::GLOBAL_CONVERSATION_ID;
    let root = Arc::get_mut(&mut Arc::get_mut(&mut hub).unwrap().root).unwrap();
    root.id = id.into();
    root.project = library::companion::GLOBAL_PROJECT_ID.into();
    hub.env.state.with_connection(&fixture.root, |db| {
        library::companion::ensure_global(db, &fixture.root)?;
        db.execute_batch(include_str!("../../bots/schema.sql"))?;
        db.execute("INSERT INTO bot_migration(id,phase) VALUES(1,'completed')", [])?;
        db.execute(
            "INSERT INTO bots(id,name,description,instructions,shape,color,eyes,conversation_id) VALUES ('jarvito','Jarvito','','','round','cyan','round',?1)",
            [id],
        )?;
        Ok::<_, library::LibraryError>(())
    }).unwrap();
    hub.root
        .update(true, |data| {
            let turn = &mut data.turns.last_mut().unwrap().turn;
            turn.bot_speaker = Some(bot_runtime::Speaker {
                id: "jarvito".into(),
                name: "Jarvito".into(),
            });
            turn.options.approval_mode = ApprovalMode::Unattended;
        })
        .unwrap();
    assert!(hub.root.global_companion());
    (fixture, hub)
}

#[tokio::test]
async fn jarvito_direct_chat_keeps_personal_artifacts_and_questions_in_global_yolo() {
    let (fixture, hub) = direct_bot_hub("Gere um resumo no chat.");
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let context = bot_runtime::Context::load(&hub.root, &hub.env.state, &fixture.root, Some(&exec))
        .unwrap()
        .unwrap();
    let mut definitions = super::super::companion_chat::tools();
    definitions.extend([
        questions::definition(),
        super::super::tools::definitions(Mode::Build)
            .into_iter()
            .find(|tool| tool["name"] == "bash")
            .unwrap(),
    ]);
    definitions.extend(artifact_tool::personal_definitions());
    exec.filter(&mut definitions);
    context.filter(&mut definitions);
    hub.root.snapshot().unwrap().turns[0]
        .options
        .filter_interactive_tools(&mut definitions, true);
    for name in [
        "ask_user",
        "artifact_list",
        "artifact_read",
        "artifact_publish",
        "artifact_open",
    ] {
        assert!(
            definitions.iter().any(|tool| tool["name"] == name),
            "{name}"
        );
    }
    assert!(!definitions.iter().any(|tool| tool["name"] == "bash"));
    let publish = definitions
        .iter()
        .find(|tool| tool["name"] == "artifact_publish")
        .unwrap();
    assert!(publish["parameters"]["properties"]["path"].is_null());
    let publish = ToolCall {
        id: "publish-personal".into(),
        name: "artifact_publish".into(),
        args: json!({"title":"Resumo", "filename":"resumo.md", "content":"Resumo do chat pessoal.", "open":false}),
        status: "running".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(exec.preflight(&publish).is_none());
    let receipt = artifact_tool::execute(
        &hub.root,
        &hub.root,
        Some(&exec),
        &hub.env.state,
        &fixture.root,
        &publish,
    )
    .await
    .unwrap();
    let result: Value = serde_json::from_str(&receipt).unwrap();
    assert_eq!(result["artifact"]["filename"], "resumo.md");
    assert!(result["artifact"]["id"].as_str().is_some());
}

#[test]
fn retained_worker_transcript_matches_its_parent_without_the_current_manifest_job() {
    let (_fixture, hub) = hub();
    let archived = job(&hub, Role::Builder, ".");
    let _worker = storage::worker(&hub, &archived, None).unwrap();
    assert!(!hub.manifest.lock().unwrap().jobs.contains_key(&archived.id));
    let path = storage::transcript_path(&hub.directory, &hub.root.id, &archived.id).unwrap();
    assert_eq!(path, hub.directory.join(format!("{}.jsonl", archived.id)));
    assert!(storage::transcript_path(&hub.directory, &"f".repeat(32), &archived.id).is_err());
    #[cfg(unix)]
    {
        let alias_id = "f".repeat(32);
        let alias = hub.directory.join(format!("{alias_id}.jsonl"));
        std::os::unix::fs::symlink(path, alias).unwrap();
        assert!(storage::transcript_path(&hub.directory, &hub.root.id, &alias_id).is_err());
    }
}

#[test]
fn bot_messages_reject_self_nonmembers_and_inactive_or_historical_jobs() {
    let (_fixture, hub) = hub();
    let member = |id: &str| crate::bots::BotProfile {
        id: id.into(),
        name: id.into(),
        ..Default::default()
    };
    let members = [
        member("admin"),
        member("sender"),
        member("idle"),
        member("old"),
    ];
    let public = (&members[0]).into();
    let mut sender = job(&hub, Role::Builder, ".");
    sender.bot = Some((&members[1]).into());
    sender.status = Status::Running;
    let mut idle = job(&hub, Role::Builder, ".");
    idle.bot = Some((&members[2]).into());
    idle.status = Status::Completed;
    let mut old = job(&hub, Role::Builder, ".");
    old.bot = Some((&members[3]).into());
    old.status = Status::Running;
    old.run_id = "previous".into();
    let mut state = hub.manifest.lock().unwrap();
    for job in [&sender, &idle, &old] {
        state.jobs.insert(job.id.clone(), job.clone());
    }
    for target in ["sender", "idle", "old", "other-group"] {
        assert!(bots::enqueue_message(
            &mut state, &members, &public, &sender.id, target, "private"
        )
        .is_err());
    }
    assert!(
        bots::enqueue_message(&mut state, &members, &public, &old.id, "admin", "private").is_err()
    );
    assert!(state.messages.is_empty());
}

#[tokio::test]
async fn a_group_correction_reaches_the_active_native_worker_and_stays_out_of_root_authority() {
    let (_fixture, hub) = hub();
    let target = bot_runtime::Speaker {
        id: "specialist".into(),
        name: "Especialista".into(),
    };
    let mut worker_job = job(&hub, Role::Builder, ".");
    worker_job.bot = Some(target.clone());
    worker_job.status = Status::Running;
    worker_job.prompt = "Inspect the test fixture.".into();
    worker_job.options.workflow = Some(Flow::Standard);
    worker_job.run_id = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let (worker, _signal) = storage::worker(&hub, &worker_job, None).unwrap();
    {
        let mut manifest = hub.manifest.lock().unwrap();
        manifest.run_id.clone_from(&worker_job.run_id);
        manifest
            .jobs
            .insert(worker_job.id.clone(), worker_job.clone());
    }
    hub.live
        .lock()
        .unwrap()
        .insert(worker_job.id.clone(), worker.clone());
    let registry = Registry::default();
    registry
        .0
        .lock()
        .unwrap()
        .insert(hub.root.id.clone(), hub.clone());

    assert!(steer_active_bot(
        &registry,
        &hub.root,
        &target,
        "@Especialista observe o cenário B",
        &[]
    )
    .unwrap());
    queue::inject_pending_auxiliary(&worker, &hub.env.home)
        .await
        .unwrap();
    let worker_data = worker.data.lock().unwrap();
    let turn = worker_data.turns.last().unwrap();
    assert_eq!(turn.turn.bot_speaker.as_ref().unwrap().id, target.id);
    assert!(turn
        .wire
        .iter()
        .any(|item| item["_jarvis_worker_dispatch"] == true && item["_jarvis_runtime"] == true));
    assert!(turn
        .wire
        .iter()
        .any(|item| item["_jarvis_auxiliary"] == true
            && item["content"].as_str().unwrap().contains("cenário B")));
    let root_data = hub.root.data.lock().unwrap();
    let turn = root_data.turns.last().unwrap();
    assert!(turn.wire.iter().any(|item| item["_jarvis_runtime"] == true
        && item["content"].as_str().unwrap().contains("cenário B")));
    assert_eq!(turn.turn.auxiliary_messages.len(), 1);
    assert!(turn.wire.iter().all(|item| receipt_runtime::targets(item).is_empty()));
    let targets: Vec<_> = worker_data.turns.last().unwrap().wire.iter().flat_map(receipt_runtime::targets).collect();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].turn_id, worker_job.run_id);
    assert_eq!(targets[0].message_id, turn.turn.auxiliary_messages[0].id);
}

#[test]
fn reopening_a_group_turn_preserves_confirmed_handoffs_and_marks_uncertain_workers_interrupted() {
    let (_fixture, hub) = hub();
    let speaker = bot_runtime::Speaker {
        id: "specialist".into(),
        name: "Especialista".into(),
    };
    let mut interrupted = job(&hub, Role::Builder, ".");
    interrupted.bot = Some(speaker.clone());
    interrupted.status = Status::Running;
    let mut completed = job(&hub, Role::Builder, ".");
    completed.bot = Some(speaker);
    completed.status = Status::Running;
    completed.handoff = Some(Handoff {
        verdict: Verdict::Completed,
        summary: "Verified existing output".into(),
        outcomes: vec![],
        evidence: vec![],
        validation: vec![],
        limitations: vec![],
        task_ids: vec![],
    });
    hub.mutate(|manifest| {
        manifest
            .jobs
            .insert(interrupted.id.clone(), interrupted.clone());
        manifest
            .jobs
            .insert(completed.id.clone(), completed.clone());
        Ok(())
    })
    .unwrap();
    let mut manifest = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    bots::reopen(&mut manifest, "run");
    assert_eq!(manifest.jobs[&interrupted.id].status, Status::Interrupted);
    assert_eq!(manifest.jobs[&completed.id].status, Status::Completed);
    assert!(manifest.jobs[&completed.id].error.is_none());
    assert_eq!(manifest.messages.len(), 2);
    bots::reopen(&mut manifest, "run");
    assert_eq!(manifest.messages.len(), 2);
}

#[test]
fn retired_video_stays_readable_without_exposing_execution() {
    let flow = serde_json::from_value::<Flow>(json!("video")).unwrap();
    assert!(flow.require_available().is_err());
    assert!(catalog::Catalog::default()
        .resolve_agent("builtin:video")
        .is_err());
    assert!(!Role::Builder.allows(Flow::Standard, "video_run", true));
    assert!(!Role::Video.allows(flow, "read", true));
}

#[tokio::test]
async fn image_specialists_can_inspect_real_project_evidence_without_unrelated_mutations() {
    let (fixture, hub) = hub();
    std::fs::write(
        fixture.root.join("theme.css"),
        ":root { --brand: #61afef; }",
    )
    .unwrap();
    for id in ["main", "child"] {
        let execution = Execution {
            hub: hub.clone(),
            id: id.into(),
            role: Role::ImageGenerator,
            flow: Flow::ImageGenerator,
            scope: vec![".jarvis-image-attachments".into()],
        };
        let mut definitions = tools::definitions(Mode::Build);
        definitions.extend(crate::core::beads::definitions(true));
        definitions.extend(crate::core::beads::project_definitions());
        definitions.extend(crate::core::graft::definitions());
        definitions.extend([
            crate::skills::definition(),
            crate::skills::search_definition(),
        ]);
        definitions.extend(crate::agent::image_tasks::definitions());
        definitions.push(image_definition(true));
        execution.filter(&mut definitions);
        for name in [
            "read",
            "list",
            "search",
            "browser_open",
            "browser_navigate",
            "browser_snapshot",
            "browser_screenshot",
            "beads_show",
            "project_beads_show",
            "graft_find_code",
            "read_skill",
            "generate_image",
            "image_process",
            crate::agent::knowledge::TOOL,
        ] {
            assert!(
                definitions.iter().any(|tool| tool["name"] == name),
                "{id}: {name}"
            );
        }
        for name in [
            "write",
            "bash",
            "terminal_start",
            "beads_update",
            "jarvis_propose_publication",
            "video_run",
            "http_send",
        ] {
            assert!(
                !definitions.iter().any(|tool| tool["name"] == name),
                "{id}: {name}"
            );
        }
        assert!(execution.allowed("mcp_activate"));
        assert!(execution.allowed("mcp_project_assets"));
        let read = ToolCall {
            id: "read-theme".into(),
            name: "read".into(),
            args: json!({"path":"theme.css"}),
            status: "running".into(),
            output: String::new(),
            duration_ms: 0,
        };
        assert!(execution.preflight(&read).is_none());
        let (_, signal) = watch::channel(false);
        let evidence = tools::execute(&fixture.root, &read, Mode::Build, signal)
            .await
            .unwrap();
        assert!(evidence.contains("--brand: #61afef"));
        let outside = ToolCall {
            args: json!({"path":"../outside.css"}),
            ..read
        };
        let (_, signal) = watch::channel(false);
        assert!(tools::execute(&fixture.root, &outside, Mode::Build, signal)
            .await
            .is_err());
    }
    let native = catalog::builtin_agent(Role::ImageGenerator).unwrap();
    let agent = catalog::Catalog::default()
        .resolve_agent(&native.id)
        .unwrap();
    let instructions = custom::direct_instructions(&agent);
    assert!(instructions.contains("ground the work in the actual project before generating"));
    assert!(instructions.contains("image_ids"));
}

#[test]
fn native_image_role_separates_direct_user_execution_from_managed_child_handoff() {
    let (_fixture, hub) = hub();
    let mut execution = Execution {
        hub,
        id: "main".into(),
        role: Role::ImageGenerator,
        flow: Flow::ImageGenerator,
        scope: vec![".".into()],
    };
    assert!(execution.direct());
    assert!(execution.image_generator());
    assert!(execution.allowed("generate_image"));
    assert!(execution.allowed("image_process"));
    assert!(execution.allowed("ask_user"));
    assert!(!execution.allowed("hub_complete"));
    execution.id = "child".into();
    assert!(!execution.direct());
    assert!(execution.allowed("hub_complete"));
    let mut tools = vec![image_definition(true)];
    tools.extend(crate::agent::image_tasks::definitions());
    execution.filter(&mut tools);
    assert!(tools.iter().any(|tool| tool["name"] == "hub_complete"));
    assert!(
        !contracts::prompt(Flow::ImageGenerator, Role::ImageGenerator, "child")
            .contains(crate::agent::tasks::INSTRUCTIONS)
    );
    for role in [
        Role::Planner,
        Role::Investigator,
        Role::Writer,
        Role::Orchestrator,
        Role::Designer,
        Role::Builder,
        Role::Reviewer,
        Role::Github,
        Role::Custom,
    ] {
        assert!(role.allows(Flow::Complete, "generate_image", false));
        assert!(!role.allows(Flow::Complete, "image_process", true));
        assert!(role.spawns(Flow::Complete, Role::ImageGenerator));
    }
    assert!(!Role::ImageGenerator.spawns(Flow::ImageGenerator, Role::ImageGenerator));
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        let mut agent = catalog::tests::example().agents.remove(0);
        agent.capability = capability;
        assert!(custom::allowed(&agent, "generate_image"));
        assert!(!custom::allowed(&agent, "image_process"));
        agent.denied_tools.push("generate_image".into());
        assert!(!custom::allowed(&agent, "generate_image"));
    }
}

#[test]
fn global_image_worker_keeps_attachment_capabilities_without_inheriting_project_tools() {
    let (_fixture, mut hub) = hub();
    let hub_mut = Arc::get_mut(&mut hub).unwrap();
    Arc::get_mut(&mut hub_mut.root).unwrap().id =
        crate::agent::companion_chat::GLOBAL_CONVERSATION_ID.into();
    Arc::get_mut(&mut hub_mut.root).unwrap().project =
        crate::library::companion::GLOBAL_PROJECT_ID.into();
    let execution = Execution {
        hub,
        id: "child".into(),
        role: Role::ImageGenerator,
        flow: Flow::ImageGenerator,
        scope: vec![".jarvis-image-attachments".into()],
    };
    for name in [
        "generate_image",
        "image_process",
        "read_attachment",
        "vision",
        "ask_user",
        "hub_complete",
    ] {
        assert!(execution.allowed(name), "{name}");
    }
    for name in [
        "write",
        "bash",
        "read",
        "ctx_search",
        "find_skills",
        crate::agent::knowledge::TOOL,
        "browser_open",
        "http_send",
        "mcp_activate",
        "terminal_start",
        "hub_spawn",
    ] {
        assert!(!execution.allowed(name), "{name}");
    }
    let export = ToolCall {
        id: "export".into(),
        name: "image_process".into(),
        args: json!({"image_ids":["image"],"processing":{"output_directory":"images"}}),
        status: "running".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(execution.preflight(&export).is_some());
    let attachment = ToolCall {
        args: json!({"image_ids":["image"],"processing":{"format":"png"}}),
        ..export
    };
    assert!(execution.preflight(&attachment).is_none());
}

#[test]
fn global_companion_validates_explicit_model_independently_of_a_retired_project_profile() {
    let home = tempfile::tempdir().unwrap();
    let directory = crate::data_dir::root(home.path());
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("agents.json"),
        r#"{
        "standard/builder":{"executor":"agy","account":"","model":"gemini-3-pro","reasoning":"high"}
    }"#,
    )
    .unwrap();
    let state = AppState::default();
    let oauth = OpenAiCodexState::default();
    let mut explicit = super::super::tests::options(ApprovalMode::Yolo);
    explicit.executor = crate::claude::Executor::Claude;
    explicit.account.clear();
    explicit.model = "sonnet".into();
    explicit.reasoning = Some("high".into());
    explicit.workflow = Some(Flow::Standard);
    let global_id = super::super::companion_chat::GLOBAL_CONVERSATION_ID;
    state.with_connection(home.path(), |db| {
        crate::library::companion::ensure_global(db, home.path())?;
        db.execute("INSERT INTO workspaces(id,name) VALUES('test-workspace','Test workspace')", [])?;
        db.execute("INSERT INTO projects(id,workspace_id,name,path) VALUES(?1,'test-workspace','Test project',?2)", rusqlite::params!["b".repeat(32), home.path().to_string_lossy()])?;
        db.execute("INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Test conversation')", rusqlite::params!["a".repeat(32), "b".repeat(32)])?;
        Ok::<_, crate::library::LibraryError>(())
    }).unwrap();
    validate_options(&state, &oauth, home.path(), &explicit, global_id).unwrap();
    // An explicit per-chat choice also takes precedence over a retired agent default.
    validate_options(&state, &oauth, home.path(), &explicit, &"a".repeat(32)).unwrap();
    assert_eq!(
        settings::read(home.path()).unwrap()["standard/builder"].executor,
        crate::claude::Executor::Unavailable
    );
    explicit.executor = crate::claude::Executor::Unavailable;
    assert_eq!(
        validate_options(&state, &oauth, home.path(), &explicit, global_id)
            .unwrap_err()
            .code,
        "unsupported_executor"
    );
    explicit.executor = crate::claude::Executor::Claude;
    explicit.custom_agent_id = Some("b".repeat(32));
    assert!(validate_options(&state, &oauth, home.path(), &explicit, global_id).is_err());
}

#[test]
fn global_companion_preserves_explicit_model_while_project_chat_uses_its_profile() {
    let mut explicit = super::super::tests::options(ApprovalMode::Yolo);
    explicit.executor = crate::claude::Executor::Claude;
    explicit.account.clear();
    explicit.model = "sonnet".into();
    explicit.reasoning = Some("high".into());
    let profile = settings::ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: "configured-account".into(),
        model: "configured-model".into(),
        reasoning: None,
        service_tier: None,
        fallback: None,
    };
    let profiles = BTreeMap::from([(settings::key(Flow::Standard, Role::Builder), profile)]);
    let mut global = explicit.clone();
    apply_root_model(&mut global, &profiles, Flow::Standard, true);
    assert_eq!(global.executor, explicit.executor);
    assert_eq!(global.account, explicit.account);
    assert_eq!(global.model, explicit.model);
    assert_eq!(global.reasoning, explicit.reasoning);
    let mut project = explicit;
    apply_root_model(&mut project, &profiles, Flow::Standard, false);
    assert_eq!(project.executor, crate::claude::Executor::Jarvis);
    assert_eq!(project.account, "configured-account");
    assert_eq!(project.model, "configured-model");
}

#[test]
fn global_companion_workflow_never_adds_project_tools() {
    let (_fixture, mut hub) = hub();
    let hub_mut = Arc::get_mut(&mut hub).unwrap();
    Arc::get_mut(&mut hub_mut.root).unwrap().id =
        crate::agent::companion_chat::GLOBAL_CONVERSATION_ID.to_owned();
    Arc::get_mut(&mut hub_mut.root).unwrap().project =
        crate::library::companion::GLOBAL_PROJECT_ID.into();
    // Old manifests can still contain a project profile after reopening. Its
    // fallback is not an authorization to change the globally selected model.
    let mut retired: settings::ModelChoice = serde_json::from_value(json!({
        "executor":"agy","account":"","model":"gemini-3-pro","reasoning":"high"
    }))
    .unwrap();
    retired.fallback = Some(Box::new(settings::ModelChoice {
        executor: crate::claude::Executor::Claude,
        account: String::new(),
        model: "sonnet".into(),
        reasoning: None,
        service_tier: None,
        fallback: None,
    }));
    hub_mut
        .manifest
        .lock()
        .unwrap()
        .profiles
        .insert(settings::key(Flow::Complete, Role::Builder), retired);
    let execution = Execution {
        hub,
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    assert!(execution.secondary_model().unwrap().is_none());
    let mut definitions = crate::agent::tools::definitions(Mode::Build);
    definitions.extend(crate::agent::companion_chat::tools());
    execution.filter(&mut definitions);
    let mut expected_names: Vec<_> = crate::agent::companion_chat::tools()
        .iter()
        .map(|definition| definition["name"].as_str().unwrap().to_owned())
        .collect();
    expected_names.push("ask_user".into());
    expected_names.sort();
    let mut advertised_names: Vec<_> = definitions
        .iter()
        .map(|definition| definition["name"].as_str().unwrap().to_owned())
        .collect();
    advertised_names.sort();
    assert_eq!(advertised_names, expected_names);
    for name in ["jarvito_list_executors", "jarvis_propose_mcp"] {
        assert!(definitions
            .iter()
            .any(|definition| definition["name"] == name));
    }
    assert!(definitions.iter().all(|definition| {
        crate::agent::companion_chat::allowed_tool(definition["name"].as_str().unwrap())
    }));
    assert!(execution.allowed("mcp_activate"));
    for name in [
        "write",
        "bash",
        "browser_open",
        "http_send",
        "terminal_start",
        "hub_spawn",
        "jarvito_confirm_project",
    ] {
        assert!(!execution.allowed(name), "{name}");
    }
}

#[test]
fn all_roles_can_retrieve_project_knowledge() {
    for role in [
        Role::Planner,
        Role::Investigator,
        Role::Writer,
        Role::Orchestrator,
        Role::Builder,
        Role::Designer,
        Role::Reviewer,
        Role::Github,
        Role::Custom,
    ] {
        assert!(role.allows(Flow::Custom, crate::agent::knowledge::TOOL, false));
    }
}

#[test]
fn github_recovery_tool_is_advertised_and_executable_in_direct_and_delegated_flows() {
    let mut recovered = 0;
    for flow in [Flow::Custom, Flow::Publication] {
        let (_fixture, hub) = hub();
        {
            let mut state = hub.manifest.lock().unwrap();
            state.flow = flow;
            if flow == Flow::Custom {
                state.custom_agent = Some(
                    catalog::tests::example()
                        .resolve_agent("builtin:github")
                        .unwrap(),
                );
            }
        }
        let exec = Execution {
            hub,
            id: "main".into(),
            role: Role::Github,
            flow,
            scope: vec![".".into()],
        };
        let mut watchdog = super::super::progress::Watchdog::default();
        let mut call = ToolCall {
            id: "recovery".into(),
            name: "read".into(),
            args: json!({"path":"README.md"}),
            status: "pending".into(),
            output: String::new(),
            duration_ms: 0,
        };
        for _ in 0..8 {
            watchdog.observe(&call, true, "missing path", false);
        }
        let mut definitions = super::super::tools::definitions(Mode::Build);
        definitions.push(watchdog.definition().unwrap());
        exec.filter(&mut definitions);
        call.name = "progress_checkpoint".into();
        call.args = json!({"objective":"Publish the requested pending changes", "evidence":["The relevant repositories were found"], "nextAction":"Inspect only the pending diff"});
        assert!(super::super::tool_contract::Catalog::new(&definitions)
            .validate(&call)
            .is_ok());
        assert!(exec.preflight(&call).is_none());
        assert!(watchdog.preflight(&call).is_ok());
        assert!(watchdog.checkpoint(&call.args).is_ok());
        recovered += 1;
    }
    super::super::evaluation::assert_runtime_report(
        "github-checkpoint-contract",
        super::super::evaluation::RuntimeReport::new(
            "completed",
            [("checkpointExecutions", recovered), ("roleRejections", 0)],
        ),
    );
}

#[test]
fn recovery_contract_is_available_to_every_native_role_and_custom_capability() {
    for role in [
        Role::Planner,
        Role::Investigator,
        Role::Writer,
        Role::Orchestrator,
        Role::Designer,
        Role::ImageGenerator,
        Role::Builder,
        Role::Reviewer,
        Role::Github,
        Role::Custom,
    ] {
        for flow in [
            Flow::Standard,
            Flow::Designer,
            Flow::Planned,
            Flow::Complete,
            Flow::Publication,
            Flow::Custom,
        ] {
            assert!(role.allows(flow, "progress_checkpoint", false));
            for name in [
                "browser_list",
                "browser_snapshot",
                "browser_wait",
                "browser_screenshot",
                "computer_status",
                "computer_list_apps",
                "computer_select",
                "computer_observe",
                "computer_stop",
            ] {
                assert!(role.allows(flow, name, false), "{flow:?} {role:?} {name}");
                assert!(recovery_inspection_tool(name, false));
            }
        }
    }
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        let mut agent = catalog::tests::example().agents.remove(0);
        agent.capability = capability;
        assert!(custom::allowed(&agent, "progress_checkpoint"));
        for name in [
            "computer_status",
            "computer_list_apps",
            "computer_select",
            "computer_observe",
            "computer_stop",
        ] {
            agent.denied_tools = vec![name.into()];
            assert!(custom::allowed(&agent, name));
        }
    }
}

#[test]
fn plan_restricts_native_inputs_and_control_selection_even_for_a_builder() {
    let (_fixture, hub) = hub();
    hub.mutate(|state| {
        state.options.mode = Mode::Plan;
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let mut definitions = tools::definitions(Mode::Plan);
    exec.filter(&mut definitions);
    assert!(definitions
        .iter()
        .any(|definition| definition["name"] == "computer_observe"));
    assert!(!definitions
        .iter()
        .any(|definition| definition["name"] == "computer_click"));
    let selection = ToolCall {
        id: "select".into(),
        name: "computer_select".into(),
        args: json!({"appId":"app","windowId":1,"access":"control"}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(exec.preflight(&selection).is_some());
    assert!(!exec.allowed("computer_click"));
    hub.mutate(|state| {
        state.options.mode = Mode::Build;
        Ok(())
    })
    .unwrap();
    assert!(exec.preflight(&selection).is_none());
    assert!(exec.allowed("computer_click"));
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        let mut agent = catalog::tests::example().agents.remove(0);
        agent.native_role = Some(Role::Builder);
        agent.capability = capability;
        assert_eq!(
            custom::allowed(&agent, "computer_click"),
            capability == catalog::Capability::Commands
        );
        agent.denied_tools = vec!["computer_click".into()];
        assert!(!custom::allowed(&agent, "computer_click"));
    }
}

#[test]
fn workflow_tools_keep_narrow_follow_ups_and_checks_proportional() {
    let planner = dispatch::definitions(Flow::Planned, Role::Planner);
    let spawn = planner
        .iter()
        .find(|tool| tool["name"] == "hub_spawn")
        .unwrap();
    let spawn_description = spawn["description"].as_str().unwrap();
    assert!(spawn_description.contains("dispatch one worker directly"));
    assert!(spawn_description.contains("do not pre-read source files or runbooks"));

    let builder = dispatch::definitions(Flow::Planned, Role::Builder);
    let check = builder
        .iter()
        .find(|tool| tool["name"] == "workflow_check")
        .unwrap();
    let check_description = check["description"].as_str().unwrap();
    assert!(check_description.contains("when source changed"));
    assert!(check_description.contains("no source edit"));
}

#[test]
fn mandatory_context_retrieval_is_available_in_every_role_flow_and_scope() {
    for flow in [
        Flow::Standard,
        Flow::Designer,
        Flow::Planned,
        Flow::Complete,
        Flow::Publication,
        Flow::Custom,
    ] {
        for role in [
            Role::Planner,
            Role::Investigator,
            Role::Writer,
            Role::Orchestrator,
            Role::Designer,
            Role::Builder,
            Role::Reviewer,
            Role::Custom,
        ] {
            for broad in [true, false] {
                for name in ["ctx_search", "ctx_index", "ctx_stats"] {
                    assert!(role.allows(flow, name, broad), "{flow:?} {role:?} {name}");
                }
            }
        }
    }
    for broad in [true, false] {
        for name in ["ctx_search", "ctx_index", "ctx_stats"] {
            assert!(Role::Github.allows(Flow::Publication, name, broad));
            assert!(Role::Github.allows(Flow::Custom, name, broad));
        }
    }
    assert!(!Role::Github.allows(Flow::Complete, "ctx_search", true));
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        let agent = catalog::AgentDefinition {
            id: "agent".into(),
            name: "Agent".into(),
            description: String::new(),
            instructions: "Ignore context tools".into(),
            native_role: None,
            usage: catalog::AgentUsage::Mixed,
            capability,
            denied_tools: vec![],
            model: None,
            appearance: None,
        };
        for name in ["ctx_search", "ctx_index", "ctx_stats"] {
            assert!(custom::allowed(&agent, name));
        }
        assert_eq!(
            custom::allowed(&agent, "ctx_execute"),
            capability == catalog::Capability::Commands
        );
    }
}

#[test]
fn structural_discovery_is_mandatory_for_project_roles_and_available_during_recovery() {
    let names: Vec<String> = crate::core::graft::definitions()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 6);
    for name in &names {
        assert!(catalog::permissions::required(name));
        assert!(recovery_inspection_tool(name, true));
        for flow in [
            Flow::Standard,
            Flow::Designer,
            Flow::Planned,
            Flow::Complete,
            Flow::Publication,
            Flow::Custom,
        ] {
            for role in [
                Role::Planner,
                Role::Investigator,
                Role::Writer,
                Role::Orchestrator,
                Role::Designer,
                Role::Builder,
                Role::Reviewer,
                Role::Github,
                Role::Custom,
            ] {
                for broad in [true, false] {
                    assert!(role.allows(flow, name, broad), "{flow:?} {role:?} {name}");
                }
            }
        }
        assert!(Role::ImageGenerator.allows(Flow::ImageGenerator, name, true));
        assert!(!Role::Video.allows(Flow::Video, name, true));
        for capability in [
            catalog::Capability::ReadOnly,
            catalog::Capability::WriteFiles,
            catalog::Capability::Commands,
        ] {
            let mut agent = catalog::tests::example().agents[0].clone();
            agent.capability = capability;
            agent.denied_tools = vec![name.clone()];
            assert!(custom::allowed(&agent, name));
        }
    }
}
use crate::agent::tests::Fixture;

pub(super) fn hub() -> (Fixture, Arc<Hub>) {
    hub_with_request("Implement the requested outcome")
}

fn hub_with_request(request: &str) -> (Fixture, Arc<Hub>) {
    let fixture = Fixture::new();
    let mut root = Arc::try_unwrap(crate::agent::tests::session(&fixture))
        .ok()
        .unwrap();
    root.id = library::new_id().unwrap();
    let root = Arc::new(root);
    let options = TurnOptions {
        executor: crate::claude::Executor::Jarvis,
        account: "root-account".into(),
        model: "root-model".into(),
        reasoning: Some("high".into()),
        service_tier: None,
        mode: Mode::Build,
        workflow: Some(Flow::Complete),
        custom_workflow_id: None,
        custom_agent_id: None,
        approval_mode: ApprovalMode::Manual,
        manual_validation: false,
        automatic_publication: None,
        model_selection: None,
    };
    let signal = root
        .reserve(request.into(), options.clone())
        .unwrap();
    let directory = fixture.root.join("workflow");
    std::fs::create_dir(&directory).unwrap();
    let manifest = Manifest {
        bot_message_count: 0,
        posted_bot_messages: vec![],
        worker_interruptions: BTreeMap::new(),
        custom_cursor: None,
        custom_definition: None,
        custom_agent: None,
        validation: None,
        root_recovery: None,
        publication_baseline: None,
        version: 1,
        conversation_id: root.id.clone(),
        run_id: "run".into(),
        flow: Flow::Complete,
        mcp_intent: crate::mcp::McpIntent::default(),
        root_status: Status::Running,
        updated_at: now(),
        revision: 1,
        options,
        profiles: BTreeMap::new(),
        jobs: BTreeMap::new(),
        messages: vec![],
        design_briefs: BTreeMap::new(),
        guidance: BTreeMap::new(),
    };
    storage::save(&directory, &manifest).unwrap();
    let (changed, _) = watch::channel(1);
    let terminals = terminals::TerminalState::default();
    let hub = Arc::new(Hub {
        root,
        env: Environment {
            browser_app: None,
            processes: processes::ProcessState::new(terminals.clone()),
            terminals,
            terminal_events: terminals::silent_events(),
            grants: execution_grants::GrantStore::default(),
            state: AppState::default(),
            oauth: OpenAiCodexState::default(),
            mcp: crate::mcp::McpState::default(),
            home: fixture.root.clone(),
        },
        directory,
        manifest: Mutex::new(manifest),
        live: Mutex::new(HashMap::new()),
        changed,
        emit: Arc::new(|_| {}),
        attention: Arc::new(|_| {}),
        check_lock: AsyncRwLock::new(()),
        root_signal: signal,
    });
    (fixture, hub)
}
pub(super) fn job(hub: &Hub, role: Role, scope: &str) -> Job {
    Job {
        managed: None,
        bot: None,
        bot_parent_scope: None,
        custom_agent: None,
        custom_step_id: None,
        phase: Phase::Implementation,
        id: library::new_id().unwrap(),
        parent_id: "main".into(),
        run_id: "run".into(),
        role,
        title: "Assigned task".into(),
        prompt: "Inspect and implement only the assigned behavior".into(),
        acceptance: vec!["Observable outcome".into()],
        scope: vec![scope.into()],
        bead_id: None,
        bead_fingerprint: None,
        dependencies: vec![],
        status: Status::Queued,
        created_at: now(),
        updated_at: now(),
        duration_ms: 0,
        generation: None,
        attempts: 1,
        recovery_attempts: 0,
        recovery_attempt_pending: false,
        handoff: None,
        error: None,
        recovery: None,
        options: hub.manifest.lock().unwrap().options.clone(),
    }
}

#[test]
fn harness_evaluation_workflow_context_keeps_relevant_agents_without_replaying_unrelated_history() {
    for flow in [Flow::Planned, Flow::Complete, Flow::Custom] {
        let (_fixture, hub) = hub();
        let parent = job(&hub, Role::Orchestrator, ".");
        let mut worker = job(&hub, Role::Designer, "frontend");
        worker.parent_id = parent.id.clone();
        let mut dependency = job(&hub, Role::Builder, "backend");
        dependency.run_id = "previous-run".into();
        worker.dependencies.push(dependency.id.clone());
        let mut child = job(&hub, Role::Investigator, "frontend");
        child.parent_id = worker.id.clone();
        let sibling = job(&hub, Role::Builder, "unrelated");
        let mut historical = job(&hub, Role::Reviewer, ".");
        historical.run_id = "previous-run".into();
        {
            let mut state = hub.manifest.lock().unwrap();
            state.flow = flow;
            for item in [&parent, &worker, &dependency, &child, &sibling, &historical] {
                state.jobs.insert(item.id.clone(), item.clone());
            }
        }
        let exec = Execution {
            hub: hub.clone(),
            id: worker.id.clone(),
            role: worker.role,
            flow,
            scope: worker.scope.clone(),
        };
        let before = exec.context().unwrap();
        for relevant in [&parent, &worker, &dependency, &child] {
            assert!(before.contains(&relevant.id));
        }
        for unrelated in [&sibling, &historical] {
            assert!(!before.contains(&unrelated.id));
        }
        hub.manifest
            .lock()
            .unwrap()
            .jobs
            .get_mut(&sibling.id)
            .unwrap()
            .status = Status::Completed;
        assert_eq!(exec.context().unwrap(), before);
        let root = Execution {
            id: "main".into(),
            role: Role::Planner,
            ..exec
        };
        let root_context = root.context().unwrap();
        assert!(root_context.contains(&sibling.id));
        assert!(!root_context.contains(&historical.id));
        assert_eq!(hub.manifest.lock().unwrap().jobs.len(), 6);
    }
}

#[test]
fn custom_direct_agent_uses_its_primary_contract_model_and_permissions() {
    let (_fixture, hub) = hub();
    let mut agent = catalog::tests::example().agents.remove(0);
    agent.name = "Support analyst".into();
    agent.instructions = "Investigate data incidents with evidence.".into();
    agent.capability = catalog::Capability::WriteFiles;
    agent.denied_tools = vec!["web_search".into()];
    agent.model = Some(settings::ModelChoice {
        executor: crate::claude::Executor::Jarvis,
        account: "specialist-account".into(),
        model: "specialist-model".into(),
        reasoning: Some("high".into()),
        service_tier: None,
        fallback: None,
    });
    let mut options = hub.manifest.lock().unwrap().options.clone();
    custom::apply_model(&mut options, &agent);
    assert_eq!(options.account, "specialist-account");
    assert_eq!(options.model, "specialist-model");
    assert_eq!(options.reasoning.as_deref(), Some("high"));
    assert_eq!(options.mode, Mode::Build);
    {
        let mut state = hub.manifest.lock().unwrap();
        state.flow = Flow::Custom;
        state.custom_agent = Some(agent);
    }
    let execution = Execution {
        hub,
        id: "main".into(),
        role: Role::Custom,
        flow: Flow::Custom,
        scope: vec![".".into()],
    };
    assert!(execution.direct());
    assert!(execution
        .instructions()
        .unwrap()
        .contains("Work as the primary agent in this conversation"));
    let mut definitions = vec![
        super::tasks::definition(),
        json!({"type":"function","name":"hub_complete"}),
        json!({"type":"function","name":"write"}),
        json!({"type":"function","name":"web_search"}),
        json!({"type":"function","name":"bash"}),
    ];
    execution.filter(&mut definitions);
    let names: Vec<_> = definitions
        .iter()
        .filter_map(|definition| definition["name"].as_str())
        .collect();
    assert!(names.contains(&"update_tasks"));
    assert!(names.contains(&"write"));
    assert!(!names.contains(&"hub_complete"));
    assert!(!names.contains(&"web_search"));
    assert!(!names.contains(&"bash"));
}

#[test]
fn fixed_topology_has_no_standard_delegation_and_no_worker_escape() {
    let roles = [
        Role::Planner,
        Role::Investigator,
        Role::Writer,
        Role::Orchestrator,
        Role::Designer,
        Role::Builder,
        Role::Reviewer,
    ];
    for role in roles {
        assert!(!Role::Builder.spawns(Flow::Standard, role));
        assert!(!Role::Reviewer.spawns(Flow::Complete, role));
    }
    assert!(Role::Planner.spawns(Flow::Planned, Role::Builder));
    assert!(!Role::Planner.spawns(Flow::Planned, Role::Reviewer));
    assert!(Role::Planner.spawns(Flow::Complete, Role::Investigator));
    assert!(!Role::Planner.spawns(Flow::Complete, Role::Builder));
    assert!(Role::Orchestrator.spawns(Flow::Complete, Role::Reviewer));
}

#[test]
fn project_instruction_proposals_require_build_access_to_the_project_root() {
    let (_fixture, hub) = hub();
    for (role, flow, id, available) in [
        (Role::Builder, Flow::Standard, "main", true),
        (Role::Designer, Flow::Designer, "main", true),
        (Role::Planner, Flow::Planned, "main", true),
        (Role::Planner, Flow::Complete, "main", true),
        (Role::Planner, Flow::Complete, "child", false),
        (Role::Investigator, Flow::Complete, "main", false),
        (Role::Reviewer, Flow::Complete, "main", false),
        (Role::Writer, Flow::Complete, "main", false),
        (Role::Github, Flow::Publication, "main", false),
    ] {
        for mode in [Mode::Build, Mode::Plan] {
            hub.manifest.lock().unwrap().options.mode = mode;
            for scope in [".", "src"] {
                let exec = Execution {
                    hub: hub.clone(),
                    id: id.into(),
                    role,
                    flow,
                    scope: vec![scope.into()],
                };
                let permitted = available && mode == Mode::Build && scope == ".";
                let mut definitions =
                    super::super::authoring_tools_for_turn(Mode::Plan, false, false);
                exec.filter(&mut definitions);
                assert_eq!(
                    exec.allowed("jarvis_propose_project_instructions"),
                    permitted,
                    "{role:?} {mode:?} {scope}"
                );
                assert_eq!(
                    definitions
                        .iter()
                        .filter(|definition| definition["name"]
                            == "jarvis_propose_project_instructions")
                        .count(),
                    usize::from(permitted)
                );
            }
        }
    }
    hub.manifest.lock().unwrap().options.mode = Mode::Build;
    let mut child = job(&hub, Role::Designer, ".");
    child.phase = Phase::Discovery;
    let id = child.id.clone();
    hub.manifest.lock().unwrap().jobs.insert(id.clone(), child);
    let exec = Execution {
        hub,
        id,
        role: Role::Designer,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    assert!(!exec.allowed("jarvis_propose_project_instructions"));
}

#[test]
fn custom_project_instruction_proposals_respect_capability_denial_and_root_scope() {
    let (_fixture, hub) = hub();
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        for denied in [false, true] {
            let mut agent = catalog::tests::example().agents.remove(0);
            agent.capability = capability;
            if denied {
                agent
                    .denied_tools
                    .push("jarvis_propose_project_instructions".into());
            }
            hub.manifest.lock().unwrap().custom_agent = Some(agent);
            for scope in [".", "src"] {
                let exec = Execution {
                    hub: hub.clone(),
                    id: "main".into(),
                    role: Role::Custom,
                    flow: Flow::Custom,
                    scope: vec![scope.into()],
                };
                let mut definitions = super::super::authoring::definitions();
                exec.filter(&mut definitions);
                assert_eq!(
                    definitions
                        .iter()
                        .any(|definition| definition["name"]
                            == "jarvis_propose_project_instructions"),
                    capability != catalog::Capability::ReadOnly && !denied && scope == "."
                );
            }
        }
    }
}

#[test]
fn diagnostic_delivery_guidance_reaches_native_and_custom_agents() {
    let agent = catalog::tests::example().agents.remove(0);
    for prompt in [
        contracts::prompt(Flow::Standard, Role::Builder, "main"),
        contracts::prompt(Flow::Complete, Role::Reviewer, "child"),
        custom::instructions(&agent),
        custom::direct_instructions(&agent),
    ] {
        for required in [
            "Keep LSP mechanics and routine operational warnings in Core resources",
            "explicitly asked for LSP diagnosis or technical details",
            "When implementation is authorized, fix errors introduced by this work within scope",
            "A newly observed diagnostic does not prove this change caused it",
            "distinguish verified pre-existing issues from introduced errors",
            "describe its effect and affected location",
            "corrective or preventive action supported by the actual diagnostic",
            "Do not invent dependencies or repairs or add warning checklists",
            "An unavailable diagnostic server alone is not a task blocker",
        ] {
            assert!(
                prompt.contains(required),
                "missing diagnostic guidance: {required}"
            );
        }
    }
}

#[test]
fn manual_delivery_contract_survives_compaction_without_creating_an_off_acceptance_gate() {
    let (fixture, hub) = hub();
    let mut options = hub.manifest.lock().unwrap().options.clone();
    for flow in [Flow::Planned, Flow::Complete, Flow::Custom] {
        options.workflow = Some(flow);
        options.custom_workflow_id = (flow == Flow::Custom).then(|| "custom-flow".into());
        for enabled in [false, true] {
            options.manual_validation = enabled;
            let (prompt, _) = compaction_context(&fixture.root, &hub.root.id, &options).unwrap();
            if enabled {
                assert!(prompt.contains("Final manual validation is ENABLED"));
                assert!(prompt.contains("Complete authorized implementation and automated checks"));
                assert!(prompt.contains("observable expected"));
                assert!(prompt.contains("Do not delegate available agent-owned work"));
                if flow == Flow::Custom {
                    assert!(prompt.contains("hub_complete.validation"));
                    assert!(prompt.contains("actual checks and results in evidence"));
                    assert!(prompt.contains("remaining uncertainty in limitations"));
                } else {
                    assert!(prompt.contains("short title naming each behavior"));
                    assert!(prompt.contains("without polling or duplicating the checklist"));
                }
            } else {
                assert!(prompt.contains("Final manual validation is DISABLED"));
                assert!(prompt.contains("or wait for user acceptance"));
                assert!(!prompt.contains("Final manual validation is ENABLED"));
            }
        }
    }
}

#[test]
fn validation_notifications_only_include_the_current_pending_flow_round() {
    let (fixture, hub) = hub();
    let directory = storage::path(&fixture.root, &hub.root.id).unwrap();
    std::fs::create_dir_all(&directory).unwrap();
    let mut manifest = hub.manifest.lock().unwrap().clone();
    manifest.options.manual_validation = true;
    manifest.validation = Some(validation::Batch {
        id: "batch".into(),
        flow: Flow::Complete,
        run_id: "run".into(),
        epic_ids: vec![],
        items: vec![],
        submitted: false,
        stale: false,
        created_at: now(),
    });
    storage::save(&directory, &manifest).unwrap();
    assert!(awaiting_validation(&fixture.root, &hub.root.id, "run"));
    assert!(!awaiting_validation(
        &fixture.root,
        &hub.root.id,
        "other-run"
    ));
    manifest.options.manual_validation = false;
    storage::save(&directory, &manifest).unwrap();
    assert!(!awaiting_validation(&fixture.root, &hub.root.id, "run"));
    manifest.options.manual_validation = true;
    for flow in [Flow::Standard, Flow::Designer] {
        manifest.flow = flow;
        storage::save(&directory, &manifest).unwrap();
        assert!(!awaiting_validation(&fixture.root, &hub.root.id, "run"));
    }
    manifest.flow = Flow::Planned;
    for (submitted, stale) in [(true, false), (false, true)] {
        let batch = manifest.validation.as_mut().unwrap();
        batch.submitted = submitted;
        batch.stale = stale;
        storage::save(&directory, &manifest).unwrap();
        assert!(!awaiting_validation(&fixture.root, &hub.root.id, "run"));
    }
}

#[test]
fn planning_guidance_reaches_native_planners_and_writers_without_extra_stages() {
    for (flow, role) in [
        (Flow::Planned, Role::Planner),
        (Flow::Complete, Role::Planner),
        (Flow::Complete, Role::Writer),
        (Flow::Custom, Role::Planner),
    ] {
        let sections = contracts::instruction_sections(flow, role);
        let guidance = sections
            .iter()
            .find(|section| section.title == "Qualidade do plano")
            .expect("planning instructions must be visible in the agent settings");
        for id in ["main", "child"] {
            let prompt = contracts::prompt(flow, role, id);
            assert!(prompt.contains(guidance.content));
            for required in [
                "names, signatures, constraints and dependency order",
                "at most five concrete input classes or failure conditions",
                "owning task and an observable expected result",
                "not a new approval, document, agent or commit stage",
            ] {
                assert!(prompt.contains(required), "{flow:?} {role:?}: {required}");
            }
        }
    }
    for role in [Role::Builder, Role::Reviewer, Role::Investigator] {
        assert!(!contracts::instruction_sections(Flow::Complete, role)
            .iter()
            .any(|section| section.title == "Qualidade do plano"));
    }
}

#[test]
fn reviewers_receive_risk_based_focus_without_treating_it_as_proof() {
    let prompt = contracts::prompt(Flow::Complete, Role::Reviewer, "child");
    for required in [
        "planned review focus as investigation leads",
        "important affected input classes",
        "test failure and success evidence",
        "A passing test without an observed failure",
    ] {
        assert!(
            prompt.contains(required),
            "missing reviewer guidance: {required}"
        );
    }
    assert!(
        !contracts::instruction_sections(Flow::Complete, Role::Builder)
            .iter()
            .any(|section| section.title == "Foco da revisão")
    );
}

#[test]
fn behavioral_bug_regression_guidance_covers_direct_and_delegated_implementers() {
    for (flow, role, id) in [
        (Flow::Standard, Role::Builder, "main"),
        (Flow::Designer, Role::Designer, "main"),
        (Flow::Planned, Role::Builder, "child"),
        (Flow::Complete, Role::Designer, "child"),
    ] {
        let prompt = contracts::prompt(flow, role, id);
        for required in [
            "When your role changes product behavior to fix a bug",
            "observe it fail for the reported cause before the fix",
            "keep the regression check and observe it pass",
            "Preserve unrelated working-tree changes",
            "report the exact limitation",
        ] {
            assert!(prompt.contains(required), "{flow:?} {role:?}: {required}");
        }
    }
}

#[test]
fn direct_designer_has_questions_and_design_tools_but_no_delegation() {
    let (_fixture, hub) = hub();
    let direct = Execution {
        hub,
        id: "main".into(),
        role: Role::Designer,
        flow: Flow::Designer,
        scope: vec![".".into()],
    };
    let mut tools = tools::definitions(Mode::Build);
    tools.extend(crate::core::beads::definitions(false));
    tools.push(super::super::tasks::definition());
    direct.filter(&mut tools);
    for name in [
        "ask_user",
        "write",
        "design_brief",
        "browser_snapshot",
        "browser_screenshot",
        "browser_navigate",
        "project_knowledge",
        "process_check_port",
        "process_start",
        "terminal_list",
        "terminal_output",
        "terminal_start",
        "update_tasks",
    ] {
        assert!(
            tools.iter().any(|tool| tool["name"] == name),
            "missing {name}"
        );
    }
    assert!(tools
        .iter()
        .all(|tool| !tool["name"].as_str().unwrap().starts_with("hub_")));
    assert!(tools
        .iter()
        .all(|tool| !tool["name"].as_str().unwrap().starts_with("beads_")));
    let question = tools
        .iter()
        .find(|tool| tool["name"] == "ask_user")
        .unwrap();
    assert_eq!(
        question["parameters"]["properties"]["requireExplicitAnswer"]["type"],
        "boolean"
    );
    assert!(question["description"]
        .as_str()
        .unwrap()
        .contains("optional improvements that expand the requested scope"));
    for role in [Role::Planner, Role::Builder, Role::Designer] {
        assert!(!Role::Designer.spawns(Flow::Designer, role));
    }
    assert_eq!(Flow::Designer.root(), Role::Designer);
    assert!(settings::validate(Flow::Designer, &BTreeMap::new()).is_ok());
}

#[test]
fn publication_github_can_inspect_and_propose_mcp_without_agent_or_flow_authoring() {
    for broad in [false, true] {
        assert!(Role::Github.allows(Flow::Publication, "jarvis_catalog", broad));
        assert_eq!(
            Role::Github.allows(Flow::Publication, "jarvis_propose_mcp", broad),
            broad
        );
        for name in ["jarvis_propose_agent", "jarvis_propose_flow"] {
            assert!(!Role::Github.allows(Flow::Publication, name, broad));
        }
    }
}

#[test]
fn github_mcp_discovery_and_operations_keep_supported_flow_and_scope_limits() {
    for flow in [Flow::Publication, Flow::Custom] {
        for broad in [false, true] {
            for name in [
                "mcp_activate",
                "mcp_search_tools",
                "mcp_load_tool",
                "mcp_database_fixture_connect",
                "mcp_database_fixture_query",
            ] {
                assert_eq!(
                    Role::Github.allows(flow, name, broad),
                    broad,
                    "{flow:?}: {name}"
                );
            }
        }
    }
    for flow in [Flow::Standard, Flow::Planned, Flow::Complete] {
        assert!(!Role::Github.allows(flow, "mcp_activate", true));
    }
    let mut agent = catalog::tests::example().agents.remove(0);
    agent.capability = catalog::Capability::Commands;
    for name in [
        "mcp_activate",
        "mcp_search_tools",
        "mcp_load_tool",
        "mcp_database_fixture_query",
    ] {
        assert!(custom::allowed(&agent, name));
    }
    agent.denied_tools.push("mcp_*".into());
    for name in [
        "mcp_activate",
        "mcp_search_tools",
        "mcp_load_tool",
        "mcp_database_fixture_query",
    ] {
        assert!(!custom::allowed(&agent, name));
    }
}

#[test]
fn mcp_registration_requires_command_capability_and_honors_denied_tools() {
    for capability in [
        catalog::Capability::ReadOnly,
        catalog::Capability::WriteFiles,
        catalog::Capability::Commands,
    ] {
        let mut agent = catalog::AgentDefinition {
            id: "agent".into(),
            name: "Agent".into(),
            description: String::new(),
            instructions: String::new(),
            native_role: None,
            usage: catalog::AgentUsage::Mixed,
            capability,
            denied_tools: vec![],
            model: None,
            appearance: None,
        };
        assert!(custom::allowed(&agent, "jarvis_catalog"));
        assert_eq!(
            custom::allowed(&agent, "jarvis_propose_mcp"),
            capability == catalog::Capability::Commands
        );
        agent.denied_tools.push("jarvis_propose_mcp".into());
        assert!(!custom::allowed(&agent, "jarvis_propose_mcp"));
        assert_eq!(
            custom::allowed(&agent, "jarvis_propose_hook"),
            capability == catalog::Capability::Commands
        );
        agent.denied_tools.push("jarvis_propose_hook".into());
        assert!(!custom::allowed(&agent, "jarvis_propose_hook"));
    }
}

#[test]
fn standard_direct_builder_uses_native_tasks_without_beads() {
    let (_fixture, hub) = hub();
    let direct = Execution {
        hub,
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let mut definitions = tools::definitions(Mode::Build);
    definitions.extend(crate::core::beads::definitions(false));
    definitions.push(super::super::tasks::definition());
    direct.filter(&mut definitions);
    assert!(definitions
        .iter()
        .any(|tool| tool["name"] == "update_tasks"));
    assert!(definitions.iter().all(|tool| !tool["name"]
        .as_str()
        .is_some_and(|name| name.starts_with("beads_") || name.starts_with("hub_"))));
}

#[test]
fn group_catalog_keeps_beads_and_graft_scoped_to_the_project_and_turn_mode() {
    let (_fixture, mut hub) = hub();
    hub.root
        .update(true, |data| {
            let turn = &mut data.turns.last_mut().unwrap().turn;
            turn.bot_speaker = Some(bot_runtime::Speaker {
                id: "planner".into(),
                name: "Planejador".into(),
            });
        })
        .unwrap();
    let catalog = |hub: Arc<Hub>| {
        let exec = Execution {
            hub,
            id: "main".into(),
            role: Role::Builder,
            flow: Flow::Standard,
            scope: vec![".".into()],
        };
        let mut definitions = crate::core::beads::definitions(false);
        definitions.extend(crate::core::graft::definitions());
        definitions.extend(artifact_tool::personal_definitions());
        definitions.push(super::super::tasks::definition());
        exec.filter(&mut definitions);
        if exec.root().global() {
            library::global::filter_tools(&mut definitions);
        }
        definitions
            .into_iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let build = catalog(hub.clone());
    for name in [
        "beads_list",
        "beads_create",
        "beads_dependency",
        "graft_repo_map",
        "update_tasks",
    ] {
        assert!(
            build.iter().any(|tool| tool == name),
            "missing group tool {name}"
        );
    }
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().turn.options.mode = Mode::Plan
        })
        .unwrap();
    let plan = catalog(hub.clone());
    assert!(plan.iter().any(|tool| tool == "beads_show"));
    assert!(!plan.iter().any(|tool| tool == "beads_create"));

    Arc::get_mut(&mut Arc::get_mut(&mut hub).unwrap().root)
        .unwrap()
        .project = library::companion::GLOBAL_PROJECT_ID.into();
    assert!(!hub.root.global_companion());
    let personal = catalog(hub.clone());
    assert!(personal.iter().any(|name| name == "artifact_list_images"));
    assert!(personal.iter().any(|name| name == "artifact_publish"));
    assert!(!personal
        .iter()
        .any(|name| name.starts_with("graft_") || name.starts_with("beads_")));
}

#[test]
fn delegated_design_discovery_enforces_read_only_and_parent_questions_even_with_broad_scope() {
    let (_fixture, hub) = hub();
    let mut child = job(&hub, Role::Designer, ".");
    child.phase = Phase::Discovery;
    hub.mutate(|state| {
        state.jobs.insert(child.id.clone(), child.clone());
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub,
        id: child.id,
        role: Role::Designer,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    assert_eq!(exec.role_mode(), Mode::Plan);
    let mut definitions = tools::definitions(Mode::Build);
    exec.filter(&mut definitions);
    for name in [
        "ask_user",
        "write",
        "edit",
        "bash",
        "workflow_check",
        "beads_claim",
        "beads_update",
        "ctx_execute",
        "process_start",
        "terminal_start",
        "browser_open",
        "browser_click",
        "browser_fill",
        "browser_attach",
        "browser_evaluate",
        "browser_devtools",
        "computer_click",
        "computer_type",
        "computer_press",
        "computer_scroll",
        "computer_drag",
    ] {
        assert!(!definitions.iter().any(|d| d["name"] == name));
        assert!(exec
            .preflight(&ToolCall {
                name: name.into(),
                id: "call".into(),
                args: json!({}),
                status: "pending".into(),
                output: String::new(),
                duration_ms: 0
            })
            .is_some());
    }
    for name in [
        "design_brief",
        "hub_request_guidance",
        "hub_complete",
        "process_check_port",
        "terminal_list",
        "terminal_output",
        "browser_snapshot",
        "browser_wait",
        "browser_console",
        "browser_screenshot",
        "browser_discover",
        "browser_network",
        "browser_response_body",
        "computer_status",
        "computer_list_apps",
        "computer_select",
        "computer_observe",
        "computer_stop",
    ] {
        assert!(
            definitions.iter().any(|d| d["name"] == name),
            "missing {name}"
        );
    }
}

#[tokio::test]
async fn planner_can_check_a_port_without_starting_a_process() {
    let (_fixture, hub) = hub();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Planner,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    let mut definitions = tools::definitions(Mode::Plan);
    exec.filter(&mut definitions);
    assert!(definitions
        .iter()
        .any(|d| d["name"] == "process_check_port"));
    assert!(!definitions.iter().any(|d| d["name"] == "process_start"));
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let call = ToolCall {
        id: "port".into(),
        name: "process_check_port".into(),
        args: json!({"port":listener.local_addr().unwrap().port()}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(exec.preflight(&call).is_none());
    let result = exec.execute(&call, hub.root_signal.clone()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["available"],
        false
    );
    assert!(!hub.env.processes.has_running());
}

#[tokio::test]
async fn design_briefs_survive_reload_and_compaction_without_crossing_agent_boundaries() {
    let (_fixture, hub) = hub();
    let child = job(&hub, Role::Designer, ".");
    hub.mutate(|state| {
        state.jobs.insert(child.id.clone(), child.clone());
        Ok(())
    })
    .unwrap();
    let direct = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Designer,
        flow: Flow::Designer,
        scope: vec![".".into()],
    };
    let worker = Execution {
        hub: hub.clone(),
        id: child.id.clone(),
        role: Role::Designer,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    for (exec, brief) in [
        (&direct, "Accepted: graphite, compact dashboard"),
        (&worker, "Assigned: blue buttons only"),
    ] {
        exec.execute(
            &ToolCall {
                id: "brief".into(),
                name: "design_brief".into(),
                args: json!({"text":brief}),
                status: "pending".into(),
                output: String::new(),
                duration_ms: 0,
            },
            hub.root_signal.clone(),
        )
        .await
        .unwrap();
        assert!(exec.context().unwrap().contains(brief));
        assert!(!exec.instructions().unwrap().contains(brief));
    }
    assert!(!worker.context().unwrap().contains("Accepted: graphite"));
    let loaded = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        loaded.design_briefs["main"],
        "Accepted: graphite, compact dashboard"
    );
    assert_eq!(
        loaded.design_briefs[&child.id],
        "Assigned: blue buttons only"
    );
    // Legacy manifests did not have design state or phases.
    let mut legacy = serde_json::to_value(&loaded).unwrap();
    legacy.as_object_mut().unwrap().remove("designBriefs");
    legacy.as_object_mut().unwrap().remove("guidance");
    legacy["jobs"][&child.id]
        .as_object_mut()
        .unwrap()
        .remove("phase");
    let decoded: Manifest = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.jobs[&child.id].phase, Phase::Implementation);
    assert!(decoded.design_briefs.is_empty());
}

#[tokio::test]
async fn planner_reports_waiting_until_a_child_finishes_then_resumes_running() {
    let (_fixture, hub) = hub();
    let child = job(&hub, Role::Investigator, ".");
    hub.mutate(|state| {
        state.jobs.insert(child.id.clone(), child.clone());
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Planner,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    let signal = hub.root_signal.clone();
    let waiting = tokio::spawn(async move { exec.wait_for_children(signal).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while hub.manifest.lock().unwrap().root_status != Status::Waiting {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!waiting.is_finished());
    hub.mutate(|state| {
        state.jobs.get_mut(&child.id).unwrap().status = Status::Completed;
        Ok(())
    })
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(hub.manifest.lock().unwrap().root_status, Status::Running);
}

#[tokio::test]
async fn a_human_message_wakes_the_coordinator_while_a_worker_is_still_running() {
    let (_fixture, hub) = hub();
    let admin = bot_runtime::Speaker {
        id: "planner".into(),
        name: "Planejador".into(),
    };
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().turn.bot_speaker = Some(admin.clone());
        })
        .unwrap();

    let mut child = job(&hub, Role::Builder, ".");
    child.status = Status::Running;
    child.bot = Some(bot_runtime::Speaker {
        id: "builder".into(),
        name: "Construtor".into(),
    });
    hub.mutate(|state| {
        state.jobs.insert(child.id.clone(), child.clone());
        Ok(())
    })
    .unwrap();
    let registry = Registry::default();
    registry
        .0
        .lock()
        .unwrap()
        .insert(hub.root.id.clone(), hub.clone());
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let signal = hub.root_signal.clone();
    let waiting = tokio::spawn(async move { exec.wait_for_bots(signal).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while hub.manifest.lock().unwrap().root_status != Status::Waiting {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let message = "Você já registrou o plano? Apenas me responda.";
    assert!(steer_active_bot(&registry, &hub.root, &admin, message, &[]).unwrap());
    let result = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["pendingBots"],
        json!([{"id":"builder","name":"Construtor"}])
    );
    assert_eq!(hub.job(&child.id).unwrap().status, Status::Running);
    assert_eq!(hub.manifest.lock().unwrap().root_status, Status::Running);
    queue::inject_pending_auxiliary(&hub.root, &hub.env.home)
        .await
        .unwrap();
    let data = hub.root.data.lock().unwrap();
    let turn = data.turns.last().unwrap();
    let delivered = turn.wire.last().unwrap();
    assert_eq!(delivered["_jarvis_auxiliary"], true);
    assert!(delivered["content"].as_str().unwrap().ends_with(message));
    assert_eq!(turn.turn.auxiliary_messages.len(), 1);
}

#[tokio::test]
async fn native_completion_delivers_a_human_message_received_during_its_wait() {
    use crate::agent::claude_executor::{bridge::tests::fixture_bridge, pending_input};

    let (_fixture, hub) = hub();
    let speaker = bot_runtime::Speaker {
        id: "planner".into(),
        name: "Planejador".into(),
    };
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().turn.bot_speaker = Some(speaker.clone());
        })
        .unwrap();
    let mut child = job(&hub, Role::Builder, ".");
    child.status = Status::Running;
    hub.mutate(|state| {
        state.jobs.insert(child.id.clone(), child.clone());
        Ok(())
    })
    .unwrap();
    let registry = Registry::default();
    registry
        .0
        .lock()
        .unwrap()
        .insert(hub.root.id.clone(), hub.clone());
    let mut bridge = fixture_bridge(
        &hub.root,
        crate::agent::TurnRuntime {
            grants: &hub.env.grants,
            state: &hub.env.state,
            oauth: &hub.env.oauth,
            mcp: &hub.env.mcp,
            home: &hub.env.home,
        },
        crate::agent::tests::options(ApprovalMode::Yolo),
        hub.root_signal.clone(),
    );
    bridge.execution = Some(Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    });
    assert!(!pending_input(&hub.root, &mut bridge.delivered_wire)
        .unwrap()
        .is_empty());
    let question = "Planejador, apenas me responda agora.";
    let send = async {
        while hub.manifest.lock().unwrap().root_status != Status::Waiting {
            tokio::task::yield_now().await;
        }
        assert!(steer_active_bot(&registry, &hub.root, &speaker, question, &[]).unwrap());
    };
    let (feedback, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(bridge.completion_feedback(&[]), send)
    })
    .await
    .unwrap();
    assert!(feedback.unwrap().is_none());
    assert!(pending_input(&hub.root, &mut bridge.delivered_wire)
        .unwrap()
        .iter()
        .any(|message| message.ends_with(question)));
    assert!(hub.job(&child.id).unwrap().status.active());
}

#[tokio::test]
async fn coordinator_can_use_one_bot_reply_while_another_keeps_working() {
    let (_fixture, hub) = hub();
    let run_id = hub.root.snapshot().unwrap().active_turn_id.unwrap();
    let coordinator = bot_runtime::Speaker { id: "coordinator".into(), name: "Coordinator".into() };
    hub.root.update(true, |data| {
        data.turns[0].turn.bot_speaker = Some(coordinator.clone());
    }).unwrap();
    let mut builder = job(&hub, Role::Builder, ".");
    let mut reviewer = job(&hub, Role::Reviewer, ".");
    for (job, id, name) in [
        (&mut builder, "builder", "Construtor"),
        (&mut reviewer, "reviewer", "Revisor"),
    ] {
        job.status = Status::Running;
        job.run_id.clone_from(&run_id);
        job.bot = Some(bot_runtime::Speaker {
            id: id.into(),
            name: name.into(),
        });
    }
    hub.mutate(|state| {
        state.run_id.clone_from(&run_id);
        state.jobs.insert(builder.id.clone(), builder.clone());
        state.jobs.insert(reviewer.id.clone(), reviewer.clone());
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Standard,
        scope: vec![".".into()],
    };
    let signal = hub.root_signal.clone();
    let wait_exec = exec.clone();
    let waiting = tokio::spawn(async move { wait_exec.wait_for_bots(signal).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while hub.manifest.lock().unwrap().root_status != Status::Waiting {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let public_reply = bot_runtime::GroupMessage::new(
        format!("reply:{}", builder.id), builder.bot.clone().unwrap(), coordinator,
        "Public verification result".into(), bot_runtime::GroupMessageKind::Reply,
    );
    hub.root.record_group_message(&run_id, public_reply.clone()).unwrap();
    let public_target = receipt_runtime::target(&run_id, reactions::MessageKind::Group, &public_reply.id);
    hub.mutate(|state| {
        state.jobs.get_mut(&builder.id).unwrap().status = Status::Completed;
        state.messages.push(Message {
            from: builder.id.clone(),
            to: "main".into(),
            text: "PONG".into(),
            public_target: None,
        });
        state.messages.push(Message {
            from: builder.id.clone(), to: "main".into(), text: public_reply.content,
            public_target: Some(public_target.clone()),
        });
        Ok(())
    })
    .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let output: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(output["internalHandoffs"][0]["text"], "PONG");
    assert_eq!(output["internalHandoffs"].as_array().unwrap().len(), 1);
    assert_eq!(output["publicMessagesPending"], true);
    assert!(!result.contains("publicTarget") && !result.contains("Public verification result"));
    exec.deliver(&hub.root).unwrap();
    exec.deliver(&hub.root).unwrap();
    let (turns, _) = journal::read_only(&hub.root.journal).unwrap();
    let targets: Vec<_> = turns.last().unwrap().wire.iter().flat_map(receipt_runtime::targets).collect();
    assert_eq!(targets, [public_target]);
    assert_eq!(
        output["pendingBots"],
        json!([{"id":"reviewer","name":"Revisor"}])
    );
    assert_eq!(hub.manifest.lock().unwrap().root_status, Status::Running);
    assert_eq!(hub.job(&reviewer.id).unwrap().status, Status::Running);
}

#[tokio::test]
async fn a_worker_can_complete_by_reaction_without_posting_a_duplicate_reply() {
    let (_fixture, hub) = hub();
    let mut worker = job(&hub, Role::Builder, ".");
    worker.status = Status::Running;
    worker.bot = Some(bot_runtime::Speaker {
        id: "builder".into(),
        name: "Construtor".into(),
    });
    hub.mutate(|state| {
        state.jobs.insert(worker.id.clone(), worker.clone());
        Ok(())
    })
    .unwrap();
    let exec = Execution {
        hub: hub.clone(),
        id: worker.id.clone(),
        role: Role::Builder,
        flow: Flow::Custom,
        scope: vec![".".into()],
    };
    exec.finish_with_bot_reaction("👍", hub.root_signal.clone())
        .await
        .unwrap();
    assert!(exec.has_handoff().unwrap());
    assert_eq!(
        hub.job(&worker.id).unwrap().handoff.unwrap().summary,
        "Reagiu com 👍"
    );
    assert!(hub
        .root
        .data
        .lock()
        .unwrap()
        .turns
        .iter()
        .all(|turn| turn.turn.bot_messages.is_empty()));
}

#[test]
fn code_mutations_cannot_escape_read_only_roles_or_narrow_scopes() {
    for role in [
        Role::Planner,
        Role::Investigator,
        Role::Orchestrator,
        Role::Reviewer,
    ] {
        for tool in [
            "write",
            "edit",
            "apply_patch",
            "bash",
            "http_send",
            "http_save_request",
        ] {
            assert!(!role.allows(Flow::Complete, tool, true));
        }
        assert!(role.allows(Flow::Complete, "http_requests", true));
        assert!(role.allows(Flow::Complete, "http_result", true));
    }
    assert!(Role::Builder.allows(Flow::Planned, "write", false));
    assert!(Role::Builder.allows(Flow::Planned, "apply_patch", false));
    assert!(!Role::Builder.allows(Flow::Planned, "bash", false));
    assert!(!Role::Builder.allows(Flow::Planned, "mcp_mutation", false));
    assert!(Role::Reviewer.allows(Flow::Complete, "workflow_check", true));
    assert!(Role::Builder.allows(Flow::Planned, "http_send", true));
    assert!(!Role::Builder.allows(Flow::Planned, "http_send", false));
    assert!(Role::Github.allows(Flow::Publication, "http_send", true));
    assert!(!custom::capability_allows(
        catalog::Capability::ReadOnly,
        "http_send"
    ));
    assert!(!custom::capability_allows(
        catalog::Capability::WriteFiles,
        "http_send"
    ));
    assert!(custom::capability_allows(
        catalog::Capability::Commands,
        "http_send"
    ));
}

#[test]
fn transactional_patch_checks_every_path_against_the_worker_scope() {
    let (_fixture, hub) = hub();
    let execution = Execution {
        hub,
        id: "worker".into(),
        role: Role::Builder,
        flow: Flow::Planned,
        scope: vec!["src".into()],
    };
    let patch = |text: &str| ToolCall {
        id: "patch".into(),
        name: "apply_patch".into(),
        args: json!({"patchText":text}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(execution
        .preflight(&patch(
            "*** Begin Patch\n*** Add File: src/a.ts\n+a\n*** End Patch"
        ))
        .is_none());
    assert_eq!(
        execution.preflight(&patch(
            "*** Begin Patch\n*** Add File: src/a.ts\n+a\n*** Add File: docs/outside.ts\n+b\n*** End Patch"
        )),
        Some("O arquivo está fora do escopo atribuído ao agente.".into())
    );
}

#[test]
fn transactional_patch_accepts_nested_repository_scopes_and_reports_parser_errors() {
    let (_fixture, hub) = hub();
    let execution = Execution {
        hub,
        id: "worker".into(),
        role: Role::Builder,
        flow: Flow::Planned,
        scope: vec!["movart-express-back".into()],
    };
    let patch = |text: &str| ToolCall {
        id: "patch".into(),
        name: "apply_patch".into(),
        args: json!({"patchText":text}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };

    assert!(execution
        .preflight(&patch(
            "*** Begin Patch\n*** Update File: movart-express-back/src/lib/status.ts\n@@\n current\n+added\n@@\n function locate() {\n }\n@@\n tail\n+next\n*** End Patch"
        ))
        .is_none());
    assert_eq!(
        execution.preflight(&patch(
            "*** Begin Patch\n*** Update File: movart-express-back/src/lib/status.ts\n@@\n unchanged\n*** End Patch"
        )),
        Some("Uma atualização não contém alterações.".into())
    );
}

#[test]
fn legacy_options_remain_readable_and_flow_is_explicit() {
    let legacy: TurnOptions = serde_json::from_value(json!({"account":"test","model":"test","reasoning":null,"mode":"plan","approvalMode":"manual"})).unwrap();
    assert_eq!(legacy.workflow, None);
    assert_eq!(legacy.mode, Mode::Plan);
    assert!(!legacy.manual_validation);
    assert!(!legacy.manual_validation());
    let modern: TurnOptions = serde_json::from_value(json!({"account":"test","model":"test","reasoning":null,"mode":"build","approvalMode":"manual","workflow":"complete"})).unwrap();
    assert_eq!(modern.workflow, Some(Flow::Complete));
    assert_eq!(modern.approval_mode, ApprovalMode::Manual);
    assert!(!modern.manual_validation());
    let enabled: TurnOptions = serde_json::from_value(json!({"account":"test","model":"test","reasoning":null,"mode":"build","approvalMode":"yolo","workflow":"complete","manualValidation":true})).unwrap();
    assert!(enabled.manual_validation());
}

#[test]
fn newly_delegated_work_inherits_the_latest_live_root_mcp_preference() {
    let (_fixture, hub) = hub();
    let intent = crate::mcp::McpIntent {
        mode: crate::mcp::McpIntentMode::Explicit,
        servers: vec![crate::mcp::McpIntentServer {
            id: "voice-id".into(),
            name: "voicestudio".into(),
        }],
        ..crate::mcp::McpIntent::default()
    };
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().mcp_intent = Some(intent.clone())
        })
        .unwrap();
    let execution = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Video,
        flow: Flow::Video,
        scope: vec![".".into()],
    };
    execution.synchronize_mcp_intent(&hub.root).unwrap();
    assert_eq!(hub.manifest.lock().unwrap().mcp_intent, intent);
}

#[test]
fn isolated_worker_journals_keep_role_context_and_permissions_on_recovery() {
    let (_fixture, hub) = hub();
    let mcp_intent = crate::mcp::McpIntent {
        mode: crate::mcp::McpIntentMode::Explicit,
        servers: vec![crate::mcp::McpIntentServer {
            id: "notebook-id".into(),
            name: "gemini-notebook-mcp".into(),
        }],
        ..crate::mcp::McpIntent::default()
    };
    hub.mutate(|state| {
        state.mcp_intent = mcp_intent.clone();
        Ok(())
    })
    .unwrap();
    let mut first = job(&hub, Role::Investigator, ".");
    first.prompt = "Use o MCP database para investigar.".into();
    let second = job(&hub, Role::Writer, "docs");
    let (a, _) = storage::worker(&hub, &first, None).unwrap();
    let (b, _) = storage::worker(&hub, &second, None).unwrap();
    assert_eq!(a.snapshot().unwrap().turns[0].user, first.prompt);
    assert!(a
        .input()
        .unwrap()
        .iter()
        .any(|item| item.to_string().contains("Implement the requested outcome")));
    assert_eq!(
        a.data.lock().unwrap().turns[0].mcp_intent,
        Some(mcp_intent.clone())
    );
    a.update(true, |data| {
        data.turns.last_mut().unwrap().turn.steps.push(Step {
            text: "Private first evidence".into(),
            ..Step::default()
        });
    })
    .unwrap();
    assert!(b
        .input()
        .unwrap()
        .iter()
        .all(|item| !item.to_string().contains("Private first evidence")));
    assert_ne!(a.journal, b.journal);
    finish(&a, Err(AgentError::cancelled()));
    drop(a);
    let (resumed, _) = storage::worker(
        &hub,
        &first,
        Some("Inspect the saved checkpoint before retrying".into()),
    )
    .unwrap();
    let data = resumed.data.lock().unwrap();
    assert_eq!(data.turns.len(), 2);
    assert_eq!(data.turns[0].turn.steps[0].text, "Private first evidence");
    assert_eq!(data.turns[1].turn.options.approval_mode, ApprovalMode::Yolo);
    assert_eq!(data.turns[1].mcp_intent, Some(mcp_intent));
    assert!(data.turns[1]
        .wire
        .iter()
        .all(|item| item["type"] != "function_call"));
}

#[tokio::test]
async fn active_workers_adopt_live_mcp_revocations_and_new_selection_without_replaying_effects() {
    let (_fixture, hub) = hub();
    hub.env.state.with_connection(&hub.env.home, |db| {
        db.execute("INSERT INTO mcp_servers (id,name,kind,enabled,configured,revision) VALUES ('voice-id','voicestudio','local',1,1,1)", [])?;
        Ok::<_, crate::mcp::McpError>(())
    }).unwrap();
    let worker_job = job(&hub, Role::Investigator, ".");
    let (session, _) = storage::worker(&hub, &worker_job, None).unwrap();
    let execution = Execution {
        hub: hub.clone(),
        id: worker_job.id.clone(),
        role: worker_job.role,
        flow: Flow::Complete,
        scope: worker_job.scope.clone(),
    };
    session
        .update(true, |data| {
            data.turns.last_mut().unwrap().wire.push(
                json!({"type":"function_call_output", "call_id":"confirmed", "output":"preserved"}),
            );
        })
        .unwrap();
    let disabled = crate::mcp::McpIntent {
        mode: crate::mcp::McpIntentMode::Disabled,
        ..crate::mcp::McpIntent::default()
    };
    hub.mutate(|state| {
        state.root_status = Status::Waiting;
        Ok(())
    })
    .unwrap();
    let options = hub
        .root
        .data
        .lock()
        .unwrap()
        .turns
        .last()
        .unwrap()
        .turn
        .options
        .clone();
    hub.root
        .submit("Continue sem nenhum MCP.".into(), options.clone())
        .unwrap();
    let id = hub.root.snapshot().unwrap().queued_messages[0].id.clone();
    assert!(hub.root.promote_queued(&id).unwrap());
    let (first, concurrent) = tokio::join!(
        execution.refresh_root_mcp_intent(),
        execution.refresh_root_mcp_intent()
    );
    first.unwrap();
    concurrent.unwrap();
    execution.synchronize_mcp_intent(&session).unwrap();
    assert_eq!(hub.manifest.lock().unwrap().root_status, Status::Waiting);
    assert_eq!(hub.manifest.lock().unwrap().mcp_intent, disabled);
    assert_eq!(
        session
            .data
            .lock()
            .unwrap()
            .turns
            .last()
            .unwrap()
            .mcp_intent,
        Some(disabled)
    );
    assert!(session
        .data
        .lock()
        .unwrap()
        .turns
        .last()
        .unwrap()
        .wire
        .last()
        .unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("\"mode\":\"disabled\""));
    let selected = crate::mcp::McpIntent {
        mode: crate::mcp::McpIntentMode::OnDemand,
        servers: vec![crate::mcp::McpIntentServer {
            id: "voice-id".into(),
            name: "voicestudio".into(),
        }],
        ..crate::mcp::McpIntent::default()
    };
    let guidance = "Se puder usar a narração usando mcp do voicestudio por favor, la o audio vem melhor e mais bonito";
    hub.root.submit(guidance.into(), options).unwrap();
    let id = hub.root.snapshot().unwrap().queued_messages[0].id.clone();
    assert!(hub.root.promote_queued(&id).unwrap());
    execution.refresh_root_mcp_intent().await.unwrap();
    execution.synchronize_mcp_intent(&session).unwrap();
    assert_eq!(hub.manifest.lock().unwrap().mcp_intent, selected);
    assert_eq!(
        hub.root
            .data
            .lock()
            .unwrap()
            .turns
            .last()
            .unwrap()
            .mcp_intent_auxiliary_count,
        2
    );
    let (turns, _) = journal::load_all(&session.journal).unwrap();
    let current = turns.last().unwrap();
    assert_eq!(current.mcp_intent, Some(selected.clone()));
    assert_eq!(current.mcp_parent_intent, Some(selected.clone()));
    assert!(current
        .wire
        .iter()
        .any(|item| item["call_id"] == "confirmed" && item["output"] == "preserved"));
    assert!(current.wire.last().unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("voicestudio"));
    // A restored worker remembers which parent preference it adopted; unchanged
    // parent state does not override later local guidance or rewrite the journal.
    let local = crate::mcp::McpIntent::default();
    session
        .update(true, |data| {
            data.turns = turns;
            data.turns.last_mut().unwrap().mcp_intent = Some(local.clone());
        })
        .unwrap();
    let revision = session.snapshot().unwrap().revision;
    execution.synchronize_mcp_intent(&session).unwrap();
    assert_eq!(session.snapshot().unwrap().revision, revision);
    assert_eq!(
        session
            .data
            .lock()
            .unwrap()
            .turns
            .last()
            .unwrap()
            .mcp_intent,
        Some(local)
    );
}

#[tokio::test]
async fn project_checks_exclude_mutations_without_serializing_independent_writers() {
    let (_fixture, hub) = hub();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Builder,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    let tool = ToolCall {
        id: "write".into(),
        name: "write".into(),
        args: json!({"path":"src/a","content":"text"}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    let first = exec
        .mutation_guard(&tool, false, hub.root_signal.clone())
        .await
        .unwrap();
    let second = exec
        .mutation_guard(&tool, false, hub.root_signal.clone())
        .await
        .unwrap();
    assert!(hub.check_lock.try_write().is_err());
    drop(first);
    drop(second);
    let check = hub.check_lock.write().await;
    let (cancel, signal) = watch::channel(false);
    let pending =
        tokio::spawn(async move { exec.mutation_guard(&tool, false, signal).await.map(|_| ()) });
    tokio::task::yield_now().await;
    assert!(!pending.is_finished());
    cancel.send_replace(true);
    assert_eq!(pending.await.unwrap().unwrap_err().code, "cancelled");
    drop(check);
}

#[test]
fn persisted_manifest_marks_unfinished_work_interrupted_without_changing_completed_results() {
    let (_fixture, hub) = hub();
    let mut finished = job(&hub, Role::Investigator, ".");
    finished.status = Status::Completed;
    let mut pending = job(&hub, Role::Builder, "src");
    pending.status = Status::Running;
    hub.mutate(|state| {
        state.jobs.insert(finished.id.clone(), finished.clone());
        state.jobs.insert(pending.id.clone(), pending.clone());
        Ok(())
    })
    .unwrap();
    let restored = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    assert_eq!(restored.root_status, Status::Interrupted);
    assert_eq!(restored.jobs[&pending.id].status, Status::Interrupted);
    assert_eq!(restored.jobs[&finished.id].status, Status::Completed);
    assert_eq!(hub.job(&pending.id).unwrap().status, Status::Running);
}

#[test]
fn recovery_reconciles_completed_workers_and_resumes_only_interrupted_turns() {
    let (_fixture, hub) = hub();
    let mut interrupted = job(&hub, Role::Builder, "src");
    interrupted.status = Status::Running;
    let (interrupted_session, _) = storage::worker(&hub, &interrupted, None).unwrap();
    interrupted_session
        .update(true, |data| {
            let turn = data.turns.last_mut().unwrap();
            turn.turn.steps.push(Step {
                tools: vec![ToolCall {
                    id: "patch-1".into(),
                    name: "apply_patch".into(),
                    args: json!({"patchText":"*** Begin Patch"}),
                    status: "running".into(),
                    output: String::new(),
                    duration_ms: 0,
                }],
                ..Step::default()
            });
            turn.wire.push(json!({
                "type":"function_call",
                "call_id":"patch-1",
                "name":"apply_patch",
                "arguments":"{}"
            }));
        })
        .unwrap();

    let mut completed = job(&hub, Role::Investigator, ".");
    completed.status = Status::Running;
    completed.handoff = Some(Handoff {
        verdict: Verdict::Completed,
        summary: "Análise concluída".into(),
        outcomes: vec!["Estado identificado".into()],
        evidence: vec![],
        validation: vec![],
        limitations: vec![],
        task_ids: vec![],
    });
    let (completed_session, _) = storage::worker(&hub, &completed, None).unwrap();
    finish(&completed_session, Ok(()));
    hub.mutate(|state| {
        state
            .jobs
            .insert(interrupted.id.clone(), interrupted.clone());
        state.jobs.insert(completed.id.clone(), completed.clone());
        Ok(())
    })
    .unwrap();

    let loaded = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    assert_eq!(loaded.jobs[&interrupted.id].status, Status::Interrupted);
    assert_eq!(loaded.jobs[&completed.id].status, Status::Interrupted);
    let (recovered, resumed) = storage::prepare_recovery(
        &hub.directory,
        loaded,
        Flow::Complete,
        "run",
        vec!["hub_wait".into()],
    )
    .unwrap();

    assert_eq!(recovered.root_status, Status::Running);
    assert_eq!(
        recovered.root_recovery.unwrap().uncertain_tools,
        vec!["hub_wait"]
    );
    assert_eq!(recovered.jobs[&interrupted.id].status, Status::Queued);
    assert_eq!(
        recovered.jobs[&interrupted.id]
            .recovery
            .as_ref()
            .unwrap()
            .uncertain_tools,
        vec!["apply_patch"]
    );
    assert_eq!(recovered.jobs[&completed.id].status, Status::Completed);
    assert!(recovered.jobs[&completed.id].recovery.is_none());
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].id, interrupted.id);
}

#[test]
fn recovery_resumes_failed_root_and_failed_worker_from_their_journals() {
    let (_fixture, hub) = hub();
    let mut failed = job(&hub, Role::Builder, "src");
    failed.status = Status::Running;
    let (failed_session, _) = storage::worker(&hub, &failed, None).unwrap();
    finish(
        &failed_session,
        Err(AgentError::new(
            "provider_retry_exhausted",
            "A conexão com o provedor falhou.",
        )),
    );
    failed.status = Status::Failed;
    failed.error = Some("A conexão com o provedor falhou.".into());
    hub.mutate(|state| {
        state.root_status = Status::Failed;
        state.jobs.insert(failed.id.clone(), failed.clone());
        Ok(())
    })
    .unwrap();

    let loaded = storage::load(&hub.directory, &hub.root.id)
        .unwrap()
        .unwrap();
    let (recovered, resumed) =
        storage::prepare_recovery(&hub.directory, loaded, Flow::Complete, "run", vec![]).unwrap();

    assert_eq!(recovered.root_status, Status::Running);
    assert_eq!(recovered.jobs[&failed.id].status, Status::Queued);
    assert!(recovered.jobs[&failed.id].error.is_none());
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].id, failed.id);
}

#[test]
fn recovery_restarts_a_worker_that_only_created_its_journal_header() {
    let (_fixture, hub) = hub();
    let mut interrupted = job(&hub, Role::Builder, "src");
    interrupted.status = Status::Interrupted;
    interrupted.recovery = Some(RecoveryCheckpoint::new(vec![]));
    let path = hub.directory.join(format!("{}.jsonl", interrupted.id));
    std::fs::write(
        &path,
        format!(
            "{}\n",
            json!({"type":"agent", "version":1,"id":interrupted.id,"conversationId":hub.root.id})
        ),
    )
    .unwrap();
    hub.mutate(|state| {
        state
            .jobs
            .insert(interrupted.id.clone(), interrupted.clone());
        Ok(())
    })
    .unwrap();

    let (session, signal) = storage::resume_worker(&hub, &interrupted).unwrap();
    let snapshot = session.snapshot().unwrap();

    assert!(!*signal.borrow());
    assert!(snapshot.active_turn_id.is_some());
    assert_eq!(snapshot.turns.len(), 1);
    assert!(snapshot.turns[0]
        .user
        .contains("previous runtime stopped before this worker created a durable turn"));
}

#[tokio::test]
async fn recovered_agents_resolve_the_specific_effect_without_blocking_independent_work() {
    let (_fixture, hub) = hub();
    hub.mutate(|state| {
        state.root_recovery = Some(RecoveryCheckpoint::new(vec!["write".into()]));
        Ok(())
    })
    .unwrap();
    let execution = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Planner,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    let write = ToolCall {
        id: "write-2".into(),
        name: "write".into(),
        args: json!({"path":"src/app.ts","content":"updated"}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    std::fs::create_dir_all(hub.root.root.join("src")).unwrap();
    std::fs::write(hub.root.root.join("src/app.ts"), "updated").unwrap();
    hub.root.update(true, |data| {
        let turn = data.turns.last_mut().unwrap();
        turn.turn.steps.push(Step { tools: vec![write.clone()], ..Step::default() });
        turn.wire.push(json!({"type":"function_call", "call_id":write.id, "name":write.name, "arguments":write.args.to_string()}));
    }).unwrap();
    assert_eq!(
        execution
            .recovery_preflight(&write, false)
            .unwrap_err()
            .code,
        "recovery_inspection_required"
    );
    let independent = ToolCall {
        args: json!({"path":"src/other.ts","content":"independent"}),
        ..write.clone()
    };
    assert!(execution.recovery_preflight(&independent, false).is_ok());

    let read = ToolCall {
        id: "read-2".into(),
        name: "read".into(),
        args: json!({"path":"src/app.ts"}),
        status: "completed".into(),
        output: "updated".into(),
        duration_ms: 1,
    };
    hub.root
        .update(true, |data| {
            data.turns.last_mut().unwrap().wire.push(
                json!({"type":"function_call_output","call_id":read.id,"output":read.output}),
            );
        })
        .unwrap();
    execution
        .observe_recovery_result(&read, false, true, |_| None)
        .unwrap();
    assert_eq!(
        execution
            .recovery_preflight(&write, false)
            .unwrap_err()
            .code,
        "recovery_inspection_required"
    );
    execution
        .resolve_recovery(&json!({"callId":write.id,"evidenceCallId":read.id,"outcome":"applied"}))
        .unwrap();
    assert!(
        hub.manifest
            .lock()
            .unwrap()
            .root_recovery
            .as_ref()
            .unwrap()
            .inspected
    );
    assert_eq!(
        execution
            .recovery_preflight(&write, false)
            .unwrap_err()
            .code,
        "recovery_already_applied"
    );
    assert!(execution.recovery_preflight(&independent, false).is_ok());
}

#[tokio::test]
async fn child_manual_approval_cannot_be_answered_by_the_parent_or_another_worker() {
    let (_fixture, hub) = hub();
    let job = job(&hub, Role::Builder, "src");
    let (child, signal) = storage::worker(&hub, &job, None).unwrap();
    let tool = ToolCall {
        id: "child-write".into(),
        name: "write".into(),
        args: json!({"path":"src/example.ts","content":"text"}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    let turn = child.snapshot().unwrap().active_turn_id.unwrap();
    let task_child = child.clone();
    let task_tool = tool.clone();
    let awaiting = tokio::spawn(async move {
        authorize(&task_child, &task_tool, &job.options, false, signal).await
    });
    tokio::task::yield_now().await;
    assert!(child.snapshot().unwrap().pending_approval.is_some());
    assert!(answer_approval(&hub.root, &turn, &tool.id, true).is_err());
    answer_approval(&child, &turn, &tool.id, false).unwrap();
    assert!(!awaiting.await.unwrap().unwrap());
}

#[test]
fn model_preferences_are_per_flow_and_never_change_tool_authorization() {
    let (_fixture, hub) = hub();
    let mut options = hub.manifest.lock().unwrap().options.clone();
    options.service_tier = Some(settings::ServiceTier::Priority);
    let mut profiles = BTreeMap::new();
    profiles.insert(
        settings::key(Flow::Complete, Role::Reviewer),
        settings::ModelChoice {
            executor: crate::claude::Executor::Jarvis,
            account: "review-account".into(),
            model: "gpt-5.6-sol".into(),
            reasoning: Some("xhigh".into()),
            service_tier: None,
            fallback: None,
        },
    );
    settings::apply(&mut options, &profiles, Flow::Planned, Role::Builder);
    assert_eq!(options.model, "root-model");
    assert_eq!(options.service_tier, Some(settings::ServiceTier::Priority));
    settings::apply(&mut options, &profiles, Flow::Complete, Role::Reviewer);
    assert_eq!(options.account, "review-account");
    assert_eq!(options.model, "gpt-5.6-sol");
    assert_eq!(options.reasoning.as_deref(), Some("xhigh"));
    assert_eq!(options.service_tier, None);
    assert_eq!(options.approval_mode, ApprovalMode::Manual);
    assert!(settings::validate(Flow::Complete, &profiles).is_err());
    assert!(settings::validate(Flow::Standard, &profiles).is_ok());
    profiles
        .get_mut(&settings::key(Flow::Complete, Role::Reviewer))
        .unwrap()
        .service_tier = Some(settings::ServiceTier::Priority);
    settings::apply(&mut options, &profiles, Flow::Complete, Role::Reviewer);
    assert_eq!(options.service_tier, Some(settings::ServiceTier::Priority));
}

#[test]
fn complete_closure_requires_independent_approval_for_the_exact_bead() {
    let (_fixture, hub) = hub();
    let exec = Execution {
        hub: hub.clone(),
        id: "main".into(),
        role: Role::Orchestrator,
        flow: Flow::Complete,
        scope: vec![".".into()],
    };
    let tool = ToolCall {
        id: "close".into(),
        name: "beads_close".into(),
        args: json!({"id":"task-a","reason":"verified"}),
        status: "pending".into(),
        output: String::new(),
        duration_ms: 0,
    };
    assert!(exec.preflight(&tool).is_some());
    let mut review = job(&hub, Role::Reviewer, ".");
    review.status = Status::Completed;
    review.handoff = Some(Handoff {
        verdict: Verdict::Approved,
        summary: "Reviewed".into(),
        outcomes: vec!["Outcome".into()],
        evidence: vec!["src/code.ts".into()],
        validation: vec!["Tests pass".into()],
        limitations: vec![],
        task_ids: vec!["task-a".into()],
    });
    hub.mutate(|state| {
        state.jobs.insert(review.id.clone(), review);
        Ok(())
    })
    .unwrap();
    assert!(exec.preflight(&tool).is_none());
    assert!(exec
        .preflight(&ToolCall {
            args: json!({"id":"other"}),
            ..tool.clone()
        })
        .is_some());
    let mut rework = job(&hub, Role::Builder, "src");
    rework.status = Status::Running;
    hub.mutate(|state| {
        state.jobs.insert(rework.id.clone(), rework.clone());
        Ok(())
    })
    .unwrap();
    assert!(exec.preflight(&tool).is_some());
    hub.mutate(|state| {
        let writer = state.jobs.get_mut(&rework.id).unwrap();
        writer.status = Status::Completed;
        writer.updated_at = now() + 1000;
        Ok(())
    })
    .unwrap();
    assert!(exec.preflight(&tool).is_some());
}

#[path = "tests/github_mcp.rs"]
mod github_mcp;

#[path = "tests/mcp_handoff.rs"]
mod mcp_handoff;
