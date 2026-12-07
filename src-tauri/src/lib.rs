// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
mod agent;
mod app_exit;
#[cfg(target_os = "macos")]
mod app_menu;
mod artifacts;
mod auxiliary_windows;
mod background;
mod backup;
mod bots;
mod claude;
mod companion;
mod core;
mod data_dir;
mod desktop;
mod diagnostics;
mod hooks;
mod http_client;
mod library;
mod mcp;
mod model_bindings;
mod muse;
mod openai_codex;
mod optional_tools;
mod persistence;
mod plugins;
mod remote;
#[cfg_attr(target_os = "linux", path = "secrets_linux.rs")]
mod secrets;
mod self_development;
mod skills;
mod system;
mod updater;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod windows_tray;

fn application_context() -> tauri::Context {
    // Generate the embedded macOS Info.plist once per crate. The optional
    // browser probe customizes its own returned context without a second macro.
    tauri::generate_context!()
}

#[derive(Default)]
struct BotServices {
    ready: std::sync::atomic::AtomicBool,
    initialization: std::sync::Mutex<()>,
}

pub(crate) fn bot_services_active(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    app.try_state::<BotServices>()
        .is_some_and(|services| services.ready.load(std::sync::atomic::Ordering::Acquire))
}

pub(crate) fn activate_bot_services(app: &tauri::AppHandle) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    use tauri::Manager;
    let services = app.state::<BotServices>();
    let _guard = services
        .initialization
        .lock()
        .map_err(|error| error.to_string())?;
    if services.ready.load(Ordering::Acquire) {
        return Ok(());
    }
    let home = app.path().home_dir().map_err(|error| error.to_string())?;
    let agent = app.state::<agent::AgentState>();
    let terminals = &agent.terminals;
    match terminals.configure(&home, app.state::<persistence::AppState>().inner().clone()) {
        Ok(()) => {
            if let Err(error) = terminals.restore(agent::terminals::events(app.clone())) {
                eprintln!(
                    "Não foi possível restaurar os terminais: {}",
                    error.message()
                );
            }
        }
        Err(error) => eprintln!(
            "Não foi possível configurar os terminais: {}",
            error.message()
        ),
    }
    services.ready.store(true, Ordering::Release);
    companion::setup(app);
    #[cfg(all(
        feature = "browser-probe",
        any(target_os = "macos", target_os = "linux", target_os = "windows")
    ))]
    agent::browser::probe::observe_companion(app);
    remote::setup(app);
    Ok(())
}

#[cfg(feature = "browser-probe")]
pub fn run_browser_probe() {
    initialize_tls();
    agent::browser::probe::run();
}

fn initialize_tls() {
    // HTTP and WebSocket dependencies enable different providers; choose one
    // before either client runs. An existing process default is preserved.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn main_only(invoke: tauri::ipc::Invoke, handler: fn(tauri::ipc::Invoke) -> bool) -> bool {
    use tauri::Manager;
    let window = invoke.message.webview();
    let label = window.label();
    let command = invoke.message.command();
    let allowed = application_command_allowed(label, command)
        && (label != "companion"
            || !companion::dock::scoped_command(command)
            || companion::dock::command_targets_selection(
                window.app_handle(),
                invoke.message.payload(),
            ));
    if !allowed {
        invoke
            .resolver
            .reject("This command is unavailable in this window.");
        return true;
    }
    handler(invoke)
}

fn application_command_allowed(label: &str, command: &str) -> bool {
    label == "main"
        || auxiliary_windows::command_allowed(label, command)
        || (label == "companion"
            && (companion::dock::scoped_command(command)
                || matches!(
                    command,
                    "get_accent_color"
                        | "get_companion_dock"
                        | "save_companion_dock"
                        | "open_companion_dock_chat"
                        | "get_companion_roster"
                        | "get_companion_snapshot"
                        | "get_agent_activity"
                        | "set_companion_expanded"
                        | "companion_set_hit_rect"
                        | "companion_set_interacting"
                        | "companion_start_drag"
                        | "companion_finish_drag"
                )))
}

