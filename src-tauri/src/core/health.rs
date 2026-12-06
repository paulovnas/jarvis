//! Local health checks and scoped recovery. Network availability is not Core health.
use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Serialize)]
pub struct Check {
    pub(crate) label: String,
    pub(crate) passed: bool,
    pub(super) message: String,
}
impl Check {
    pub(super) fn result(label: &str, result: Result<(), CoreError>, success: &str) -> Self {
        Self {
            label: label.into(),
            passed: result.is_ok(),
            message: result.err().map_or_else(|| success.into(), |e| e.message),
        }
    }
}

const RECEIPT: &str = "jarvis-installation.json";

pub(super) fn save_receipt(
    home: &Path,
    id: ComponentId,
    record: &Installation,
) -> Result<(), CoreError> {
    let path = package_path(home, id, record)?;
    let mut file = tempfile::NamedTempFile::new_in(&path)?;
    file.write_all(&serde_json::to_vec(record).map_err(|_| error("Registro inválido."))?)?;
    file.as_file().sync_all()?;
    file.persist(path.join(RECEIPT))
        .map_err(|_| error("Não foi possível salvar o registro de recuperação."))?;
    Ok(())
}

// Only generation directories belonging to this component may be repaired or removed.
fn package_path(home: &Path, id: ComponentId, record: &Installation) -> Result<PathBuf, CoreError> {
    let relative_path = Path::new(&record.directory);
    if !relative(&record.directory)
        || relative_path.components().count() != 2
        || relative_path
            .components()
            .next()
            .and_then(|p| p.as_os_str().to_str())
            != Some(id.key())
    {
        return Err(error("Pasta do componente fora do local esperado."));
    }
    let base = root(home);
    let component = base.join(id.key());
    let path = base.join(relative_path);
    for directory in [&base, &component, &path] {
        if fs::symlink_metadata(directory)?.file_type().is_symlink() {
            return Err(error("O reparo não aceita atalhos nas pastas do Core."));
        }
    }
    let canonical = fs::canonicalize(&path)?;
    if !canonical.starts_with(fs::canonicalize(base)?) {
        return Err(error("Pasta do Core inválida."));
    }
    Ok(canonical)
}

fn recover_manifest(home: &Path) -> Result<(), CoreError> {
    let path = root(home).join("manifest.json");
    if path.exists() && read_manifest(home).is_ok() {
        return Ok(());
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(cause) => return Err(cause.into()),
    };
    let mut recovered = Manifest::default();
    // Preserve individually parseable entries when one entry broke the whole manifest.
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        for id in ComponentId::ALL.into_iter().chain(ComponentId::LEGACY) {
            if let Ok(record) =
                serde_json::from_value::<Installation>(value["installations"][id.key()].clone())
            {
                recovered.installations.insert(id, record);
            }
        }
    }
    for id in ComponentId::ALL.into_iter().chain(ComponentId::LEGACY) {
        if recovered.installations.contains_key(&id) {
            continue;
        }
        let Ok(entries) = fs::read_dir(root(home).join(id.key())) else {
            continue;
        };
        let mut candidates = Vec::new();
        for entry in entries.flatten() {
            let Ok(bytes) = fs::read(entry.path().join(RECEIPT)) else {
                continue;
            };
            let Ok(record) = serde_json::from_slice::<Installation>(&bytes) else {
                continue;
            };
            if package_path(home, id, &record).ok().as_ref()
                != fs::canonicalize(entry.path()).ok().as_ref()
                || record.validate(home, id).is_err()
            {
                continue;
            }
            candidates.push(record);
        }
        candidates.sort_by(|a, b| {
            semver::Version::parse(&a.version)
                .ok()
                .cmp(&semver::Version::parse(&b.version).ok())
                .then_with(|| a.directory.cmp(&b.directory))
        });
        if let Some(record) = candidates.pop() {
            recovered.installations.insert(id, record);
        }
    }
    // Keep the damaged bytes and every package on disk, even if no receipt is recoverable.
    if path.exists() {
        let mut backup = tempfile::Builder::new()
            .prefix("manifest-damaged-")
            .suffix(".json")
            .tempfile_in(root(home))?;
        backup.write_all(&bytes)?;
        backup.as_file().sync_all()?;
        backup
            .keep()
            .map_err(|_| error("Não foi possível preservar o registro original."))?;
    }
    save_manifest(home, &recovered)
}

