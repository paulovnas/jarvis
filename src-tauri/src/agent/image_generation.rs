//! ChatGPT Images uses a signed-in Codex account independently of the chat model.
//! Binary output lives in attachment storage; only metadata enters the journal.
use super::{attachments, cancelled, web_search::Config, AgentError};
use crate::{
    openai_codex::{CodexCredential, OpenAiCodexState, OPENAI_CODEX_BASE_URL},
    persistence::AppState,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tauri::Manager;
use tokio::sync::watch;

pub(super) const MODEL: &str = "gpt-image-2";
const RESPONSE_LIMIT: usize = 64 * 1024 * 1024;
fn invalid(message: &str) -> AgentError {
    AgentError::new("image_generation", message)
}

fn compatible(state: &AppState, home: &Path, alias: &str) -> bool {
    state.list_provider_accounts(home).is_ok_and(|accounts| {
        accounts.iter().any(|account| {
            account.alias == alias && account.enabled && account.provider_kind == "openai-codex"
        })
    })
}
fn has_model_column(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('image_generation_config') WHERE name='model')",
        [],
        |row| row.get(0),
    )
}

pub(super) fn read_config(db: &Connection) -> rusqlite::Result<Config> {
    let sql = if has_model_column(db)? {
        "SELECT account_alias, COALESCE(model, ?1) FROM image_generation_config WHERE id=1"
    } else {
        "SELECT account_alias, ?1 FROM image_generation_config WHERE id=1"
    };
    let (account_alias, model): (Option<String>, Option<String>) = db
        .query_row(sql, [MODEL], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .unwrap_or_default();
    Ok(Config {
        executor: crate::claude::Executor::Jarvis,
        inherit_chat: false,
        model: model.filter(|_| account_alias.is_some()),
        account_alias,
    })
}

pub(super) fn store_selection(db: &Connection, alias: Option<&str>) -> rusqlite::Result<()> {
    if has_model_column(db)? {
        db.execute(
            "INSERT INTO image_generation_config(id,account_alias,model) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET account_alias=excluded.account_alias,model=excluded.model",
            params![alias, alias.map(|_| MODEL)],
        )?;
    } else {
        db.execute(
            "INSERT INTO image_generation_config(id,account_alias) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET account_alias=excluded.account_alias",
            [alias],
        )?;
    }
    Ok(())
}

fn load(state: &AppState, home: &Path) -> Result<Config, AgentError> {
    state.with_connection(home, |db| {
        read_config(db).map_err(|_| AgentError::storage())
    })
}
fn save(state: &AppState, home: &Path, alias: Option<String>) -> Result<Config, AgentError> {
    if alias
        .as_deref()
        .is_some_and(|alias| !compatible(state, home, alias))
    {
        return Err(invalid("Selecione uma conta ChatGPT ativa."));
    }
    state.with_connection(home, |db| {
        store_selection(db, alias.as_deref()).map_err(|_| AgentError::storage())
    })?;
    load(state, home)
}
pub(super) fn enabled(state: &AppState, home: &Path) -> bool {
    load(state, home).is_ok_and(|config| {
        config.model.as_deref() == Some(MODEL)
            && config
                .account_alias
                .as_deref()
                .is_some_and(|alias| compatible(state, home, alias))
    })
}
#[tauri::command]
pub async fn get_image_generation_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Config, AgentError> {
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || load(&state, &home))
        .await
        .map_err(|_| AgentError::internal())?
}
#[tauri::command]
pub async fn set_image_generation_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    account_alias: Option<String>,
) -> Result<Config, AgentError> {
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || save(&state, &home, account_alias))
        .await
        .map_err(|_| AgentError::internal())?
}
pub(super) fn definition() -> Value {
    json!({"type":"function","name":"generate_image","description":"Create or edit images using the independently configured image account/model and optional local processing. Optional image_ids reference owned attachments; variants requests up to four independent alternatives. Processing controls resize, background removal, interpolation upscale and verified exports. UI displays final images automatically. Returns metadata and paths, never base64. Only use for requested visual creation/editing; preserve successful sourceImageIds on errors and retry image_process instead of generating again.","parameters":{"type":"object","properties":{"prompt":{"type":"string","minLength":1,"maxLength":8000},"aspect_ratio":{"type":"string","enum":["1:1","2:3","3:2","3:4","4:3","4:5","5:4","9:16","16:9","21:9"]},"image_ids":{"type":"array","items":{"type":"string"},"maxItems":4},"variants":{"type":"integer","minimum":1,"maximum":4,"default":1},"processing":super::image_tasks::processing_schema()},"required":["prompt"],"additionalProperties":false}})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    prompt: String,
    aspect_ratio: Option<String>,
    #[serde(default)]
    image_ids: Vec<String>,
    #[serde(default = "one")]
    variants: u8,
    #[serde(default = "super::image_tasks::default_processing")]
    processing: super::image_tasks::Processing,
}
fn one() -> u8 {
    1
}
fn arguments(args: &Value) -> Result<Arguments, AgentError> {
    let args: Arguments = serde_json::from_value(args.clone())
        .map_err(|_| invalid("Informe uma descrição válida para a imagem."))?;
    if args.prompt.trim().is_empty()
        || args.prompt.len() > 8000
        || args.image_ids.len() > 4
        || !(1..=4).contains(&args.variants)
        || args.aspect_ratio.as_deref().is_some_and(|ratio| {
            ![
                "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9",
            ]
            .contains(&ratio)
        })
    {
        return Err(invalid(
            "Revise a descrição, proporção e imagens de referência.",
        ));
    }
    args.processing.validate()?;
    Ok(args)
}
fn request_body(
    home: &Path,
    conversation: &str,
    args: &Arguments,
) -> Result<(&'static str, Value), AgentError> {
    let mut references = Vec::with_capacity(args.image_ids.len());
    for id in &args.image_ids {
        let item = attachments::metadata(home, conversation, id)?;
        if item.kind != "image"
            || !matches!(
                item.mime.as_str(),
                "image/png" | "image/jpeg" | "image/webp"
            )
        {
            return Err(invalid("Use imagens de referência em PNG, JPG ou WEBP."));
        }
        let bytes = attachments::bounded_read(
            &attachments::location(home, conversation, id)?.join("content"),
            attachments::MAX_BYTES,
        )?;
        references.push(
            json!({"image_url":format!("data:{};base64,{}", item.mime, STANDARD.encode(bytes))}),
        );
    }
    let (prompt, size) = match args.aspect_ratio.as_deref() {
        Some("1:1") => (args.prompt.clone(), "1024x1024"),
        Some("2:3") => (args.prompt.clone(), "1024x1536"),
        Some("3:2") => (args.prompt.clone(), "1536x1024"),
        Some(ratio) => (
            format!("{}\nPreferred aspect ratio: {ratio}.", args.prompt),
            "auto",
        ),
        None => (args.prompt.clone(), "auto"),
    };
    let mut body =
        json!({"model":MODEL,"prompt":prompt,"size":size,"quality":"auto","background":"opaque"});
    if references.is_empty() {
        Ok(("generations", body))
    } else {
        body["images"] = json!(references);
        Ok(("edits", body))
    }
}

