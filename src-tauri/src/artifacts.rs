mod images;
mod store;
#[cfg(test)]
mod tests;
pub(crate) mod tools;

use crate::persistence::{AppState, PersistenceError};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

const MAX_BYTES: usize = 20 * 1024 * 1024;
const PREVIEW_BYTES: usize = 2 * 1024 * 1024;
const CHANGED: &str = "artifacts:changed";

#[derive(Debug, Serialize)]
pub(crate) struct ArtifactError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl From<PersistenceError> for ArtifactError {
    fn from(_: PersistenceError) -> Self {
        storage()
    }
}

impl From<rusqlite::Error> for ArtifactError {
    fn from(cause: rusqlite::Error) -> Self {
        PersistenceError::from(cause).into()
    }
}

fn error(code: &'static str, message: &str) -> ArtifactError {
    ArtifactError {
        code,
        message: message.into(),
    }
}

fn storage() -> ArtifactError {
    error(
        "artifact_storage",
        "Não foi possível acessar a biblioteca de artefatos.",
    )
}

fn too_large() -> ArtifactError {
    error("artifact_size", "Cada artefato pode ter até 20 MiB.")
}

fn extension(filename: &str) -> String {
    Path::new(filename)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
}

fn media_type(filename: &str, bytes: &[u8]) -> &'static str {
    match extension(filename).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "pdf" if bytes.starts_with(b"%PDF-") => "application/pdf",
        "html" | "htm" if text(bytes).is_some() => "text/html",
        "md" | "markdown" if text(bytes).is_some() => "text/markdown",
        "csv" if text(bytes).is_some() => "text/csv",
        "json" if text(bytes).is_some() => "application/json",
        _ if text(bytes).is_some() => "text/plain",
        _ => "application/octet-stream",
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, ArtifactError> {
    let inaccessible = || {
        error(
            "artifact_source",
            "Selecione um arquivo comum que possa ser lido.",
        )
    };
    if !fs::symlink_metadata(path)
        .map_err(|_| inaccessible())?
        .is_file()
    {
        return Err(inaccessible());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| inaccessible())?;
    let meta = file.metadata().map_err(|_| inaccessible())?;
    if !meta.is_file() {
        return Err(inaccessible());
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| inaccessible())?;
    if bytes.len() > MAX_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

fn changed(
    app: &AppHandle,
    conversation: &str,
    scope: &store::Scope,
    artifact: &store::Entry,
    open: bool,
    saved: bool,
) {
    let _ = app.emit_to(
        "main",
        CHANGED,
        serde_json::json!({
            "conversationId": conversation, "projectId": scope.project(),
            "artifact": artifact, "open": open, "saved": saved,
        }),
    );
}

async fn blocking<T: Send + 'static>(
    app: AppHandle,
    operation: impl FnOnce(&AppHandle, &AppState, &Path) -> Result<T, ArtifactError> + Send + 'static,
) -> Result<T, ArtifactError> {
    let home = app.path().home_dir().map_err(|_| storage())?;
    let state = app.state::<AppState>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || operation(&app, &state, &home))
        .await
        .map_err(|_| storage())?
}

