//! Explicit import from a group's checkout into its private Beads tracker.
mod source;

use super::*;
use crate::{library, persistence::AppState};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write};
use tauri::{Emitter, Manager, State};

const MAX_EXPORT: usize = TRACKER_OUTPUT_LIMIT;
const PROVENANCE: &str = "mutira_beads_import";
const RECEIPT: &str = "checkout-import.json";
const FOLLOW_UP: &str = "Importei as tarefas do Beads deste grupo para o Mutira e arquivei a pasta original em `.old-beads`. Revise o `AGENTS.md` ativo e a aba Conhecimento, principalmente as regras deste grupo. Atualize as orientações para usar as tarefas nativas do Mutira e remova as instruções antigas sobre a pasta `.beads`, o comando `bd` e a sincronização do tracker externo. Preserve as demais regras e mantenha a cópia em `.old-beads` intacta. Limite a revisão a essas orientações.";

type Export = BTreeMap<String, Value>;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    Available,
    PendingFollowUp,
    Unavailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    imported: usize,
    already_imported: usize,
    follow_up_queued: bool,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    root: PathBuf,
    message_id: String,
    source_revision: String,
    imported: usize,
    already_imported: usize,
}

fn group_root(state: &AppState, home: &Path, id: &str) -> Result<Option<PathBuf>, CoreError> {
    let is_group = state
        .with_connection(home, |db| {
            Ok::<_, crate::persistence::PersistenceError>(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_groups WHERE project_id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .map_err(|_| failure("Não foi possível localizar o grupo."))?;
    if !is_group {
        return Ok(None);
    }
    Ok(library::project_directory(state, home, id).ok())
}

fn require_same_root(
    state: &AppState,
    home: &Path,
    id: &str,
    root: &Path,
) -> Result<(), CoreError> {
    if group_root(state, home, id)?.as_deref() != Some(root) {
        return Err(failure(
            "A pasta raiz do grupo mudou. A origem foi preservada.",
        ));
    }
    Ok(())
}

fn parse_export(bytes: &[u8], source: bool) -> Result<Export, CoreError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| failure("O Beads retornou um arquivo de tarefas inválido."))?;
    let mut rows = BTreeMap::new();
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let row: Value = serde_json::from_str(line)
            .map_err(|_| failure("O Beads retornou um arquivo de tarefas inválido."))?;
        if row["_type"] == "memory" || row.get("_schema").is_some() {
            continue;
        }
        if source
            && (row["status"] == "tombstone"
                || row["ephemeral"] == true
                || row["wisp"] == true
                || row["is_template"] == true
                || matches!(
                    row["issue_type"].as_str(),
                    Some("agent" | "role" | "message" | "gate")
                ))
        {
            continue;
        }
        let id = row["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| failure("Uma tarefa do Beads está sem identificador."))?;
        if rows.insert(id.to_owned(), row).is_some() {
            return Err(failure(
                "O arquivo do Beads contém tarefas com identificadores repetidos.",
            ));
        }
    }
    Ok(rows)
}

async fn export_command(
    mut command: tokio::process::Command,
    signal: watch::Receiver<bool>,
    source: bool,
) -> Result<Export, CoreError> {
    command.args(["--sandbox", "--readonly", "export"]);
    if !source {
        command.arg("--all");
    }
    let output = process::run_bounded(command, signal, MAX_EXPORT).await?;
    parse_export(output.as_bytes(), source)
}

fn task_id(prefix: &str, source_id: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(source_id.as_bytes()));
    format!("{prefix}-m{}", &hash[..24])
}

