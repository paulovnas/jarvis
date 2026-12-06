//! xAI device authorization and account-scoped Grok discovery.
use super::{
    bounded_claim, current_time_millis, decode_jwt_payload, CodexCredential, OAuthFlow,
    ProviderError, ProviderModel,
};
use reqwest::{
    blocking::{Client, Response},
    StatusCode, Url,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::Read,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub(crate) const KIND: &str = "xai-oauth";
pub(super) const ACCOUNT_PREFIX: &str = "xai-oauth:";
pub(crate) const BASE_URL: &str = "https://api.x.ai/v1";
const ISSUER: &str = "https://auth.x.ai";
const DISCOVERY_URL: &str = "https://auth.x.ai/.well-known/openid-configuration";
const DEVICE_URL: &str = "https://auth.x.ai/oauth2/device/code";
const USERINFO_URL: &str = "https://auth.x.ai/oauth2/userinfo";
const PUBLIC_CLIENT_ID: &str = "b1a00492-073a-47ea-816f-4c329264a828";
const SCOPE: &str = "openid profile email offline_access grok-cli:access api:access";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const OAUTH_RESPONSE_LIMIT: usize = 64 * 1024;

fn network_error() -> ProviderError {
    ProviderError::new(
        "xai_network",
        "Não foi possível conectar à xAI. Verifique a conexão e tente novamente.",
    )
}

fn invalid_response() -> ProviderError {
    ProviderError::new(
        "xai_response",
        "A xAI retornou uma resposta inválida. Tente novamente.",
    )
}

fn login_expired() -> ProviderError {
    ProviderError::new(
        "expired",
        "O código da xAI expirou. Inicie uma nova conexão.",
    )
}

fn json_body(response: Response, limit: usize) -> Result<Value, ProviderError> {
    let mut data = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| network_error())?;
    if data.len() > limit {
        return Err(invalid_response());
    }
    serde_json::from_slice(&data).map_err(|_| invalid_response())
}

fn request_json(request: reqwest::blocking::RequestBuilder) -> Result<Value, ProviderError> {
    let response = request
        .header("accept", "application/json")
        .send()
        .map_err(|_| network_error())?;
    if !response.status().is_success() {
        return Err(rejected(response.status()));
    }
    json_body(response, OAUTH_RESPONSE_LIMIT)
}

fn form_request(
    request: reqwest::blocking::RequestBuilder,
    fields: &[(&str, &str)],
) -> reqwest::blocking::RequestBuilder {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.extend_pairs(fields.iter().copied());
    request
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form.finish())
}

fn rejected(status: StatusCode) -> ProviderError {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        ProviderError::new("xai_access", "A xAI recusou o acesso desta conta. Verifique a autorização e os modelos disponíveis no seu plano.")
    } else {
        ProviderError::new(
            "xai_unavailable",
            "A xAI não aceitou a solicitação agora. Tente novamente.",
        )
    }
}

fn pinned_url(value: &str, hosts: &[&str]) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some_and(|host| hosts.contains(&host))
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn token_endpoint(client: &Client) -> Result<Url, ProviderError> {
    let discovery = request_json(client.get(DISCOVERY_URL))?;
    if discovery["issuer"] != ISSUER {
        return Err(invalid_response());
    }
    discovery["token_endpoint"]
        .as_str()
        .and_then(|url| pinned_url(url, &["auth.x.ai"]))
        .filter(|url| url.query().is_none())
        .ok_or_else(invalid_response)
}

fn oauth_client() -> Result<Client, ProviderError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| ProviderError::internal())
}

#[derive(Deserialize)]
struct DeviceAuthorization {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: Option<String>,
    expires_in: u64,
    #[serde(default = "poll_interval")]
    interval: u64,
}

fn poll_interval() -> u64 {
    5
}

pub(super) struct DeviceLogin {
    client: Client,
    token_endpoint: Url,
    device_code: String,
    pub(super) user_code: String,
    pub(super) authorization_url: String,
    deadline: Instant,
    interval: Duration,
}

impl DeviceLogin {
    pub(super) fn start() -> Result<Self, ProviderError> {
        let client = oauth_client()?;
        let token_endpoint = token_endpoint(&client)?;
        let data = request_json(form_request(
            client.post(DEVICE_URL),
            &[("client_id", PUBLIC_CLIENT_ID), ("scope", SCOPE)],
        ))?;
        Self::from_response(client, token_endpoint, data)
    }

