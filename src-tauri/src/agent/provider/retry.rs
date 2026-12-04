//! Retry only an inference request: completed local tools are never replayed.
use super::*;
use serde::{Deserialize, Serialize};

pub(super) const MAX_RETRIES: u8 = 5;
const MAX_WAIT_WITH_SECONDARY: Duration = Duration::from_secs(30);
const CUSTOM_FAILURES_WITHOUT_PROGRESS: u8 = 3;

fn retry_limit(credential: &CodexCredential, error: Option<&AgentError>) -> u8 {
    if super::super::telemetry::provider_kind(credential)
        == super::super::telemetry::ProviderKind::Antigravity
        && error.is_some_and(|error| error.code == "provider_timeout")
    {
        // A single retry already allows two five-minute buffered-tool waits.
        1
    } else {
        MAX_RETRIES
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(rename = "RetryStatus"))]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    pub attempt: u8,
    pub max_attempts: u8,
    #[cfg_attr(test, ts(type = "number"))]
    pub retry_at: u64,
    pub message: String,
}

pub(in crate::agent) fn retryable(error: &AgentError) -> bool {
    if error.provider_metadata.as_ref().is_some_and(|metadata| {
        metadata.retry_declined
            || metadata.protocol_reason
                == Some(crate::diagnostics::ProviderProtocolReason::RequestProjection)
    }) {
        return false;
    }
    matches!(
        error.code.as_str(),
        "provider_network"
            | "provider_timeout"
            | "provider_unavailable"
            | "provider_limit"
            | "provider_protocol"
            | "provider_incomplete"
            | "provider_failed"
    )
}

pub(super) fn has_progress(delta: &Delta) -> bool {
    matches!(delta, Delta::Text(text) | Delta::Summary(text) if !text.trim().is_empty())
        || matches!(delta, Delta::ToolReady(_))
}

pub(super) struct Request<'a> {
    pub client: reqwest::Client,
    pub credential: &'a CodexCredential,
    pub authentication: Option<&'a auth::Authentication>,
    pub session_id: &'a str,
    pub options: &'a TurnOptions,
    pub capabilities: ModelCapabilities,
    pub instructions: &'a str,
    pub input: Vec<Value>,
    pub tools: Vec<Value>,
    pub telemetry: super::super::telemetry::TraceContext,
    pub secondary_available: bool,
    pub initial_failure: Option<AgentError>,
}