#[cfg(test)]
mod companion_policy_tests {
    use super::application_command_allowed;
    #[test]
    fn auxiliary_window_has_only_its_commands_and_browser_tabs_have_none() {
        assert!(application_command_allowed(
            "main",
            "save_system_preferences"
        ));
        assert!(application_command_allowed("main", "save_bot_model"));
        for command in [
            "get_accent_color",
            "get_companion_dock",
            "save_companion_dock",
            "open_companion_dock_chat",
            "get_companion_roster",
            "get_agent_activity",
            "companion_set_hit_rect",
            "companion_start_drag",
            "companion_finish_drag",
            "start_agent_turn",
            "subscribe_chat",
            "set_chat_reaction",
            "list_chat_message_receipts",
            "mark_chat_messages_seen",
            "answer_workflow_question",
        ] {
            assert!(application_command_allowed("companion", command));
            assert!(!application_command_allowed("browser-1", command));
        }
        for command in [
            "save_accent_color",
            "save_system_preferences",
            "browser_command",
            "get_chat",
            "send_companion_message",
            "clear_companion_chat",
            "get_bots_snapshot",
            "save_bot_model",
            "run_shell",
            "disconnect_provider_account",
        ] {
            assert!(!application_command_allowed("companion", command));
            assert!(!application_command_allowed("other", command));
        }
    }