    fn from_response(
        client: Client,
        token_endpoint: Url,
        data: Value,
    ) -> Result<Self, ProviderError> {
        let data: DeviceAuthorization =
            serde_json::from_value(data).map_err(|_| invalid_response())?;
        let hosts = ["accounts.x.ai", "auth.x.ai"];
        let verification =
            pinned_url(&data.verification_uri, &hosts).ok_or_else(invalid_response)?;
        let complete = data
            .verification_uri_complete
            .as_deref()
            .and_then(|url| pinned_url(url, &hosts));
        if data.expires_in == 0
            || data.device_code.trim().is_empty()
            || data.device_code.len() > 8192
            || data.user_code.is_empty()
            || data.user_code.len() > 64
            || !data
                .user_code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(invalid_response());
        }
        Ok(Self {
            client,
            token_endpoint,
            device_code: data.device_code,
            user_code: data.user_code,
            authorization_url: complete.unwrap_or(verification).into(),
            deadline: Instant::now() + Duration::from_secs(data.expires_in.min(1800)),
            interval: Duration::from_secs(data.interval.max(1).min(data.expires_in.min(1800))),
        })
    }

    pub(super) fn finish(self, flow: &OAuthFlow) -> Result<CodexCredential, ProviderError> {
        let mut interval = self.interval;
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(login_expired());
            }
            let result = flow.result.lock().map_err(|_| ProviderError::internal())?;
            let (result, _) = flow
                .result_ready
                .wait_timeout_while(result, remaining.min(interval), |result| {
                    result.is_none() && !flow.cancelled.load(Ordering::Acquire)
                })
                .map_err(|_| ProviderError::internal())?;
            drop(result);
            if flow.cancelled.load(Ordering::Acquire) {
                return Err(ProviderError::new("cancelled", "A conexão foi cancelada."));
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(login_expired());
            }
            let request = self
                .client
                .post(self.token_endpoint.clone())
                .timeout(remaining.min(Duration::from_secs(15)))
                .header("accept", "application/json");
            let response = form_request(
                request,
                &[
                    ("client_id", PUBLIC_CLIENT_ID),
                    ("grant_type", DEVICE_GRANT),
                    ("device_code", &self.device_code),
                ],
            )
            .send();
            match response {
                Err(error) if error.is_timeout() => interval = interval.saturating_mul(2),
                Err(_) => return Err(network_error()),
                Ok(response) => match poll_response(response)? {
                    Poll::Pending => {}
                    Poll::SlowDown => interval += Duration::from_secs(5),
                    Poll::Approved(token) => return credential(&self.client, token, None),
                },
            }
        }
    }
}

enum Poll {
    Pending,
    SlowDown,
    Approved(Value),
}

fn poll_response(response: Response) -> Result<Poll, ProviderError> {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Ok(Poll::SlowDown);
    }
    if status.is_server_error() {
        return Err(rejected(status));
    }
    let body = json_body(response, OAUTH_RESPONSE_LIMIT)?;
    if status.is_success() {
        return Ok(Poll::Approved(body));
    }
    match body["error"].as_str() {
        Some("authorization_pending") => Ok(Poll::Pending),
        Some("slow_down") => Ok(Poll::SlowDown),
        Some("expired_token") => Err(login_expired()),
        Some("access_denied") => Err(ProviderError::new(
            "denied",
            "A autorização da xAI foi recusada.",
        )),
        _ => Err(rejected(status)),
    }
}

fn access_token(token: &Value) -> Result<String, ProviderError> {
    bounded_claim(token.get("access_token"), 32768)
        .filter(|token| token.bytes().all(|byte| byte.is_ascii_graphic()))
        .ok_or_else(invalid_response)
}

