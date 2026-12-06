use super::*;
use std::io::{ErrorKind, Read, Write};

pub(super) const TRACKER: &str = ".beads";
pub(super) const ARCHIVE: &str = ".old-beads";
const INSTRUCTIONS: &str = "AGENTS.md";
const ARCHIVE_MARKER: &str = ".mutira-import-receipt";
const MAX_INSTRUCTIONS: usize = 16 * 1024 * 1024;
const MAX_DATABASE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(super) struct CheckoutGate {
    _workspace: fs::File,
    _embedded: fs::File,
}

fn lock_gate(path: &Path) -> Result<fs::File, CoreError> {
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file() || is_redirect(&meta)) {
        return Err(failure("A trava do Beads do grupo é inválida."));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    FileExt::try_lock_exclusive(&file)
        .map_err(|_| failure("O banco Beads deste grupo está em uso. Feche as outras operações do Beads e tente novamente."))?;
    Ok(file)
}

fn is_redirect(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

pub(super) fn present(path: &Path) -> Result<bool, CoreError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

pub(super) fn plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_redirect(&meta))
}

pub(super) fn read_file(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, CoreError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if !meta.is_file() || is_redirect(&meta) || meta.len() > limit as u64 {
        return Err(failure(
            "O arquivo da importação é inválido ou excede o limite permitido.",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(failure(
            "O arquivo da importação excede o limite permitido.",
        ));
    }
    Ok(Some(bytes))
}

fn copy_database(root: PathBuf, destination: PathBuf) -> Result<(), CoreError> {
    let mut remaining = MAX_DATABASE_BYTES;
    let mut directories = vec![(root, destination)];
    while let Some((directory, destination)) = directories.pop() {
        fs::create_dir(&destination)?;
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            if is_redirect(&meta) || (!meta.is_file() && !meta.is_dir()) {
                return Err(failure(
                    "O banco Beads contém um caminho redirecionado ou inválido.",
                ));
            }
            let target = destination.join(entry.file_name());
            if meta.is_dir() {
                directories.push((entry.path(), target));
            } else {
                remaining = remaining.checked_sub(meta.len()).ok_or_else(|| {
                    failure("O banco Beads excede o limite de 2 GiB para importação.")
                })?;
                fs::copy(entry.path(), target)?;
            }
        }
    }
    Ok(())
}

pub(super) async fn export(
    beads: &Beads,
    tracker: &Path,
    signal: watch::Receiver<bool>,
) -> Result<(Export, Option<CheckoutGate>), CoreError> {
    if !plain_directory(tracker) || present(&tracker.join("redirect"))? {
        return Err(failure("Use a pasta .beads local da raiz do grupo."));
    }
    let metadata = read_file(&tracker.join("metadata.json"), 64_000)?
        .map(|bytes| {
            serde_json::from_slice::<Value>(&bytes)
                .map_err(|_| failure("Os metadados do Beads do projeto são inválidos."))
        })
        .transpose()?;
    let embedded = tracker.join("embeddeddolt");
    if !present(&embedded)?
        && metadata.as_ref().is_none_or(|info| {
            info.is_object()
                && info.get("backend").is_none()
                && info.get("database").is_none()
                && info.get("dolt_mode").is_none()
                && info.get("dolt_database").is_none()
        })
    {
        // A JSONL beside a live database is an export, and may be older than it.
        for entry in fs::read_dir(tracker)? {
            let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(name.as_str(), "dolt" | "dolt-data")
                || name.ends_with(".db")
                || name.ends_with(".sqlite")
                || name.ends_with(".sqlite3")
            {
                return Err(failure("Há um banco Beads legado nesta pasta. A exportação JSONL existente pode estar desatualizada. A pasta foi preservada."));
            }
        }
        let bytes = read_file(&tracker.join("issues.jsonl"), MAX_EXPORT)?.ok_or_else(|| {
            failure("Não encontrei um banco Beads local nem um arquivo issues.jsonl.")
        })?;
        return Ok((parse_export(&bytes, true)?, None));
    }

    let local = metadata.ok_or_else(|| failure("O banco Beads local não tem metadata.json."))?;
    let database = local["dolt_database"]
        .as_str()
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
        .ok_or_else(|| failure("O nome do banco Beads local é inválido."))?;
    if local["backend"] != "dolt"
        || local["dolt_mode"] != "embedded"
        || ["dolt_data_dir", "dolt_server_host", "dolt_server_port"]
            .iter()
            .any(|key| !local[key].is_null() && local[key] != "" && local[key] != 0)
        || !plain_directory(&embedded)
        || !plain_directory(&embedded.join(database))
        || !plain_directory(&embedded.join(database).join(".dolt"))
    {
        return Err(failure(
            "A importação requer o banco Dolt embutido na pasta .beads do grupo.",
        ));
    }
    let scratch = tempfile::tempdir_in(storage(&beads.home, &beads.project))?;
    fs::create_dir(scratch.path().join("host"))?;
    let root = tracker
        .parent()
        .ok_or_else(|| failure("Pasta .beads inválida."))?;
    let gate = CheckoutGate {
        _workspace: lock_gate(&root.join(".beads.gate.lock"))?,
        _embedded: lock_gate(&tracker.join("embeddeddolt.gate.lock"))?,
    };
    let snapshot = scratch.path().join(TRACKER);
    let target = snapshot.join("embeddeddolt").join(database);
    fs::create_dir_all(&target)?;
    let original = embedded.join(database).join(".dolt");
    let copy = target.join(".dolt");
    tauri::async_runtime::spawn_blocking(move || copy_database(original, copy))
        .await
        .map_err(|_| failure("Não foi possível copiar o banco Beads para leitura."))??;
    // Use the engine data without checkout config, owner filters, hooks, or remote routing.
    fs::write(
        snapshot.join("metadata.json"),
        json!({
            "database":"dolt", "backend":"dolt", "dolt_mode":"embedded", "dolt_database":database
        })
        .to_string(),
    )?;
    let command = || {
        let mut command = process::command(&beads.package, scratch.path(), &beads.session);
        command.env("BD_IMPORT_AUTO", "false");
        command
    };
    let rows = match export_command(command(), signal.clone(), true).await {
        Err(err) if read_requires_schema_upgrade(&err) => {
            let mut migrate = command();
            migrate.args(["--sandbox", "--json", "migrate", "schema"]);
            process::run(migrate, signal.clone()).await?;
            export_command(command(), signal, true).await?
        }
        result => result?,
    };
    Ok((rows, Some(gate)))
}

pub(super) fn instructions(root: &Path, tracker: &Path) -> Result<Option<Vec<u8>>, CoreError> {
    let original = read_file(&root.join(INSTRUCTIONS), MAX_INSTRUCTIONS)?;
    let existing = read_file(&tracker.join(INSTRUCTIONS), MAX_INSTRUCTIONS)?;
    if matches!((&original, existing), (Some(current), Some(saved)) if *current != saved) {
        return Err(failure(
            "Já há outro AGENTS.md em .beads. Preserve-o com outro nome antes de importar.",
        ));
    }
    Ok(original)
}

pub(super) fn back_up_instructions(tracker: &Path, original: &[u8]) -> Result<(), CoreError> {
    let target = tracker.join(INSTRUCTIONS);
    if let Some(existing) = read_file(&target, MAX_INSTRUCTIONS)? {
        return if existing == original {
            Ok(())
        } else {
            Err(failure(
                "O AGENTS.md dentro de .beads foi alterado. O arquivo foi preservado.",
            ))
        };
    }
    write_new_file(tracker, &target, original)
}

pub(super) fn matches_receipt(directory: &Path, message_id: &str) -> Result<bool, CoreError> {
    Ok(read_file(&directory.join(ARCHIVE_MARKER), 256)?.as_deref() == Some(message_id.as_bytes()))
}

pub(super) fn mark_verified(tracker: &Path, message_id: &str) -> Result<(), CoreError> {
    let path = tracker.join(ARCHIVE_MARKER);
    if present(&path)? {
        return Err(failure(
            "A pasta .beads já contém um registro de outra importação. A origem foi preservada.",
        ));
    }
    write_new_file(tracker, &path, message_id.as_bytes())
}

fn write_new_file(directory: &Path, target: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(target)
        .map_err(|err| err.error)?;
    #[cfg(unix)]
    fs::File::open(directory)?.sync_all()?;
    Ok(())
}

pub(super) fn archive(root: &Path, gate: Option<CheckoutGate>) -> Result<(), CoreError> {
    let source = root.join(TRACKER);
    let target = root.join(ARCHIVE);
    if !plain_directory(&source) || present(&target)? {
        return Err(failure(
            "A pasta .beads mudou ou .old-beads já existe. As duas pastas foram preservadas.",
        ));
    }
    // Windows cannot rename the directory while the inner gate file is open.
    let _workspace = gate.map(
        |CheckoutGate {
             _workspace,
             _embedded,
         }| {
            drop(_embedded);
            _workspace
        },
    );
    rename_without_replacing(&source, &target)
        .map_err(|_| failure("As tarefas estão salvas. Não foi possível arquivar .beads como .old-beads. Feche outros processos do Beads e tente novamente."))?;
    #[cfg(unix)]
    fs::File::open(root)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn rename_without_replacing(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let source: Vec<_> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    // Both buffers are NUL-terminated, and omitting REPLACE_EXISTING preserves the archive.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_without_replacing(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // Both paths are valid C strings. The exclusive flag is required even for empty directories.
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if status != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn rename_without_replacing(_source: &Path, _target: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