#[tauri::command]
pub(crate) async fn list_project_artifacts(
    app: AppHandle,
    conversation_id: String,
    query: Option<String>,
    page: Option<u32>,
) -> Result<store::Page, ArtifactError> {
    blocking(app, move |_, state, home| {
        state.with_connection(home, |db| {
            store::list(
                db,
                &store::scope(db, &conversation_id)?,
                query.as_deref().unwrap_or_default(),
                page.unwrap_or(0),
            )
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
enum Preview {
    Text(String),
    Html { rendered: String, source: String },
    Image(String),
    PdfText(String),
    File,
}

#[derive(Serialize)]
pub(crate) struct Details {
    artifact: store::Entry,
    versions: Vec<store::Entry>,
    preview: Preview,
}

fn preview(entry: &store::Entry, bytes: Vec<u8>) -> Preview {
    if entry.mime.starts_with("image/") {
        return Preview::Image(STANDARD.encode(bytes));
    }
    if entry.mime == "text/html" {
        if let Ok(rendered) = String::from_utf8(bytes) {
            if let std::borrow::Cow::Owned(source) = images::source(&rendered) {
                return Preview::Html { rendered, source };
            }
            if rendered.len() <= PREVIEW_BYTES {
                return Preview::Text(rendered);
            }
        }
        return Preview::File;
    }
    if bytes.len() > PREVIEW_BYTES {
        return Preview::File;
    }
    if entry.mime == "application/pdf" {
        return std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes))
            .ok()
            .and_then(Result::ok)
            .filter(|text| !text.trim().is_empty())
            .map_or(Preview::File, |text| {
                Preview::PdfText(short_text(&text, PREVIEW_BYTES).to_owned())
            });
    }
    if entry.mime.starts_with("text/") || entry.mime == "application/json" {
        return String::from_utf8(bytes).map_or(Preview::File, Preview::Text);
    }
    Preview::File
}

fn short_text(value: &str, limit: usize) -> &str {
    &value[..value.floor_char_boundary(limit)]
}

#[tauri::command]
pub(crate) async fn read_project_artifact(
    app: AppHandle,
    conversation_id: String,
    artifact_id: String,
    revision: Option<u32>,
) -> Result<Details, ArtifactError> {
    blocking(app, move |_, state, home| {
        let (artifact, versions, bytes) = state.with_connection(home, |db| {
            let (entry, bytes) = store::read(
                db,
                &store::scope(db, &conversation_id)?,
                &artifact_id,
                revision,
            )?;
            let versions = store::versions(db, &artifact_id)?;
            Ok::<_, ArtifactError>((entry, versions, bytes))
        })?;
        let preview = preview(&artifact, bytes);
        Ok(Details {
            artifact,
            versions,
            preview,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn import_project_artifact(
    app: AppHandle,
    conversation_id: String,
) -> Result<Option<store::Entry>, ArtifactError> {
    blocking(app, move |app, state, home| {
        let Some(file) = app
            .dialog()
            .file()
            .set_title("Adicionar arquivo à biblioteca")
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file
            .into_path()
            .map_err(|_| error("artifact_source", "Selecione um arquivo local."))?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| error("artifact_arguments", "O nome do arquivo não é válido."))?
            .to_owned();
        let title: String = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(&filename)
            .chars()
            .take(120)
            .collect();
        let bytes = read_file(&path)?;
        let (scope, artifact) = state.with_connection(home, |db| {
            let scope = store::scope(db, &conversation_id)?;
            let artifact = store::publish(
                db,
                home,
                &scope,
                store::Publication {
                    title,
                    filename,
                    bytes,
                    revision_of: None,
                    call_key: None,
                },
            )?;
            Ok::<_, ArtifactError>((scope, artifact))
        })?;
        changed(app, &conversation_id, &scope, &artifact, false, true);
        Ok(Some(artifact))
    })
    .await
}

#[tauri::command]
pub(crate) async fn export_project_artifact(
    app: AppHandle,
    conversation_id: String,
    artifact_id: String,
    revision: u32,
) -> Result<bool, ArtifactError> {
    blocking(app, move |app, state, home| {
        let (artifact, bytes) = state.with_connection(home, |db| {
            store::read(
                db,
                &store::scope(db, &conversation_id)?,
                &artifact_id,
                Some(revision),
            )
        })?;
        let Some(file) = app
            .dialog()
            .file()
            .set_title("Salvar artefato")
            .set_file_name(&artifact.filename)
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let failed = || {
            error(
                "artifact_export",
                "Não foi possível salvar o artefato no destino escolhido.",
            )
        };
        let path = file.into_path().map_err(|_| failed())?;
        let parent = path
            .parent()
            .ok_or_else(failed)?
            .canonicalize()
            .map_err(|_| failed())?;
        let target = parent.join(path.file_name().ok_or_else(failed)?);
        let internal = crate::data_dir::root(home);
        if target.starts_with(internal.canonicalize().unwrap_or(internal)) {
            return Err(error(
                "artifact_export",
                "Escolha uma pasta fora dos dados internos do Jarvis.",
            ));
        }
        let mut temporary = tempfile::NamedTempFile::new_in(&parent).map_err(|_| failed())?;
        temporary.write_all(&bytes).map_err(|_| failed())?;
        temporary.as_file().sync_all().map_err(|_| failed())?;
        temporary.persist(target).map_err(|_| failed())?;
        Ok(true)
    })
    .await
}