fn credential(
    client: &Client,
    token: Value,
    previous: Option<&CodexCredential>,
) -> Result<CodexCredential, ProviderError> {
    let access = access_token(&token)?;
    let claims = decode_jwt_payload(&access);
    let subject = bounded_claim(claims.as_ref().and_then(|claims| claims.get("sub")), 256);
    let token_email = bounded_claim(claims.as_ref().and_then(|claims| claims.get("email")), 320);
    let info = if subject.is_none() || (previous.is_none() && token_email.is_none()) {
        request_json(client.get(USERINFO_URL).bearer_auth(&access)).ok()
    } else {
        None
    };
    let user_subject = bounded_claim(info.as_ref().and_then(|info| info.get("sub")), 256);
    if subject
        .as_ref()
        .zip(user_subject.as_ref())
        .is_some_and(|(token, user)| token != user)
    {
        return Err(invalid_response());
    }
    let id = subject.or(user_subject).ok_or_else(invalid_response)?;
    let account_id = format!("{ACCOUNT_PREFIX}{id}");
    if previous.is_some_and(|previous| previous.account_id != account_id) {
        return Err(ProviderError::new(
            "account_mismatch",
            "A renovação da xAI retornou outra conta. Reautorize o provedor.",
        ));
    }
    let refresh = bounded_claim(token.get("refresh_token"), 32768)
        .or_else(|| {
            previous
                .filter(|previous| !previous.refresh.is_empty())
                .map(|previous| previous.refresh.clone())
        })
        .ok_or_else(invalid_response)?;
    let now = current_time_millis()?;
    let expires = token["expires_in"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| now.checked_add(seconds.checked_mul(1000)?))
        .or_else(|| claims.as_ref()?.get("exp")?.as_i64()?.checked_mul(1000))
        .filter(|expires| *expires > now)
        .ok_or_else(invalid_response)?;
    let email = bounded_claim(info.as_ref().and_then(|info| info.get("email")), 320)
        .or(token_email)
        .or_else(|| previous.and_then(|previous| previous.email.clone()));
    Ok(CodexCredential::new(
        access, refresh, expires, account_id, email, None,
    ))
}