fn retire_previous(home: &Path, id: ComponentId, old: &Installation) -> Result<(), CoreError> {
    let current = installed(home, id)?;
    if current.directory == old.directory {
        return Err(error("A instalação ativa deve ser preservada."));
    }
    // A damaged or redirected old path is left untouched, never followed outside this package.
    if let Ok(path) = package_path(home, id, old) {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

fn repair_local(home: &Path, id: ComponentId) -> Result<(), CoreError> {
    recover_manifest(home)?;
    let manifest = read_manifest(home)?;
    let record = manifest
        .installations
        .get(&id)
        .ok_or_else(|| error("Pacote ausente. Instale o componente."))?;
    let path = package_path(home, id, record)?;
    #[cfg(unix)]
    for executable in match id {
        ComponentId::ContextMode => vec![
            install::node_path(&path),
            install::node_path(&path).with_file_name("bun"),
        ],
        ComponentId::Context7 => vec![install::node_path(&path)],
        ComponentId::Lsp => vec![install::node_path(&path)],
        ComponentId::Graft => vec![install::node_path(&path)],
        ComponentId::Impeccable => Vec::new(),
        ComponentId::Comfyui => vec![comfyui::python_path(&path)],
        ComponentId::Beads => vec![path.join("bd"), path.join("dolt/bin/dolt")],
        _ => vec![],
    } {
        use std::os::unix::fs::PermissionsExt;
        let target = fs::canonicalize(&executable)?;
        if !target.starts_with(&path) || !target.is_file() {
            return Err(error("Executável fora do pacote."));
        }
        let mut permissions = fs::metadata(&target)?.permissions();
        permissions.set_mode(permissions.mode() | 0o100);
        fs::set_permissions(target, permissions)?;
    }
    if id == ComponentId::ContextMode {
        context::write_adapters(&path, &record.version)?;
    }
    if id == ComponentId::Graft {
        graft::install_assets(&path)?;
    }
    record.validate(home, id)?;
    save_receipt(home, id, record)
}

async fn runtime(home: &Path, id: ComponentId, record: &Installation) -> Result<(), CoreError> {
    let path = record.validate(home, id)?;
    match id {
        ComponentId::ContextMode => context::verify(&path).await,
        ComponentId::Context7 => context7::verify(&path).await,
        ComponentId::Lsp => lsp::verify(&path).await,
        ComponentId::Comfyui => comfyui::verify(&path, &record.version).await,
        ComponentId::Graft => graft::verify(&path).await,
        ComponentId::Impeccable => Err(error(
            "Este componente pertence a uma versão anterior do Mutira.",
        )),
        ComponentId::Beads => {
            for executable in [
                path.join(if cfg!(windows) { "bd.exe" } else { "bd" }),
                path.join(if cfg!(windows) {
                    "dolt/bin/dolt.exe"
                } else {
                    "dolt/bin/dolt"
                }),
            ] {
                let mut command = tokio::process::Command::new(executable);
                command.arg("version").current_dir(&path);
                install::command(command, 20).await?;
            }
            Ok(())
        }
        _ => Ok(()), // validate() parses the full reference-only package contracts.
    }
}

async fn inspect(home: &Path, id: ComponentId) -> Vec<Check> {
    let record = installed(home, id);
    let mut checks = vec![Check::result(
        "Arquivos e recursos",
        record.as_ref().map(|_| ()).map_err(Clone::clone),
        "Integridade verificada",
    )];
    if let Ok(record) = record {
        let result = tokio::time::timeout(Duration::from_secs(90), runtime(home, id, &record))
            .await
            .unwrap_or_else(|_| {
                Err(error(
                    "O componente não respondeu ao diagnóstico. Tente reparar.",
                ))
            });
        checks.push(Check::result(
            "Execução local",
            result,
            "Verificação concluída",
        ));
        // A recovery receipt is best effort; failure to write it must not block a working Core.
        let _ = save_receipt(home, id, &record);
    }
    if id == ComponentId::Context7 {
        checks.push(Check::result(
            "Chave de API",
            context7::verify_credentials(home),
            "Chave disponível no cofre de credenciais",
        ));
    }
    checks
}

pub(crate) async fn verify_update(
    core: &CoreState,
    home: &Path,
    id: ComponentId,
) -> Result<(Option<String>, Vec<Check>), CoreError> {
    let _lock = core
        .install_lock
        .try_lock()
        .map_err(|_| error("Aguarde a operação atual do Core."))?;
    let record = read_manifest(home)?.installations.remove(&id);
    let checks = inspect(home, id).await;
    let current = read_manifest(home)?.installations.remove(&id);
    if record.as_ref().map(|item| &item.directory) != current.as_ref().map(|item| &item.directory) {
        return Err(error("O componente mudou durante a verificação."));
    }
    Ok((current.map(|item| item.version), checks))
}

fn publish(app: &tauri::AppHandle, snapshot: &Snapshot) {
    if !snapshot.ready {
        app.state::<crate::agent::AgentState>()
            .stop_for_core_failure();
    }
    let _ = app.emit("core:changed", snapshot);
}

async fn enforce(
    app: &tauri::AppHandle,
    core: &CoreState,
    home: &Path,
) -> Result<Snapshot, CoreError> {
    let result = core.snapshot_async(home).await;
    if let Ok(snapshot) = &result {
        publish(app, snapshot);
    } else {
        app.state::<crate::agent::AgentState>()
            .stop_for_core_failure();
    }
    result
}

fn diagnostic_result(
    data: &mut StateData,
    snapshot: &mut Snapshot,
    id: ComponentId,
    checks: Vec<Check>,
) {
    if let Some(item) = snapshot.items.iter_mut().find(|item| item.id == id) {
        item.installed = checks.first().is_some_and(|check| check.passed);
        item.configured = item.installed
            && (id != ComponentId::Context7 || checks.last().is_some_and(|check| check.passed));
        item.health_error = checks
            .iter()
            .find(|check| !check.passed)
            .map(|check| check.message.clone());
        if item.installed
            && checks.iter().all(|check| check.passed)
            && item.installed_version.is_some()
            && item.installed_version.as_ref() == data.latest.get(&id)
        {
            data.errors.remove(&id);
            item.error = None;
        }
        item.diagnostics = checks.clone();
        item.stage = None;
        item.download = None;
    }
    data.diagnostics.insert(id, checks);
    data.stages.remove(&id);
    snapshot.ready = snapshot.items.iter().all(|item| {
        !item.id.required() || (item.installed && item.configured && item.health_error.is_none())
    });
}

async fn diagnose_components(
    core: &CoreState,
    home: &Path,
    mut report: impl FnMut(&Snapshot),
) -> Result<Snapshot, CoreError> {
    // Progress reuses this operation's verified state; the final pass still detects tampering.
    let mut snapshot = core.snapshot_async(home).await?;
    core.refresh_updates(&mut snapshot)?;
    report(&snapshot);
    for id in ComponentId::ALL {
        {
            let mut data = core.data.lock().map_err(|_| error("Core indisponível."))?;
            data.stages.insert(id, "Analisando componente".into());
            data.downloads.remove(&id);
        }
        if let Some(item) = snapshot.items.iter_mut().find(|item| item.id == id) {
            item.stage = Some("Analisando componente".into());
            item.download = None;
        }
        core.refresh_updates(&mut snapshot)?;
        report(&snapshot);
        let checks = inspect(home, id).await;
        {
            let mut data = core.data.lock().map_err(|_| error("Core indisponível."))?;
            diagnostic_result(&mut data, &mut snapshot, id, checks);
        }
        core.refresh_updates(&mut snapshot)?;
        report(&snapshot);
    }
    let snapshot = core.snapshot_async(home).await?;
    report(&snapshot);
    Ok(snapshot)
}

async fn diagnose(
    app: &tauri::AppHandle,
    core: &CoreState,
    home: &Path,
) -> Result<Snapshot, CoreError> {
    let _activity = crate::updater::begin_activity(app).map_err(error)?;
    let _lock = core
        .install_lock
        .try_lock()
        .map_err(|_| error("Aguarde a operação atual do Core."))?;
    let result = diagnose_components(core, home, |snapshot| publish(app, snapshot)).await;
    if result.is_err() {
        app.state::<crate::agent::AgentState>()
            .stop_for_core_failure();
    }
    result
}

#[tauri::command]
pub async fn diagnose_core(
    app: tauri::AppHandle,
    core: tauri::State<'_, CoreState>,
) -> Result<Snapshot, CoreError> {
    let home = app
        .path()
        .home_dir()
        .map_err(|_| error("Pasta pessoal indisponível."))?;
    diagnose(&app, &core, &home).await
}

#[tauri::command]
pub async fn repair_core_component(
    app: tauri::AppHandle,
    core: tauri::State<'_, CoreState>,
    id: ComponentId,
    reinstall: bool,
) -> Result<Snapshot, CoreError> {
    if matches!(
        id,
        ComponentId::Openmontage | ComponentId::Hyperframes | ComponentId::Audiovisual
    ) {
        return Err(error("Este componente não está mais disponível."));
    }
    if id == ComponentId::Impeccable {
        return Err(error(
            "Este componente pertence a uma versão anterior do Mutira.",
        ));
    }
    let _activity = crate::updater::begin_activity(&app).map_err(error)?;
    let _lock = core
        .install_lock
        .try_lock()
        .map_err(|_| error("Aguarde a operação atual do Core."))?;
    let home = app
        .path()
        .home_dir()
        .map_err(|_| error("Pasta pessoal indisponível."))?;
    let agents = app.state::<crate::agent::AgentState>();
    agents.stop_for_core_failure();
    if agents.busy_for_update() {
        return Err(error(
            "Aguarde as execuções interrompidas encerrarem e tente novamente.",
        ));
    }
    fs::create_dir_all(root(&home))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root(&home).join("install.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .map_err(|_| error("Outra instância do Mutira está alterando o Core."))?;
    let operation = core.begin_installation(id)?;
    core.stage(
        &app,
        &home,
        id,
        if reinstall {
            "Preparando reinstalação"
        } else {
            "Reparando componente"
        },
    );
    let result = async {
        recover_manifest(&home)?;
        if reinstall {
            let old = read_manifest(&home)?.installations.remove(&id);
            // Verify and publish a fresh package before deleting the previous generation.
            install::install_cancellable(
                &home,
                id,
                |stage| core.stage(&app, &home, id, stage),
                |progress| core.download(&app, id, progress),
                operation.signal.clone(),
            )
            .await?;
            if let Some(old) = old {
                retire_previous(&home, id, &old)?;
            }
        } else {
            repair_local(&home, id)?;
        }
        Ok::<_, CoreError>(())
    }
    .await;
    let checks = inspect(&home, id).await;
    {
        let mut data = core.data.lock().map_err(|_| error("Core indisponível."))?;
        data.stages.remove(&id);
        data.downloads.remove(&id);
        data.diagnostics.insert(id, checks);
        if let Err(cause) = &result {
            data.errors.insert(id, cause.message.clone());
        } else {
            data.errors.remove(&id);
        }
    }
    let snapshot = enforce(&app, &core, &home).await;
    result?;
    snapshot
}

pub fn start_monitor(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(home) = app.path().home_dir() else {
            return;
        };
        let core = app.state::<CoreState>();
        let mut checked = None::<Instant>;
        loop {
            if !core.busy_for_update() {
                let _ = enforce(&app, &core, &home).await;
                if checked.is_none_or(|at| at.elapsed() >= Duration::from_secs(300))
                    && diagnose(&app, &core, &home).await.is_ok()
                {
                    checked = Some(Instant::now());
                }
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg(test)]
mod tests;
