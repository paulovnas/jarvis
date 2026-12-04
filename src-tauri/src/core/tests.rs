use super::*;

#[test]
fn legacy_opendesign_manifest_preserves_content_without_active_design_component() {
    let home = tempfile::tempdir().unwrap();
    let package = root(home.path()).join("open-design/legacy");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("DESIGN.md"), "Existing user design decisions").unwrap();
    fs::write(
        root(home.path()).join("manifest.json"),
        serde_json::json!({
            "installations": {"open-design": {
                "version": "1.0.0", "directory": "open-design/legacy", "files": ["DESIGN.md"]
            }}
        })
        .to_string(),
    )
    .unwrap();
    let manifest = read_manifest(home.path()).unwrap();
    assert!(manifest
        .installations
        .contains_key(&ComponentId::OpenDesign));
    assert!(installed(home.path(), ComponentId::OpenDesign).is_ok());
    assert!(ComponentId::LEGACY.contains(&ComponentId::OpenDesign));
    assert!(!ComponentId::ALL.contains(&ComponentId::OpenDesign));
    let snapshot = CoreState::default().snapshot(home.path()).unwrap();
    assert!(!snapshot.ready);
    assert!(!snapshot
        .items
        .iter()
        .any(|item| item.id == ComponentId::OpenDesign));
    assert!(!snapshot
        .items
        .iter()
        .any(|item| item.id == ComponentId::Impeccable));
    save_manifest(home.path(), &manifest).unwrap();
    assert_eq!(
        read_manifest(home.path()).unwrap().installations[&ComponentId::OpenDesign].directory,
        "open-design/legacy"
    );
    assert_eq!(
        fs::read_to_string(package.join("DESIGN.md")).unwrap(),
        "Existing user design decisions"
    );
}

#[test]
fn requires_structural_discovery_without_requiring_video_packages() {
    let home = tempfile::tempdir().unwrap();
    let mut manifest = Manifest::default();
    assert!(require_ready(home.path()).is_err());
    for id in ComponentId::ALL {
        let directory = format!("{}/test", id.key());
        let path = root(home.path()).join(&directory);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("verified"), "ok").unwrap();
        if id == ComponentId::Ponytail {
            ponytail::tests::fixture_package(&path, "1.0.0");
        }
        if id == ComponentId::Comfyui {
            comfyui::tests::fixture(&path);
        }
        if id == ComponentId::Graft {
            graft::fixture(&path);
        }
        manifest.installations.insert(
            id,
            Installation {
                version: if id == ComponentId::Graft {
                    install::GRAFT_VERSION
                } else {
                    "1.0.0"
                }
                .into(),
                directory,
                files: vec!["verified".into()],
            },
        );
        save_manifest(home.path(), &manifest).unwrap();
        let essentials_installed = ComponentId::ALL
            .into_iter()
            .filter(|component| component.required())
            .all(|component| manifest.installations.contains_key(&component));
        assert_eq!(require_ready(home.path()).is_ok(), essentials_installed);
    }
    assert!(require_ready(home.path()).is_ok());
    let state = CoreState::default();
    state
        .data
        .lock()
        .unwrap()
        .latest
        .insert(ComponentId::ContextMode, "1.0.1".into());
    let snapshot = state.snapshot(home.path()).unwrap();
    assert!(snapshot.ready);
    assert!(
        !snapshot
            .items
            .iter()
            .find(|item| item.id == ComponentId::Context7)
            .unwrap()
            .configured
    );
    assert!(snapshot.items[0].update_available);
    assert!(state
        .data
        .lock()
        .unwrap()
        .update_latest(
            ComponentId::ContextMode,
            Err(error("O GitHub atingiu o limite temporário de consultas.")),
        )
        .is_err());
    let snapshot = state.snapshot(home.path()).unwrap();
    assert!(snapshot.ready);
    assert!(snapshot.items.iter().all(|item| item.error.is_none()));
    assert_eq!(snapshot.items[0].latest_version.as_deref(), Some("1.0.1"));
    let graft = manifest.installations.remove(&ComponentId::Graft).unwrap();
    save_manifest(home.path(), &manifest).unwrap();
    assert!(require_ready(home.path()).is_err());
    manifest.installations.insert(ComponentId::Graft, graft);
    manifest.installations.remove(&ComponentId::Openmontage);
    save_manifest(home.path(), &manifest).unwrap();
    assert!(require_ready(home.path()).is_ok());
    assert!(state.snapshot(home.path()).unwrap().ready);
    fs::remove_file(root(home.path()).join("ponytail/test/verified")).unwrap();
    assert!(!state.snapshot(home.path()).unwrap().ready);
    assert!(require_ready(home.path()).is_err());
}