pub(super) fn refresh(previous: &CodexCredential) -> Result<CodexCredential, ProviderError> {
    let client = oauth_client()?;
    let endpoint = token_endpoint(&client)?;
    let response = request_json(form_request(
        client.post(endpoint),
        &[
            ("client_id", PUBLIC_CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", &previous.refresh),
        ],
    ))?;
    credential(&client, response, Some(previous))
}

pub(super) struct Catalog {
    pub(super) models: Vec<ProviderModel>,
    pub(super) reference: bool,
}

pub(super) fn fetch_models(
    client: &Client,
    credential: &CodexCredential,
) -> Result<Catalog, ProviderError> {
    resolve_catalog(fetch_live_models(client, credential), || {
        let info = request_json(client.get(USERINFO_URL).bearer_auth(&credential.access))?;
        let subject = bounded_claim(info.get("sub"), 256).ok_or_else(invalid_response)?;
        if credential.account_id.strip_prefix(ACCOUNT_PREFIX) != Some(subject.as_str()) {
            return Err(ProviderError::new(
                "account_mismatch",
                "A xAI identificou outra conta. Reautorize o provedor.",
            ));
        }
        Ok(())
    })
}

fn fetch_live_models(
    client: &Client,
    credential: &CodexCredential,
) -> Result<Vec<ProviderModel>, ProviderError> {
    let response = client
        .get(format!("{BASE_URL}/models"))
        .bearer_auth(&credential.access)
        .header("accept", "application/json")
        .send()
        .map_err(|_| network_error())?;
    if !response.status().is_success() {
        return Err(rejected(response.status()));
    }
    let data = json_body(response, 2 * 1024 * 1024)?;
    parse_models(&data)
}

fn resolve_catalog(
    live: Result<Vec<ProviderModel>, ProviderError>,
    verify_session: impl FnOnce() -> Result<(), ProviderError>,
) -> Result<Catalog, ProviderError> {
    match live {
        Ok(models) if !models.is_empty() => {
            return Ok(Catalog {
                models,
                reference: false,
            })
        }
        // The OAuth account can be valid even when the API declines to list
        // its models. Check the grant before offering the reference list.
        Err(error) if error.code == "xai_access" => verify_session()?,
        _ => {}
    }
    Ok(Catalog {
        models: MODEL_REFERENCE
            .iter()
            .map(|(id, ..)| model_info(id, &Value::Null))
            .collect(),
        reference: true,
    })
}

pub(crate) fn supports_images(model: &str) -> bool {
    model.starts_with("grok-build") || model.starts_with("grok-4") && !model.contains("multi-agent")
}

// Chat model metadata for the Grok Build subscription catalog. OAuth access
// to individual models is decided by xAI when a request runs.
const STANDARD_EFFORTS: &[&str] = &["low", "medium", "high"];
const EXTENDED_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
const MODEL_REFERENCE: &[(&str, &str, u64, &[&str])] = &[
    ("grok-4.7", "Grok 4.7", 500_000, EXTENDED_EFFORTS),
    ("grok-4.6", "Grok 4.6", 500_000, EXTENDED_EFFORTS),
    ("grok-build", "Grok Build", 512_000, &[]),
    ("grok-build-0.1", "Grok Build 0.1", 256_000, &[]),
    ("grok-4.5", "Grok 4.5", 500_000, STANDARD_EFFORTS),
    ("grok-4.3", "Grok 4.3", 1_000_000, STANDARD_EFFORTS),
    (
        "grok-4.20-multi-agent-0309",
        "Grok 4.20 Multi-Agent",
        1_000_000,
        EXTENDED_EFFORTS,
    ),
    (
        "grok-4.20-0309-reasoning",
        "Grok 4.20 Reasoning",
        1_000_000,
        &[],
    ),
    (
        "grok-4.20-0309-non-reasoning",
        "Grok 4.20 Non-Reasoning",
        1_000_000,
        &[],
    ),
    (
        "grok-composer-2.5-fast",
        "Grok Composer 2.5 Fast",
        200_000,
        &["minimal", "low", "medium", "high", "xhigh"],
    ),
];

fn model_info(id: &str, row: &Value) -> ProviderModel {
    let reference = MODEL_REFERENCE.iter().find(|(model, ..)| *model == id);
    let context_window = row["context_window"]
        .as_u64()
        .filter(|window| *window > 0)
        .or_else(|| reference.map(|(_, _, context, _)| *context));
    let name = bounded_claim(row.get("name"), 128)
        .or_else(|| reference.map(|(_, name, ..)| (*name).to_owned()))
        .unwrap_or_else(|| format!("Grok {}", id.trim_start_matches("grok-").replace('-', " ")));
    let efforts = reference.map_or(&[][..], |(_, _, _, efforts)| *efforts);
    ProviderModel {
        id: id.into(),
        name,
        supports_fast: false,
        context_window,
        reasoning_levels: efforts.iter().map(|effort| (*effort).into()).collect(),
        default_reasoning_level: efforts.contains(&"medium").then(|| "medium".into()),
        multi_agent_reasoning_effort: None,
    }
}

fn model_rows(data: &Value, levels: u8) -> Option<&[Value]> {
    if let Some(rows) = data.as_array() {
        return Some(rows);
    }
    if levels == 0 {
        return None;
    }
    ["data", "models", "result", "items"]
        .into_iter()
        .filter_map(|field| data.get(field))
        .find_map(|value| model_rows(value, levels - 1))
}

fn parse_models(data: &Value) -> Result<Vec<ProviderModel>, ProviderError> {
    let rows = model_rows(data, 3).ok_or_else(invalid_response)?;
    if !rows.is_empty() && !rows.iter().any(|row| row["id"].is_string()) {
        return Err(invalid_response());
    }
    let mut models = std::collections::BTreeMap::new();
    for row in rows {
        let Some(id) = bounded_claim(row.get("id"), 128).filter(|id| {
            id.starts_with("grok-")
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
                && ![
                    "imagine",
                    "image",
                    "video",
                    "voice",
                    "tts",
                    "stt",
                    "transcribe",
                    "embedding",
                    "moderation",
                ]
                .iter()
                .any(|part| id.contains(part))
        }) else {
            continue;
        };
        let model = model_info(&id, row);
        models.insert(id, model);
    }
    Ok(models.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openai_codex::{
        commit_provider_account, oauth_tests::fake_token_server, InMemorySecretStore, SecretStore,
    };
    use base64::Engine;
    use serde_json::json;

    fn signed_fixture(subject: &str) -> String {
        let claims = json!({"sub":subject,"email":"fixture@example.test"});
        format!(
            "test.{}.signature",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
        )
    }

    fn device_response(verification: &str) -> Value {
        json!({"device_code":"internal-device-token","user_code":"ABCD-EFGH","verification_uri":verification,"expires_in":60,"interval":1})
    }

    #[test]
    fn device_grant_exchanges_a_private_code_and_stores_the_xai_identity() {
        let token = json!({"access_token":signed_fixture("subject"),"refresh_token":"rotation-token","expires_in":3600});
        let (endpoint, server) = fake_token_server(token.to_string(), "200 OK");
        let device = DeviceLogin::from_response(
            oauth_client().unwrap(),
            Url::parse(&endpoint).unwrap(),
            device_response("https://accounts.x.ai/oauth2/device"),
        )
        .unwrap();
        let flow = OAuthFlow::new(
            "flow".into(),
            "xai-oauth-personal".into(),
            Some("Grok".into()),
            None,
        );
        let credential = device.finish(&flow).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code")
        );
        assert!(request.contains("device_code=internal-device-token"));
        assert!(request.contains(&format!("client_id={PUBLIC_CLIENT_ID}")));
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        let secrets = InMemorySecretStore::default();
        let account = commit_provider_account(
            &db,
            &secrets,
            &flow.alias,
            &credential,
            flow.display_name.as_deref(),
        )
        .unwrap();
        assert_eq!(account.provider_kind, KIND);
        assert_eq!(account.email.as_deref(), Some("fixture@example.test"));
        assert_eq!(
            secrets.load(&flow.alias).unwrap().account_id,
            "xai-oauth:subject"
        );
        assert!(!serde_json::to_string(&account)
            .unwrap()
            .contains("rotation-token"));
    }

    #[test]
    fn cancellation_and_untrusted_verification_links_stop_the_device_grant() {
        let endpoint = Url::parse("https://auth.x.ai/oauth2/token").unwrap();
        let fixture = |verification| {
            DeviceLogin::from_response(
                oauth_client().unwrap(),
                endpoint.clone(),
                device_response(verification),
            )
        };
        assert!(fixture("https://accounts.x.ai.example.test/oauth2/device").is_err());
        assert!(fixture("https://accounts.x.ai@example.test/oauth2/device").is_err());
        assert!(fixture("http://accounts.x.ai/oauth2/device").is_err());
        let flow = OAuthFlow::new("flow".into(), "xai-oauth-personal".into(), None, None);
        flow.cancelled.store(true, Ordering::Release);
        let result = fixture("https://accounts.x.ai/oauth2/device")
            .unwrap()
            .finish(&flow);
        assert_eq!(result.err().unwrap().code, "cancelled");
    }

    #[test]
    fn refresh_keeps_the_old_grant_when_no_new_refresh_token_is_issued_and_checks_identity() {
        let client = oauth_client().unwrap();
        let stored = CodexCredential::new(
            "old-access",
            "old-refresh",
            0,
            "xai-oauth:subject",
            None,
            None,
        );
        let mut token = json!({"access_token":signed_fixture("subject"),"expires_in":3600});
        let renewed = credential(&client, token.clone(), Some(&stored)).unwrap();
        assert_eq!(renewed.refresh, "old-refresh");
        token["refresh_token"] = json!("new-refresh");
        assert_eq!(
            credential(&client, token.clone(), Some(&stored))
                .unwrap()
                .refresh,
            "new-refresh"
        );
        token["access_token"] = json!(signed_fixture("other"));
        assert_eq!(
            credential(&client, token, Some(&stored))
                .err()
                .unwrap()
                .code,
            "account_mismatch"
        );
    }

    #[test]
    fn account_models_exclude_non_chat_rows_and_only_offer_known_effort_levels() {
        let found = parse_models(&json!({"data":[
            {"id":"grok-build"}, {"id":"grok-4.7"}, {"id":"grok-imagine-image"},
            {"id":"grok-tts"}, {"id":"grok-voice-transcribe-2.0"}, {"id":"some-other-model"}
        ]}))
        .unwrap();
        assert_eq!(found.len(), 2);
        let build = found.iter().find(|model| model.id == "grok-build").unwrap();
        assert!(build.reasoning_levels.is_empty());
        assert_eq!(build.context_window, Some(512_000));
        let grok = found.iter().find(|model| model.id == "grok-4.7").unwrap();
        assert_eq!(grok.reasoning_levels, ["low", "medium", "high", "xhigh"]);
        assert_eq!(grok.context_window, Some(500_000));
        assert!(parse_models(&json!({"data":[]})).unwrap().is_empty());
        assert!(parse_models(&json!({"data":[{}]})).is_err());
    }

    #[test]
    fn a_live_catalog_accepts_nested_model_lists_without_adding_unlisted_models() {
        let live = parse_models(&json!({"result":{"models":[{"id":"grok-4.7"}]}}));
        let catalog = resolve_catalog(live, || panic!("the list was authorized")).unwrap();
        assert!(!catalog.reference);
        assert_eq!(catalog.models.len(), 1);
        assert_eq!(catalog.models[0].id, "grok-4.7");
        assert_eq!(catalog.models[0].context_window, Some(500_000));
    }

    #[test]
    fn reference_catalog_recovers_discovery_but_surfaces_a_rejected_oauth_session() {
        let denied = || rejected(StatusCode::FORBIDDEN);
        let reference = resolve_catalog(Err(denied()), || Ok(())).unwrap();
        assert!(reference.reference);
        assert!(reference.models.iter().any(|model| model.id == "grok-4.7"));
        assert!(reference.models.iter().any(|model| model.id == "grok-build" && model.reasoning_levels.is_empty()));
        let outage = resolve_catalog(Err(network_error()), || panic!("an outage is not a denied grant")).unwrap();
        assert!(outage.reference);
        let failure = resolve_catalog(Err(denied()), || Err(rejected(StatusCode::UNAUTHORIZED)));
        assert_eq!(failure.err().unwrap().code, "xai_access");
    }
}