impl Request<'_> {
    pub(super) async fn run(
        mut self,
        mut signal: watch::Receiver<bool>,
        mut emit: impl FnMut(Delta) -> Result<(), AgentError>,
        base_delay: Duration,
    ) -> Result<Response, AgentError> {
        let mut retries = 0_u8;
        let mut auth_retried = false;
        let mut stalls = 0_u8;
        loop {
            if *signal.borrow() {
                return Err(AgentError::cancelled());
            }
            let provider = super::super::telemetry::provider_kind(self.credential);
            let attempt = retries.saturating_add(1 + u8::from(auth_retried));
            let model_id = super::super::telemetry::model_id(&self.options.model);
            let mut request_started = std::time::Instant::now();
            let mut generation = super::super::generation::Clock::new(request_started);
            let mut first_event_ms = None;
            let mut progress = false;
            let mut reconnecting = retries > 0 || auth_retried;
            let initial_failure = self.initial_failure.take();
            let sent_request = initial_failure.is_none();
            let result = if let Some(error) = initial_failure {
                Err(error)
            } else {
                let mut credential = match self.authentication {
                    Some(auth) => {
                        std::borrow::Cow::Owned(auth.credential(false, signal.clone()).await?)
                    }
                    None => std::borrow::Cow::Borrowed(self.credential),
                };
                if provider == super::super::telemetry::ProviderKind::Antigravity && retries > 0 {
                    let endpoint = antigravity::retry_endpoint(&credential, retries);
                    credential.to_mut().antigravity_endpoint = Some(endpoint);
                }
                if reconnecting {
                    emit(Delta::Reset)?;
                }
                let input_bytes = super::super::telemetry::serialized_bytes(&self.input)
                    .saturating_add(super::super::telemetry::serialized_bytes(&self.tools))
                    .saturating_add(u64::try_from(self.instructions.len()).unwrap_or(u64::MAX))
                    .min(512 * 1024 * 1024);
                super::super::telemetry::record(
                    &self.telemetry,
                    super::super::telemetry::Event::ProviderRequest {
                        provider,
                        model_id: model_id.clone(),
                        attempt,
                        input_items: u64::try_from(self.input.len()).unwrap_or(u64::MAX),
                        input_bytes,
                        advertised_tools: u64::try_from(self.tools.len()).unwrap_or(u64::MAX),
                    },
                );
                request_started = std::time::Instant::now();
                generation = super::super::generation::Clock::new(request_started);
                stream_once(
                    &self.client,
                    &credential,
                    self.session_id,
                    self.options,
                    &self.capabilities,
                    self.instructions,
                    self.input.clone(),
                    self.tools.clone(),
                    signal.clone(),
                    &self.telemetry,
                    |delta| {
                        let changed = generation.observe(&delta);
                        progress |= has_progress(&delta);
                        if first_event_ms.is_none()
                            && matches!(delta, Delta::Text(_) | Delta::Summary(_))
                        {
                            first_event_ms = Some(
                                u64::try_from(request_started.elapsed().as_millis())
                                    .unwrap_or(u64::MAX),
                            );
                        }
                        if reconnecting && progress {
                            emit(Delta::Retry(None))?;
                            reconnecting = false;
                        }
                        emit(delta)?;
                        if changed {
                            if let Some(metrics) = generation.snapshot(std::time::Instant::now()) {
                                emit(Delta::Generation(metrics))?;
                            }
                        }
                        Ok(())
                    },
                )
                .await
            };
            let recover_auth = !auth_retried
                && self
                    .authentication
                    .is_some_and(auth::Authentication::can_refresh)
                && result.as_ref().err().is_some_and(auth::unauthorized);
            let max_retries = retry_limit(self.credential, result.as_ref().err());
            let retryable_failure = result.as_ref().err().filter(|error| retryable(error));
            if !progress && retryable_failure.is_some_and(|error| error.code != "provider_limit") {
                stalls = stalls.saturating_add(1);
            } else {
                stalls = 0;
            }
            let lengthy_delay = retryable_failure
                .and_then(|error| error.retry_after)
                .is_some_and(|delay| delay > MAX_WAIT_WITH_SECONDARY);
            let repeated_stall =
                self.credential.custom.is_some() && stalls >= CUSTOM_FAILURES_WITHOUT_PROGRESS;
            let switch_early = self.secondary_available && (lengthy_delay || repeated_stall);
            let will_retry = recover_auth
                || (!switch_early && retryable_failure.is_some() && retries < max_retries);
            let response_error = result.as_ref().err();
            let usage = result
                .as_ref()
                .ok()
                .and_then(|response| response.usage.as_ref());
            if sent_request {
                super::super::telemetry::record(
                    &self.telemetry,
                    super::super::telemetry::Event::ProviderResponse {
                        provider,
                        model_id,
                        attempt,
                        outcome: super::super::telemetry::outcome(response_error, will_retry),
                        duration_ms: u64::try_from(request_started.elapsed().as_millis())
                            .unwrap_or(u64::MAX),
                        first_event_ms,
                        input_tokens: usage.map(|usage| usage.input_tokens),
                        output_tokens: usage.map(|usage| usage.output_tokens),
                        cache_read_tokens: usage.and_then(|usage| usage.cache_read_tokens),
                        cache_write_tokens: usage.and_then(|usage| usage.cache_write_tokens),
                        failure: response_error.map(super::super::telemetry::failure_class),
                    },
                );
            }
            match result {
                Ok(response) => {
                    generation.complete_response(&response);
                    if let Some(metrics) = generation.snapshot(std::time::Instant::now()) {
                        emit(Delta::Generation(metrics))?;
                    }
                    if reconnecting { emit(Delta::Retry(None))?; }
                    return Ok(response);
                }
                Err(_) if recover_auth => {
                    auth_retried = true;
                    if let Some(auth) = self.authentication {
                        emit(Delta::Retry(Some(Status { attempt: 1, max_attempts: 1, retry_at: super::super::now(), message: "Renovando a autenticação da conta para continuar.".into() })))?;
                        auth.credential(true, signal.clone()).await?;
                    }
                }
                Err(error) if !retryable(&error) => return Err(error),
                Err(error) if switch_early => {
                    let reason = if lengthy_delay {
                        "O provedor pediu uma espera prolongada."
                    } else {
                        "O provedor falhou repetidamente sem avançar a resposta."
                    };
                    return Err(AgentError {
                        code: "provider_retry_exhausted".into(),
                        message: format!("{reason} {} O progresso concluído foi preservado.", error.message),
                        ..error
                    });
                }
                Err(error) if retries >= max_retries => return Err(AgentError {
                    code: "provider_retry_exhausted".into(),
                    message: format!("Não foi possível reconectar após {retries} {}. {} O progresso concluído foi preservado.", if retries == 1 { "tentativa consecutiva" } else { "tentativas consecutivas" }, error.message),
                    ..error
                }),
                Err(error) => {
                    retries += 1;
                    let delay = backoff(retries, base_delay, error.retry_after);
                    emit(Delta::Retry(Some(Status { attempt: retries, max_attempts: max_retries, retry_at: super::super::now().saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX)), message: error.message })))?;
                    tokio::select! {
                        biased;
                        _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
    }
}

fn backoff(attempt: u8, base: Duration, retry_after: Option<Duration>) -> Duration {
    base.saturating_mul(1 << (attempt - 1))
        .min(Duration::from_secs(30))
        .max(retry_after.unwrap_or_default())
}

#[cfg(test)]
mod tests;