fn source_revision(source: &Export) -> String {
    let mut hash = Sha256::new();
    for task in source.values() {
        hash.update(task.to_string());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

fn remap(source: &Export, current: &Export, prefix: &str) -> Result<Export, CoreError> {
    let mut tasks = BTreeMap::new();
    for (original, row) in source {
        let id = task_id(prefix, original);
        let revision = format!("{:x}", Sha256::digest(row.to_string().as_bytes()));
        let stamp = json!({"id":original,"revision":revision});
        if let Some(existing) = current.get(&id) {
            let previous = &existing["metadata"][PROVENANCE];
            if previous["id"] != stamp["id"] || previous["revision"] != stamp["revision"] {
                return Err(failure(
                    "Uma tarefa de origem foi alterada desde a primeira importação ou entrou em conflito com outra tarefa. A origem e as tarefas salvas foram preservadas.",
                ));
            }
        }
        let mut task = row
            .as_object()
            .cloned()
            .ok_or_else(|| failure("O Beads retornou uma tarefa inválida."))?;
        task.insert("id".into(), json!(id));
        if task.get("status").is_none_or(Value::is_null) {
            task.insert("status".into(), json!("open"));
        }
        let mut metadata = task
            .remove("metadata")
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        metadata.remove("jarvis_conversation");
        let mut dependencies = Vec::new();
        let mut add_link = |mut link: Value| -> Result<(), CoreError> {
            let target = link["depends_on_id"]
                .as_str()
                .ok_or_else(|| failure("O Beads retornou uma dependência inválida."))?;
            if !source.contains_key(target) {
                return Err(failure(format!("A tarefa {original} depende de {target}, que não está na origem da importação. A pasta .beads foi preservada.")));
            }
            link["depends_on_id"] = json!(task_id(prefix, target));
            link["issue_id"] = json!(id);
            dependencies.push(link);
            Ok(())
        };
        let links = task.remove("dependencies").unwrap_or(Value::Null);
        if !links.is_null() && !links.is_array() {
            return Err(failure("O Beads retornou dependências inválidas."));
        }
        for link in links.as_array().into_iter().flatten() {
            add_link(link.clone())?;
        }
        if let Some(parent) = task
            .remove("parent")
            .and_then(|value| value.as_str().map(str::to_owned))
        {
            if !links
                .as_array()
                .into_iter()
                .flatten()
                .any(|link| link["depends_on_id"] == parent && link["type"] == "parent-child")
            {
                add_link(
                    json!({"issue_id":original,"depends_on_id":parent,"type":"parent-child"}),
                )?;
            }
        }
        if let Some(comments) = task.get_mut("comments") {
            if !comments.is_null() {
                let comments = comments
                    .as_array_mut()
                    .ok_or_else(|| failure("O Beads retornou comentários inválidos."))?;
                for comment in comments {
                    let comment = comment
                        .as_object_mut()
                        .ok_or_else(|| failure("O Beads retornou um comentário inválido."))?;
                    comment.remove("id");
                    comment.insert("issue_id".into(), json!(id));
                }
            }
        }
        metadata.insert(PROVENANCE.into(), stamp);
        task.insert("metadata".into(), json!(metadata));
        task.insert("dependencies".into(), json!(dependencies));
        if tasks.insert(id, Value::Object(task)).is_some() {
            return Err(failure(
                "Dois identificadores de origem entraram em conflito. A origem foi preservada.",
            ));
        }
    }
    Ok(tasks)
}

fn members<'a>(row: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    row[field].as_array().into_iter().flatten()
}

fn has_dependency(saved: &Value, link: &Value) -> bool {
    members(saved, "dependencies").any(|stored| {
        stored["type"] == link["type"] && stored["depends_on_id"] == link["depends_on_id"]
    })
}

fn has_comment(saved: &Value, comment: &Value) -> bool {
    members(saved, "comments").any(|stored| {
        stored["text"] == comment["text"]
            && stored["author"] == comment["author"]
            && (comment["created_at"].is_null() || stored["created_at"] == comment["created_at"])
    })
}

fn import_rows(expected: &Export, current: &Export) -> (Export, usize) {
    let mut staged = Export::new();
    let mut new_count = 0;
    for (id, task) in expected {
        let Some(saved) = current.get(id) else {
            staged.insert(id.clone(), task.clone());
            new_count += 1;
            continue;
        };
        let links: Vec<_> = members(task, "dependencies")
            .filter(|link| !has_dependency(saved, link))
            .collect();
        let comments: Vec<_> = members(task, "comments")
            .filter(|comment| !has_comment(saved, comment))
            .collect();
        if !links.is_empty() || !comments.is_empty() {
            // A failed multi-batch import can leave deferred relations behind.
            // Keep the saved row and timestamp so bd merges only the missing links.
            let mut repair = saved.clone();
            repair["dependencies"] = json!(links);
            repair["comments"] = json!(comments);
            staged.insert(id.clone(), repair);
        }
    }
    (staged, new_count)
}

fn verify_tasks(written: &Export, expected: &Export) -> Result<(), CoreError> {
    for (id, task) in expected {
        let confirmed = written.get(id).is_some_and(|saved| {
            saved["metadata"][PROVENANCE] == task["metadata"][PROVENANCE]
                && saved["status"] == task["status"]
                && members(task, "dependencies").all(|link| has_dependency(saved, link))
                && members(task, "comments").all(|comment| has_comment(saved, comment))
        });
        if !confirmed {
            return Err(failure(
                "O Mutira não conseguiu confirmar todas as tarefas, comentários e relações. A pasta .beads foi preservada.",
            ));
        }
    }
    Ok(())
}

fn read_receipt(project: &Path, root: &Path) -> Result<Option<Receipt>, CoreError> {
    let Some(bytes) = source::read_file(&project.join(RECEIPT), 64_000)? else {
        return Ok(None);
    };
    let receipt: Receipt = serde_json::from_slice(&bytes)
        .map_err(|_| failure("O registro da importação não pôde ser lido."))?;
    Ok((receipt.root == root && valid_identity(&receipt.message_id)).then_some(receipt))
}

fn save_receipt(project: &Path, receipt: &Receipt) -> Result<(), CoreError> {
    let mut temporary = tempfile::NamedTempFile::new_in(project)?;
    serde_json::to_writer(&mut temporary, receipt)
        .map_err(|_| failure("Não foi possível registrar a importação."))?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(project.join(RECEIPT))
        .map_err(|err| err.error)?;
    #[cfg(unix)]
    fs::File::open(project)?.sync_all()?;
    Ok(())
}

impl Beads {
    async fn checkout_export(&self, signal: watch::Receiver<bool>) -> Result<Export, CoreError> {
        let make_command = || process::command(&self.package, &self.workspace(), &self.session);
        match export_command(make_command(), signal.clone(), false).await {
            Err(err) if read_requires_schema_upgrade(&err) => {
                self.board(signal.clone()).await?;
                export_command(make_command(), signal, false).await
            }
            result => result,
        }
    }

    async fn add_checkout_tasks(
        &self,
        tasks: &Export,
        signal: watch::Receiver<bool>,
    ) -> Result<(), CoreError> {
        if tasks.is_empty() {
            return Ok(());
        }
        let project = storage(&self.home, &self.project);
        let mut staged = tempfile::NamedTempFile::new_in(project)?;
        for row in tasks.values() {
            serde_json::to_writer(&mut staged, row)
                .map_err(|_| failure("Não foi possível preparar as tarefas."))?;
            staged.write_all(b"\n")?;
        }
        staged.flush()?;
        let mut command = process::command(&self.package, &self.workspace(), &self.session);
        command
            .args(["--sandbox", "--json", "--dolt-auto-commit=on", "import"])
            .arg(staged.path());
        process::run_bounded(command, signal, MAX_EXPORT).await?;
        Ok(())
    }
}

async fn import_checkout(
    beads: &Beads,
    root: &Path,
    signal: watch::Receiver<bool>,
    check_live: impl Fn() -> Result<(), CoreError>,
    report_changes: impl Fn(),
) -> Result<Receipt, CoreError> {
    let project = storage(&beads.home, &beads.project);
    let tracker = root.join(source::TRACKER);
    if source::present(&root.join(source::ARCHIVE))? {
        return Err(failure(
            "Já existe uma pasta .old-beads na raiz do grupo. Guarde essa pasta com outro nome antes de importar.",
        ));
    }
    if !source::plain_directory(&tracker) {
        return Err(failure("A pasta .beads do grupo não está disponível."));
    }
    let verified = match read_receipt(&project, root)? {
        Some(receipt) if source::matches_receipt(&tracker, &receipt.message_id)? => Some(receipt),
        _ => None,
    };
    if verified.is_none() {
        source::instructions(root, &tracker)?;
    }
    directory(&project)?;
    let (input, gate) = source::export(beads, &tracker, signal.clone()).await?;
    let revision = source_revision(&input);
    if let Some(receipt) = verified {
        if receipt.source_revision != revision {
            return Err(failure(
                "As tarefas de origem mudaram desde a importação. A pasta .beads foi preservada.",
            ));
        }
        check_live()?;
        source::archive(root, gate)?;
        return Ok(receipt);
    }
    if !beads.validate_store()? {
        beads.initialize(signal.clone()).await?;
    }
    let current = beads.checkout_export(signal.clone()).await?;
    let expected = remap(&input, &current, &beads.prefix())?;
    let (additions, new_count) = import_rows(&expected, &current);
    check_live()?;
    let stored = if additions.is_empty() {
        current
    } else {
        let result = beads.add_checkout_tasks(&additions, signal.clone()).await;
        report_changes();
        result?;
        beads.checkout_export(signal.clone()).await?
    };
    verify_tasks(&stored, &expected)?;
    beads.board(signal).await?;
    if gate.is_none() {
        let bytes = source::read_file(&tracker.join("issues.jsonl"), MAX_EXPORT)?
            .ok_or_else(|| failure("O arquivo issues.jsonl mudou durante a importação."))?;
        if parse_export(&bytes, true)? != input {
            return Err(failure(
                "O arquivo issues.jsonl mudou. A pasta .beads foi preservada.",
            ));
        }
    }
    check_live()?;
    if let Some(original) = source::instructions(root, &tracker)? {
        source::back_up_instructions(&tracker, &original)?;
    }
    let receipt = Receipt {
        root: root.to_owned(),
        message_id: library::new_id()
            .map_err(|_| failure("Não foi possível registrar a revisão do grupo."))?,
        source_revision: revision,
        imported: new_count,
        already_imported: input.len() - new_count,
    };
    save_receipt(&project, &receipt)?;
    source::mark_verified(&tracker, &receipt.message_id)?;
    source::archive(root, gate)?;
    Ok(receipt)
}

#[tauri::command]
pub async fn get_project_beads_import_status(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ImportStatus, CoreError> {
    let home = app
        .path()
        .home_dir()
        .map_err(|_| failure("Pasta pessoal indisponível."))?;
    let Some(root) = group_root(&state, &home, &project_id)? else {
        return Ok(ImportStatus::Unavailable);
    };
    if source::plain_directory(&root.join(source::TRACKER)) {
        return Ok(ImportStatus::Available);
    }
    let project = storage(&home, &project_id);
    let archive = root.join(source::ARCHIVE);
    if !source::present(&root.join(source::TRACKER))? && source::plain_directory(&archive) {
        if let Some(receipt) = read_receipt(&project, &root)? {
            if source::matches_receipt(&archive, &receipt.message_id)? {
                return Ok(ImportStatus::PendingFollowUp);
            }
        }
    }
    Ok(ImportStatus::Unavailable)
}

#[tauri::command]
pub async fn import_project_beads(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
) -> Result<ImportResult, CoreError> {
    let _activity = crate::updater::begin_activity(&app).map_err(failure)?;
    let home = app
        .path()
        .home_dir()
        .map_err(|_| failure("Pasta pessoal indisponível."))?;
    let root = group_root(&state, &home, &project_id)?
        .ok_or_else(|| failure("A pasta raiz do grupo está indisponível."))?;
    let beads = Beads::new(&home, &project_id, &project_id, false)?;
    let (_sender, signal) = watch::channel(false);
    let lock = beads.lock(signal.clone()).await?;
    require_same_root(&state, &home, &project_id, &root)?;
    let project = storage(&home, &project_id);
    let tracker = root.join(source::TRACKER);
    let archive = root.join(source::ARCHIVE);
    let resuming_follow_up = !source::present(&tracker)? && source::plain_directory(&archive);
    let receipt = if resuming_follow_up {
        let receipt = read_receipt(&project, &root)?
            .ok_or_else(|| failure("Não há uma importação pendente neste grupo."))?;
        if !source::matches_receipt(&archive, &receipt.message_id)? {
            return Err(failure(
                "A pasta .old-beads não corresponde à importação registrada.",
            ));
        }
        receipt
    } else {
        import_checkout(
            &beads,
            &root,
            signal,
            || require_same_root(&state, &home, &project_id, &root),
            || {
                let _ = app.emit("beads:changed", &project_id);
            },
        )
        .await?
    };
    let follow_up_queued = crate::agent::queue::queue_beads_import_follow_up(
        &app,
        &state,
        &home,
        &project_id,
        &receipt.message_id,
        FOLLOW_UP,
        resuming_follow_up,
    )
    .await
    .is_ok();
    if follow_up_queued {
        fs::remove_file(project.join(RECEIPT))?;
    }
    drop(lock);
    Ok(ImportResult {
        imported: receipt.imported,
        already_imported: receipt.already_imported,
        follow_up_queued,
    })
}

#[cfg(test)]
mod tests;