#[test]
fn installation_cancel_targets_the_current_component_and_guard_clears_ownership() {
    let core = CoreState::default();
    let operation = core.begin_installation(ComponentId::Comfyui).unwrap();
    core.cancel_installation(ComponentId::Lsp).unwrap();
    assert!(!*operation.signal.borrow());
    core.cancel_installation(ComponentId::Comfyui).unwrap();
    assert!(*operation.signal.borrow());
    drop(operation);
    assert!(core.cancellation.lock().unwrap().is_none());
}
#[test]
fn successful_version_discovery_preserves_installation_errors() {
    let mut data = StateData::default();
    data.errors
        .insert(ComponentId::ContextMode, "Instalação incompleta".into());
    let release = serde_json::from_value(serde_json::json!({
        "tag_name":"v1.2.0", "assets":[], "draft":false, "prerelease":false
    }))
    .unwrap();
    data.update_latest(ComponentId::ContextMode, Ok(release))
        .unwrap();
    assert_eq!(data.latest[&ComponentId::ContextMode], "1.2.0");
    assert_eq!(
        data.errors[&ComponentId::ContextMode],
        "Instalação incompleta"
    );
}
#[test]
fn version_comparison_is_semantic_and_invalid_manifests_fail_closed() {
    assert!(newer("1.0.10", "1.0.9"));
    assert!(!newer("1.0.2", "1.0.10"));
    assert!(!newer("bad", "1.0.0"));
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(root(home.path())).unwrap();
    fs::write(root(home.path()).join("manifest.json"), "{").unwrap();
    let snapshot = CoreState::default().snapshot(home.path()).unwrap();
    assert!(!snapshot.ready);
    assert!(snapshot
        .items
        .iter()
        .all(|item| item.health_error.is_some()));
    let install = Installation {
        version: "1.0.0".into(),
        directory: "../escape".into(),
        files: vec!["file".into()],
    };
    assert!(install.path(home.path()).is_err());
}
#[test]
fn preflight_routes_http_without_blocking_regular_mutations() {
    assert!(hooks::pre_tool(
        "bash",
        &serde_json::json!({"command":"curl https://example.com"})
    )
    .is_some());
    assert!(hooks::pre_tool("bash", &serde_json::json!({"command":"git status"})).is_none());
    assert!(hooks::pre_tool("edit", &serde_json::json!({"newText":"curl url"})).is_none());
}

#[cfg(windows)]
#[test]
fn installation_path_is_spawnable_and_not_a_verbatim_path() {
    // fs::canonicalize() yields a \\?\ verbatim path on Windows. node's module
    // loader cannot realpath it (EISDIR on "C:") and CreateProcessW rejects the
    // mixed-separator form node_path() builds, so the Core never starts. path()
    // must hand callers a plain Win32 path that Command and node both accept.
    let home = tempfile::tempdir().unwrap();
    let directory = "context7/probe";
    let package = root(home.path()).join(directory);
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("verified"), b"ok").unwrap();
    let record = Installation {
        version: "1.0.0".into(),
        directory: directory.into(),
        files: vec!["verified".into()],
    };
    let resolved = record.path(home.path()).unwrap();
    assert!(
        !resolved.to_string_lossy().starts_with(r"\\?\"),
        "{resolved:?} is a verbatim path"
    );
    assert!(resolved.join("verified").is_file());
    assert!(record.validate(home.path(), ComponentId::Context7).is_ok());
}

#[tokio::test]
#[ignore = "Downloads official Core releases into an isolated temporary home"]
async fn official_installation_smoke() {
    let home = tempfile::tempdir().unwrap();
    for id in ComponentId::ALL {
        let version = install::install(
            home.path(),
            id,
            |stage| eprintln!("{}: {stage}", id.key()),
            |_| {},
        )
        .await
        .unwrap();
        assert!(!version.is_empty());
    }
    assert!(!CoreState::default().snapshot(home.path()).unwrap().ready);
    assert!(CoreState::default()
        .snapshot(home.path())
        .unwrap()
        .items
        .iter()
        .all(|item| item.installed));
}

#[tokio::test]
#[ignore = "Downloads the official Context-mode release and private runtime into a temporary home"]
async fn official_context_mode_v2_installation_passes_jarvis_probes() {
    let home = tempfile::tempdir().unwrap();
    let id = ComponentId::ContextMode;
    let version = install::install(
        home.path(),
        id,
        |stage| eprintln!("Context-mode: {stage}"),
        |_| {},
    )
    .await
    .unwrap();
    assert!(context::uses_v2(&version));
    let record = installed(home.path(), id).unwrap();
    assert_eq!(record.version, version);
    assert!(record
        .files
        .iter()
        .any(|file| file == "node_modules/context-mode/hook.mjs"));
}

#[test]
fn retired_component_records_remain_readable_without_blocking_core() {
    let home = tempfile::tempdir().unwrap();
    let mut manifest = Manifest::default();
    for id in [
        ComponentId::Impeccable,
        ComponentId::Openmontage,
        ComponentId::Hyperframes,
        ComponentId::Audiovisual,
    ] {
        manifest.installations.insert(
            id,
            Installation {
                version: "1.0.0".into(),
                directory: format!("{}/old", id.key()),
                files: vec!["old".into()],
            },
        );
    }
    fs::create_dir_all(root(home.path())).unwrap();
    save_manifest(home.path(), &manifest).unwrap();
    let restored = read_manifest(home.path()).unwrap();
    assert_eq!(restored.installations.len(), 4);
    assert!(ComponentId::ALL
        .iter()
        .all(|id| !restored.installations.contains_key(id)));
}