    #[test]
    fn settings_and_about_keep_separate_application_permissions() {
        assert!(application_command_allowed("main", "open_auxiliary_window"));
        assert!(application_command_allowed(
            "settings",
            "save_system_preferences"
        ));
        assert!(application_command_allowed("settings", "save_accent_color"));
        assert!(!application_command_allowed("about", "save_accent_color"));
        assert!(application_command_allowed(
            "settings",
            "mutate_workflow_catalog"
        ));
        assert!(application_command_allowed("about", "check_app_update"));
        assert!(application_command_allowed("about", "install_app_update"));
        for label in ["settings", "about", "browser-1", "remote", "other"] {
            assert!(!application_command_allowed(label, "start_agent_turn"));
            assert!(!application_command_allowed(label, "browser_command"));
            assert!(!application_command_allowed(
                label,
                "capture_self_development_incident"
            ));
        }
        assert!(!application_command_allowed(
            "about",
            "save_system_preferences"
        ));
        assert!(!application_command_allowed(
            "browser-1",
            "open_auxiliary_window"
        ));
    }
}
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg(target_os = "linux")]
fn initialize_linux_async_runtime() {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        // Native tool polling exceeds Tokio's default 2 MiB stack in Linux debug builds.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_stack_size(8 * 1024 * 1024)
            .enable_all()
            .build()
            .expect("Failed to initialize the Linux async runtime");
        tauri::async_runtime::set(runtime.handle().clone());
        runtime
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    initialize_tls();
    let builder = tauri::Builder::default().runtime(tauri_runtime_cef::Cef::default());
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        use tauri::Manager;
        diagnostics::record_single_instance_conflict();
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    builder
        .manage(desktop::DesktopState::default())
        .manage(companion::CompanionState::default())
        .manage(core::CoreState::default())
        .manage(persistence::AppState::default())
        .manage(openai_codex::OpenAiCodexState::default())
        .manage(claude::ClaudeState::default())
        .manage(muse::MuseState::default())
        .manage(agent::AgentState::default())
        .manage(agent::remote::RuntimeState::default())
        .manage(remote::RemoteState::default())
        .manage(agent::knowledge::generation::KnowledgeJobs::default())
        .manage(agent::learning::capture::LearningJobs::default())
        .manage(agent::browser::BrowserState::default())
        .manage(agent::computer::ComputerState::default())
        .manage(agent::browser::extension::ExtensionState::default())
        .manage(http_client::HttpState::default())
        .manage(agent::dashboard::DashboardState::default())
        .manage(mcp::McpState::default())
        .manage(plugins::commands::PluginsState::default())
        .manage(updater::UpdateState::default())
        .manage(app_exit::ExitState::default())
        .manage(system::SystemState::default())
        .manage(BotServices::default())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            #[cfg(target_os = "linux")]
            initialize_linux_async_runtime();
            use tauri::Manager;
            let home = app.path().home_dir()?;
            let profile = data_dir::configure(&app.config().identifier)?;
            let lease = data_dir::Lease::acquire(&home, profile)?;
            debug_assert_eq!(lease.root(), data_dir::root(&home));
            let diagnostics =
                diagnostics::initialize(lease.root(), &app.package_info().version.to_string());
            agent::telemetry::initialize(lease.root(), &app.package_info().version.to_string());
            app.state::<agent::AgentState>()
                .setup_execution_grants(lease.root())
                .map_err(std::io::Error::other)?;
            if !app.manage(lease) {
                return Err(std::io::Error::other(
                    "O controle exclusivo do diretório de dados já foi configurado.",
                )
                .into());
            }
            if !app.manage(diagnostics) {
                return Err(
                    std::io::Error::other("O diagnóstico local já foi configurado.").into(),
                );
            }
            desktop::setup(app)?;
            app.state::<mcp::McpState>()
                .configure_apps(plugins::apps::Context {
                    state: app.state::<persistence::AppState>().inner().clone(),
                    oauth: app
                        .state::<openai_codex::OpenAiCodexState>()
                        .inner()
                        .clone(),
                    home: home.clone(),
                });
            skills::setup(&home).map_err(|error| std::io::Error::other(error.message))?;
            core::health::start_monitor(app.handle());
            system::setup(app.handle())?;
            let cleanup_state = app.state::<persistence::AppState>().inner().clone();
            let cleanup_oauth = app.state::<openai_codex::OpenAiCodexState>().inner().clone();
            let cleanup_home = home.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = cleanup_oauth.remove_retired_credentials(&cleanup_state, &cleanup_home);
            });
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            windows_tray::install(app.handle())?;
            if app
                .state::<persistence::AppState>()
                .with_connection(&home, |db| bots::migration_completed(db))?
            {
                activate_bot_services(app.handle()).map_err(std::io::Error::other)?;
            }
            agent::browser::extension::start_if_configured(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            desktop::on_window_event(window, event);
            companion::on_window_event(window, event);
        })
        .invoke_handler(|invoke| {
            // Remote child views must never call privileged application commands,
            // even if a site navigates to a local URL matching the development origin.
            let handler: fn(tauri::ipc::Invoke) -> bool = tauri::generate_handler![
                bots::get_bots_snapshot,
                bots::migrate_bots,
                bots::save_bot,
                bots::save_bot_model,
                bots::save_bot_group,
                bots::save_bot_section,
                bots::delete_bot,
                bots::delete_bot_section,
                bots::open_bot_conversation,
                bots::open_project_bot_chat,
                bots::navigation::move_bot_sidebar_entry,
                bots::navigation::move_bot_sidebar_section,
                bots::navigation::collapse_bot_section,
                artifacts::list_project_artifacts,
                artifacts::read_project_artifact,
                artifacts::import_project_artifact,
                artifacts::export_project_artifact,
                auxiliary_windows::open_auxiliary_window,
                remote::get_remote_status,
                remote::set_remote_enabled,
                remote::refresh_remote_pairing,
                remote::revoke_remote_device,
                companion::get_companion_snapshot,
                companion::dock::get_companion_dock,
                companion::dock::save_companion_dock,
                companion::dock::open_companion_dock_chat,
                bots::get_companion_roster,
                companion::ack_companion_item,
                companion::get_companion_usage,
                companion::get_companion_sound,
                companion::set_companion_sound,
                companion::companion_set_hit_rect,
                companion::set_companion_expanded,
                companion::set_companion_bubble,
                companion::companion_start_drag,
                companion::companion_move_horizontal,
                companion::companion_finish_drag,
                companion::companion_set_interacting,
                companion::companion_open_conversation,
                companion::companion_answer_question,
                companion::companion_pause_question,
                agent::companion_chat::get_companion_chat,
                agent::companion_chat::send_companion_message,
                agent::companion_chat::confirm_companion_project,
                agent::companion_chat::get_companion_conversations,
                agent::companion_chat::stop_companion_chat,
                agent::companion_chat::clear_companion_chat,
                agent::companion_chat::clear_bot_chat,
                agent::companion_chat::get_companion_models,
                http_client::get_project_http_settings,
                http_client::save_project_http_settings,
                http_client::get_http_snapshot,
                http_client::save_http_draft,
                http_client::close_http_draft,
                http_client::save_http_request,
                http_client::delete_http_request,
                http_client::send_http_request,
                http_client::cancel_http_request,
                http_client::get_http_result,
                http_client::save_http_response,
                http_client::import_http_file,
                http_client::export_project_http,
                http_client::import_project_http,
                agent::browser::get_browser_tabs,
                agent::browser::browser_command,
                agent::browser::set_browser_viewport,
                agent::browser::extension::get_browser_extension_status,
                agent::browser::extension::prepare_browser_extension,
                agent::browser::extension::open_browser_extension_directory,
                agent::browser::extension::revoke_browser_extension,
                agent::browser::extension::open_browser_application,
                greet,
                agent::knowledge::get_project_knowledge,
                agent::learning::get_project_learning,
                agent::learning::set_project_learning,
                agent::learning::save_project_lesson,
                agent::learning::delete_project_lesson,
                agent::learning::export_project_learning,
                agent::learning::preview_project_learning_import,
                agent::learning::import_project_learning,
                agent::knowledge::save_project_knowledge,
                agent::knowledge::link_project_knowledge,
                agent::knowledge::import_project_knowledge,
                agent::knowledge::generation::generate_project_knowledge,
                agent::knowledge::generation::cancel_project_knowledge_generation,
                claude::get_claude_runtime,
                claude::refresh_claude_runtime,
                claude::get_claude_usage,
                system::save_claude_provider_preferences,
                muse::get_muse_runtime,
                muse::refresh_muse_runtime,
                muse::get_muse_usage,
                muse::start_muse_login,
                muse::cancel_muse_login,
                muse::disconnect_muse_account,
                system::set_muse_preferences,
                system::get_system_preferences,
                system::get_accent_color,
                system::save_accent_color,
                system::save_system_preferences,
                agent::prompt_refinement::refine_chat_prompt,
                agent::prompt_refinement::cancel_chat_prompt_refinement,
                agent::message_prediction::get_chat_prediction,
                agent::message_prediction::dismiss_chat_prediction,
                system::test_system_notification,
                optional_tools::get_optional_tools_status,
                optional_tools::install_optional_tool,
                backup::export_settings_backup,
                backup::inspect_settings_backup,
                backup::import_settings_backup,
                system::unread::get_unread_conversations,
                system::unread::mark_conversation_read,
                updater::check_app_update,
                app_exit::get_app_shutdown_status,
                app_exit::get_pending_app_exit,
                app_exit::confirm_app_exit,
                app_exit::cancel_app_exit,
                updater::install_app_update,
                core::get_core_status,
                core::check_core_updates,
                core::install_core_component,
                core::cancel_core_installation,
                core::health::diagnose_core,
                agent::resource_updates::review_resource_updates,
                core::health::repair_core_component,
                diagnostics::get_diagnostic_summary,
                self_development::get_self_development_status,
                self_development::set_self_development_enabled,
                self_development::list_self_development_sources,
                self_development::capture_self_development_incident,
                self_development::list_self_development_incidents,
                self_development::delete_self_development_incident,
                diagnostics::check_database_integrity,
                diagnostics::export_diagnostic_bundle,
                agent::telemetry::export_harness_trace,
                agent::telemetry::get_harness_report,
                core::context7::configure_context7,
                desktop::get_desktop_layout,
                desktop::save_desktop_layout,
                skills::list_skills,
                skills::set_skills_agents,
                skills::set_skill_enabled,
                skills::delete_skill,
                skills::get_skill_detail,
                skills::browse_skill_marketplace,
                skills::get_marketplace_skill,
                skills::get_skill_cache_status,
                skills::clear_skill_cache,
                skills::install_marketplace_skill,
                skills::check_skill_updates,
                skills::update_skills,
                mcp::list_mcp_servers,
                mcp::get_mcp_config,
                mcp::save_mcp_server,
                mcp::set_mcp_enabled,
                mcp::delete_mcp_server,
                mcp::runtime::test_mcp_server,
                hooks::list_hooks,
                hooks::save_hook,
                hooks::delete_hook,
                plugins::commands::list_plugins,
                plugins::commands::preview_plugin_change,
                plugins::commands::apply_plugin_change,
                plugins::commands::cancel_plugin_change,
                mcp::oauth::start_mcp_oauth,
                mcp::oauth::wait_mcp_oauth,
                mcp::oauth::cancel_mcp_oauth,
                mcp::oauth::mcp_oauth_status,
                mcp::oauth::disconnect_mcp_oauth,
                mcp::plugin_mcp_requirements,
                mcp::configure_plugin_mcp,
                persistence::get_app_config,
                persistence::complete_onboarding,
                agent::web_search::get_web_search_config,
                agent::vision::get_vision_config,
                agent::vision::set_vision_config,
                agent::image_generation::get_image_generation_config,
                agent::image_generation::set_image_generation_config,
                agent::publication::get_project_publication_settings,
                agent::publication::save_project_publication_settings,
                agent::attachments::import_chat_attachments,
                agent::attachments::get_chat_attachment_image,
                agent::attachments::save_chat_image,
                agent::computer::commands::get_computer_use_status,
                agent::computer::commands::list_computer_apps,
                agent::computer::commands::request_computer_permission,
                agent::computer::commands::set_computer_use_mode,
                agent::computer::commands::authorize_computer_app,
                agent::computer::commands::revoke_computer_app,
                agent::computer::commands::stop_computer_use,
                agent::response_export::save_markdown_document,
                agent::web_search::set_web_search_config,
                library::get_library_snapshot,
                library::global::create_global_conversation,
                library::global::move_global_conversation,
                library::global::change_global_directory,
                agent::workflow::catalog::permissions::get_agent_tool_permissions,
                library::open_project_directory,
                library::repositories::get_project_repositories,
                library::repositories::save_project_repository,
                library::repositories::delete_project_repository,
                library::open_conversation_path,
                library::files::list_project_directory,
                library::files::read_project_file,
                library::files::get_project_video,
                library::files::save_project_video,
                library::files::open_project_video,
                library::add_project,
                library::create_conversation,
                library::update_project,
                library::rename_conversation,
                library::delete_library_item,
                library::select_library_item,
                library::get_conversation,
                agent::dashboard::get_project_metrics,
                core::beads::dashboard::get_project_beads,
                core::beads::dashboard::get_bead_detail,
                core::beads::dashboard::add_bead_comment,
                core::beads::dashboard::close_conversation_plan,
                core::beads::migration::get_project_beads_import_status,
                core::beads::migration::import_project_beads,
                agent::get_chat,
                agent::reactions::list_chat_reactions,
                agent::reactions::set_chat_reaction,
                agent::message_receipts::list_chat_message_receipts,
                agent::message_receipts::mark_chat_messages_seen,
                agent::subscribe_chat,
                agent::terminals::get_terminal_activity,
                agent::terminals::list_project_terminals,
                agent::terminals::create_project_terminal,
                agent::terminals::read_project_terminal,
                agent::terminals::write_project_terminal,
                agent::terminals::resize_project_terminal,
                agent::terminals::rename_project_terminal,
                agent::terminals::close_project_terminal,
                agent::workflow::get_workflow,
                agent::workflow::catalog::get_workflow_catalog,
                agent::workflow::catalog::mutate_workflow_catalog,
                agent::workflow::validation::decide_workflow_validation,
                agent::workflow::validation::submit_workflow_validation,
                agent::workflow::settings::get_agent_models,
                agent::workflow::settings::get_agent_instructions,
                agent::workflow::settings::set_agent_model,
                agent::workflow::settings::chat::get_chat_agent_models,
                agent::workflow::settings::chat::set_chat_agent_model,
                agent::workflow::get_workflow_transcript,
                agent::workflow::approve_workflow_tool,
                agent::workflow::answer_workflow_question,
                agent::workflow::pause_workflow_question,
                agent::workflow::answer_workflow_authoring,
                agent::history::get_chat_history,
                agent::history::get_chat_tool_call,
                agent::cleanup::preview_chat_cleanup,
                agent::cleanup::cleanup_old_chats,
                agent::journal_maintenance::get_journal_maintenance_status,
                agent::journal_maintenance::optimize_journals,
                agent::get_agent_activity,
                agent::start_agent_turn,
                agent::resume_agent_queue,
                agent::retry_agent_turn,
                agent::resume_interrupted_workflow,
                agent::maintenance::compact_agent_context,
                agent::queue::remove_queued_message,
                agent::queue::delete_queued_message,
                agent::queue::reorder_queued_messages,
                agent::queue::send_queued_message_now,
                agent::diffs::get_agent_file_diff,
                agent::diffs::get_agent_file_changes,
                agent::cancel_agent_turn,
                agent::approve_agent_tool,
                agent::list_execution_grants,
                agent::revoke_execution_grant,
                agent::questions::answer_agent_question,
                agent::questions::pause_agent_question,
                agent::authoring::answer_agent_authoring,
                openai_codex::list_provider_accounts,
                openai_codex::refresh_provider_models,
                openai_codex::set_provider_model_enabled,
                openai_codex::custom::save_custom_provider,
                openai_codex::opencode_go::save_opencode_go_provider,
                openai_codex::opencode_go::free_models::get_opencode_go_free_models,
                openai_codex::custom::discovery::lookup_custom_model,
                openai_codex::custom::catalog::discover_custom_models,
                openai_codex::set_provider_enabled,
                openai_codex::display_name::set_provider_display_name,
                openai_codex::usage::get_provider_usage,
                openai_codex::usage::set_provider_usage_visibility,
                openai_codex::usage::set_provider_usage_alert,
                openai_codex::begin_openai_codex_connection,
                openai_codex::begin_xai_oauth_connection,
                openai_codex::reauthorize_provider_account,
                openai_codex::wait_openai_codex_connection,
                openai_codex::cancel_openai_codex_connection,
                disconnect_provider_account,
                agent::provider_links::get_provider_removal_plan,
                agent::provider_links::get_provider_model_references,
                agent::provider_links::clear_chat_model_binding
            ];
            main_only(invoke, handler)
        })
        .build(application_context())
        .expect("error while building tauri application")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &event {
                use tauri::Manager;
                // A visible companion does not mean the user's main window is visible.
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                if app_exit::request(app) {
                    api.prevent_exit();
                }
            } else if matches!(event, tauri::RunEvent::Exit) && !app_exit::prepared(app) {
                // Native macOS Quit can emit Exit without an ExitRequested event.
                if let Err(error) = prepare_exit(app) {
                    eprintln!("Falha ao finalizar os serviços do Mutira: {error}");
                }
            }
        });
}