#[derive(Deserialize)]
struct ImageResponse {
    data: Vec<ImageData>,
}

#[derive(Deserialize)]
struct ImageData {
    b64_json: String,
}

fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => Some("png"),
        Ok(image::ImageFormat::Jpeg) => Some("jpg"),
        Ok(image::ImageFormat::WebP) => Some("webp"),
        _ => None,
    }
}

fn decode_response(bytes: &[u8]) -> Result<Vec<Vec<u8>>, AgentError> {
    let response: ImageResponse = serde_json::from_slice(bytes)
        .map_err(|_| invalid("O ChatGPT retornou uma resposta de imagem inválida."))?;
    if response.data.is_empty() || response.data.len() > 4 {
        return Err(invalid("O ChatGPT não retornou um lote de imagens válido."));
    }
    response
        .data
        .into_iter()
        .map(|image| {
            let bytes = STANDARD
                .decode(image.b64_json)
                .map_err(|_| invalid("O ChatGPT retornou uma imagem inválida."))?;
            if bytes.len() > attachments::MAX_BYTES || image_extension(&bytes).is_none() {
                return Err(invalid(
                    "A imagem retornada é inválida ou excede o limite de tamanho.",
                ));
            }
            Ok(bytes)
        })
        .collect()
}

async fn receive(
    mut response: reqwest::Response,
    mut signal: watch::Receiver<bool>,
) -> Result<Vec<Vec<u8>>, AgentError> {
    if !response.status().is_success() {
        return Err(invalid(match response.status().as_u16() {
            401 => "Reconecte a conta ChatGPT nas configurações de provedores.",
            403 | 404 => "O ChatGPT não liberou o GPT Image 2 para esta conta.",
            429 => "O limite de geração de imagens foi atingido. Tente mais tarde.",
            400 | 422 => "O ChatGPT recusou o pedido de imagem. Revise a descrição e as referências.",
            _ => "Não foi possível gerar a imagem no ChatGPT. Confira a conexão antes de tentar de novo.",
        }));
    }
    let mut body = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
            chunk = response.chunk() => chunk.map_err(|_| invalid("A conexão foi interrompida durante a geração."))?,
        };
        let Some(bytes) = chunk else {
            break;
        };
        if body.len() + bytes.len() > RESPONSE_LIMIT {
            return Err(invalid("A resposta de imagem excedeu o limite de tamanho."));
        }
        body.extend_from_slice(&bytes);
    }
    decode_response(&body)
}