// The Windows installer can fail after its exit hook, so keep background
// services and the normal exit confirmation available until it actually exits.
pub(crate) fn prepare_exit_for_installer(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    desktop::flush(app);
    app.state::<agent::AgentState>()
        .terminals
        .shutdown()
        .map_err(|error| error.message().to_owned())
}

pub(crate) fn prepare_exit(app: &tauri::AppHandle) -> Result<(), String> {
    prepare_exit_with_reason(app, diagnostics::ShutdownReason::UserExit)
}

pub(crate) fn prepare_exit_for_update(app: &tauri::AppHandle) -> Result<(), String> {
    prepare_exit_with_reason(app, diagnostics::ShutdownReason::Update)
}

fn prepare_exit_with_reason(
    app: &tauri::AppHandle,
    reason: diagnostics::ShutdownReason,
) -> Result<(), String> {
    use tauri::Manager;
    desktop::flush(app);
    if let Ok(home) = app.path().home_dir() {
        app.state::<agent::AgentState>().finish_hook_sessions(&home);
    }
    shutdown_services(
        &app.state::<system::SystemState>(),
        &app.state::<agent::AgentState>(),
    )?;
    app.state::<remote::RemoteState>().shutdown();
    app_exit::allow(app);
    diagnostics::finish(reason);
    Ok(())
}

fn shutdown_services(
    system: &system::SystemState,
    agent: &agent::AgentState,
) -> Result<(), String> {
    agent
        .terminals
        .shutdown()
        .map_err(|error| error.message().to_owned())?;
    system.shutdown();
    Ok(())
}

#[tauri::command]
async fn disconnect_provider_account(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, openai_codex::OpenAiCodexState>,
    alias: String,
    revision: String,
    replacements: Vec<agent::provider_links::Replacement>,
) -> Result<agent::provider_links::RemovalResult, openai_codex::ProviderError> {
    agent::provider_links::remove(
        app,
        persistence_state.inner().clone(),
        oauth_state.inner().clone(),
        alias,
        revision,
        replacements,
    )
    .await
}