async fn send_images(
    client: &reqwest::Client,
    base_url: &str,
    action: &str,
    body: &Value,
    credential: &CodexCredential,
    signal: watch::Receiver<bool>,
) -> Result<Vec<Vec<u8>>, AgentError> {
    let response = client
        .post(format!("{base_url}/codex/images/{action}"))
        .bearer_auth(&credential.access)
        .header("chatgpt-account-id", &credential.account_id)
        .header("originator", "jarvis")
        .header("x-codex-image-turn-id", crate::library::new_id()?)
        .header("accept", "application/json")
        .json(body)
        .send()
        .await
        .map_err(|_| invalid("Não foi possível conectar ao ChatGPT para gerar a imagem."))?;
    receive(response, signal).await
}

fn persist(
    home: &Path,
    conversation: &str,
    alias: &str,
    output: Vec<Vec<u8>>,
) -> Result<String, AgentError> {
    let mut images: Vec<attachments::Attachment> = vec![];
    for (index, bytes) in output.iter().enumerate() {
        let saved = image_extension(bytes)
            .ok_or_else(|| invalid("O ChatGPT retornou uma imagem inválida."))
            .and_then(|extension| {
                attachments::store(
                    home,
                    conversation,
                    &format!("imagem-{}.{}", index + 1, extension),
                    bytes,
                )
            });
        match saved {
            Ok(item) => images.push(item),
            Err(error) => {
                return Err(preserve_sources(
                    error,
                    &images
                        .iter()
                        .map(|item| item.id.clone())
                        .collect::<Vec<_>>(),
                ));
            }
        }
    }
    let paths: Vec<_> = images
        .iter()
        .map(|item| {
            attachments::location(home, conversation, &item.id).map(|path| path.join("source"))
        })
        .collect::<Result<_, _>>()?;
    Ok(json!({"kind":"generated_image","accountAlias":alias,"model":MODEL,"images":images,"sourcePaths":paths,"text":""}).to_string())
}
pub(super) async fn execute(
    state: &AppState,
    oauth: &OpenAiCodexState,
    home: &Path,
    conversation: &str,
    args: &Value,
    mut signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    let mut cancel_signal = signal.clone();
    let operation = async {
        let args = arguments(args)?;
        let config = load(state, home)?;
        let alias = config.account_alias.filter(|alias| config.model.as_deref() == Some(MODEL) && compatible(state, home, alias)).ok_or_else(|| invalid("Geração de imagens indisponível. Selecione uma conta ChatGPT em Configurações → Provedores → Gerar imagens."))?;
        let (auth_state, auth_oauth, auth_home, auth_alias) = (
            state.clone(),
            oauth.clone(),
            home.to_path_buf(),
            alias.clone(),
        );
        let credential = tauri::async_runtime::spawn_blocking(move || {
            auth_oauth.image_credential(&auth_state, &auth_home, &auth_alias)
        })
        .await
        .map_err(|_| AgentError::internal())??;
        let (body_home, body_conversation) = (home.to_path_buf(), conversation.to_owned());
        let (action, body) = tauri::async_runtime::spawn_blocking(move || {
            request_body(&body_home, &body_conversation, &args)
        })
        .await
        .map_err(|_| AgentError::internal())??;
        let current = load(state, home)?;
        if current.account_alias.as_deref() != Some(&alias)
            || current.model.as_deref() != Some(MODEL)
            || !compatible(state, home, &alias)
        {
            return Err(invalid("A configuração de imagens mudou. Tente novamente."));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|_| AgentError::internal())?;
        send_images(
            &client,
            OPENAI_CODEX_BASE_URL,
            action,
            &body,
            &credential,
            signal.clone(),
        )
        .await
        .map(|output| (alias, output))
    };
    let (alias, output) = tokio::select! { biased; _ = cancelled(&mut cancel_signal) => return Err(AgentError::cancelled()), result = tokio::time::timeout(Duration::from_secs(300), operation) => result.map_err(|_| invalid("A geração excedeu 5 minutos. Tente novamente."))?? };
    if *signal.borrow_and_update() {
        return Err(AgentError::cancelled());
    }
    // Await the atomic storage operation so cancellation cannot orphan a running writer.
    let (home, conversation) = (home.to_path_buf(), conversation.to_owned());
    tauri::async_runtime::spawn_blocking(move || persist(&home, &conversation, &alias, output))
        .await
        .map_err(|_| AgentError::internal())?
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_pipeline(
    state: &AppState,
    oauth: &OpenAiCodexState,
    home: &Path,
    owner: &str,
    session: &super::Session,
    commands: &mut super::command_sessions::CommandSessions,
    sandbox: Option<&super::execution_sandbox::SandboxPlan>,
    args: &Value,
    signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    let request = arguments(args)?;
    let processing = request.processing.width.is_some()
        || request.processing.height.is_some()
        || request.processing.upscale
        || request.processing.remove_background
        || request.processing.format != "png"
        || request.processing.output_directory.is_some();
    if processing {
        if session.global() && request.processing.output_directory.is_some() {
            return Err(invalid(
                "Na conversa pessoal, as imagens são entregues como anexos.",
            ));
        }
        crate::core::comfyui::runtime(home).map_err(AgentError::from)?;
        super::image_tasks::validate_export(
            &session.root,
            request.processing.output_directory.as_deref(),
        )?;
    }
    let mut images = Vec::new();
    let mut source_paths = Vec::new();
    let mut ids = Vec::new();
    let mut original = json!({});
    for _ in 0..request.variants {
        match execute(state, oauth, home, owner, args, signal.clone()).await {
            Ok(output) => {
                original = serde_json::from_str(&output).map_err(|_| AgentError::internal())?;
                ids.extend(
                    original["images"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|image| image["id"].as_str().map(str::to_owned)),
                );
                images.extend(original["images"].as_array().into_iter().flatten().cloned());
                source_paths.extend(
                    original["sourcePaths"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
                if ids.len() > 4 {
                    return Err(preserve_sources(invalid("O provedor entregou mais de quatro imagens. As originais foram preservadas; processe-as em lotes de até quatro."), &ids));
                }
            }
            Err(cause) => return Err(preserve_sources(cause, &ids)),
        }
    }
    if !processing {
        original["images"] = json!(images);
        original["sourcePaths"] = json!(source_paths);
        return Ok(original.to_string());
    }
    let processed = super::image_tasks::execute(
        state,
        oauth,
        home,
        owner,
        session,
        commands,
        sandbox,
        &json!({"image_ids":ids,"processing":request.processing}),
        signal,
    )
    .await?;
    let mut result: Value = serde_json::from_str(&processed).map_err(|_| AgentError::internal())?;
    result["accountAlias"] = original["accountAlias"].clone();
    result["model"] = original["model"].clone();
    result["text"] = original["text"].clone();
    Ok(result.to_string())
}
fn preserve_sources(mut cause: AgentError, ids: &[String]) -> AgentError {
    if !ids.is_empty() {
        let mut result = cause
            .tool_result
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let mut sources = ids.to_vec();
        for id in result["sourceImageIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !sources.iter().any(|source| source == id) {
                sources.push(id.to_owned());
            }
        }
        result["error"] = json!({"code":cause.code,"message":cause.message});
        result["sourceImageIds"] = json!(sources);
        result["recovery"] = json!("Preserved confirmed generations. Retry only image_process with these IDs, never repeat the paid provider request.");
        cause.tool_result = Some(result.to_string());
    }
    cause
}

#[cfg(test)]
mod tests;
